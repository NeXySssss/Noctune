use super::{render_audio_block, render_engine_frames};
#[cfg(target_os = "android")]
use super::{render_audio_block_blocking, render_engine_frames_blocking};
use super::OutputShared;
use crate::dsp::OUTPUT_SAMPLE_RATE;
use anyhow::Result;
use ringbuf::HeapCons;
use rubato::audioadapter_buffers::direct::{InterleavedSlice, SequentialSliceOfVecs};
use rubato::{
    Async, FixedAsync, Resampler, Resizable, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};
use std::sync::atomic::Ordering;

// Bound scratch space even when the host changes callback size mid-stream.
const BLOCK: usize = 1024;

pub(super) struct CpalOutput {
    channels: usize,
    converter: Option<DeviceRate>,
}

struct DeviceRate {
    filter: Async<f32>,
    stereo: Vec<f32>,
    output: [Vec<f32>; 2],
}

impl CpalOutput {
    pub(super) fn new(rate: u32, channels: usize) -> Result<Self> {
        anyhow::ensure!(channels > 0 && rate > 0, "Invalid CPAL output format");
        let converter = if rate == OUTPUT_SAMPLE_RATE {
            None
        } else {
            let params = SincInterpolationParameters {
                sinc_len: 128,
                f_cutoff: Some(0.94),
                interpolation: SincInterpolationType::Linear,
                oversampling_factor: 128,
                window: WindowFunction::BlackmanHarris2,
            };
            let filter = Async::new_sinc(
                f64::from(rate) / f64::from(OUTPUT_SAMPLE_RATE),
                1.0,
                &params,
                BLOCK,
                2,
                FixedAsync::Output,
            )?;
            let capacity = filter.input_frames_max();
            Some(DeviceRate {
                filter,
                stereo: vec![0.0; capacity * 2],
                output: std::array::from_fn(|_| vec![0.0; BLOCK]),
            })
        };
        Ok(Self {
            channels,
            converter,
        })
    }

    #[cfg(any(target_os = "android", test))]
    pub(super) fn reset(&mut self) {
        if let Some(ref mut rate) = self.converter {
            rate.filter.reset();
        }
    }

    #[cfg(any(not(target_os = "android"), test))]
    pub(super) fn render(
        &mut self,
        cons: &mut HeapCons<f32>,
        shared: &OutputShared,
        data: &mut [f32],
    ) {
        self.render_inner(cons, shared, data, false);
    }

    #[cfg(target_os = "android")]
    pub(super) fn render_blocking(
        &mut self,
        cons: &mut HeapCons<f32>,
        shared: &OutputShared,
        data: &mut [f32],
    ) {
        self.render_inner(cons, shared, data, true);
    }

    fn render_inner(
        &mut self,
        cons: &mut HeapCons<f32>,
        shared: &OutputShared,
        data: &mut [f32],
        blocking: bool,
    ) {
        if self.converter.is_none() && self.channels == 2 {
            render_block(cons, shared, data, blocking);
            return;
        }

        for chunk in data.chunks_mut(BLOCK * self.channels) {
            let frames = chunk.len() / self.channels;
            if !chunk.len().is_multiple_of(self.channels) {
                chunk.fill(0.0);
                continue;
            }
            if let Some(rate) = &mut self.converter {
                if rate.convert(cons, shared, frames, blocking).is_err() {
                    // A callback must deliver initialized data even on a filter error.
                    rate.filter.reset();
                    chunk.fill(0.0);
                    continue;
                }
                let [left, right] = &rate.output;
                for (dst, (&l, &r)) in chunk
                    .chunks_exact_mut(self.channels)
                    .zip(left.iter().zip(right))
                {
                    write_frame(dst, l, r);
                }
            } else {
                let mut stereo = [0.0; BLOCK * 2];
                render_block(cons, shared, &mut stereo[..frames * 2], blocking);
                for (dst, &[l, r]) in chunk
                    .chunks_exact_mut(self.channels)
                    .zip(stereo.as_chunks::<2>().0)
                {
                    write_frame(dst, l, r);
                }
            }
        }
    }
}

fn render_block(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    data: &mut [f32],
    blocking: bool,
) {
    #[cfg(target_os = "android")]
    if blocking {
        render_audio_block_blocking(cons, shared, data);
    } else {
        render_audio_block(cons, shared, data);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = blocking;
        render_audio_block(cons, shared, data);
    }
}

fn render_frames(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    stereo: &mut [f32],
    flushed: bool,
    blocking: bool,
) {
    #[cfg(target_os = "android")]
    if blocking {
        render_engine_frames_blocking(cons, shared, stereo, flushed);
    } else {
        render_engine_frames(cons, shared, stereo, flushed);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = blocking;
        render_engine_frames(cons, shared, stereo, flushed);
    }
}

fn write_frame(dst: &mut [f32], l: f32, r: f32) {
    match dst {
        [mono] => *mono = (l + r) * 0.5,
        [left, right, rest @ ..] => {
            *left = l;
            *right = r;
            rest.fill(0.0);
        }
        [] => {}
    }
}

impl DeviceRate {
    fn convert(
        &mut self,
        cons: &mut HeapCons<f32>,
        shared: &OutputShared,
        frames: usize,
        blocking: bool,
    ) -> rubato::ResampleResult<()> {
        // Resize before consuming `flush_requested` so a filter error cannot drop a pending flush.
        self.filter.set_chunk_size(frames)?;
        // Reset the filter and the engine on the same seek/track-change boundary.
        let flushed = shared.flush_requested.swap(false, Ordering::AcqRel);
        if flushed {
            self.filter.reset();
        }
        // The filter carries fractional phase across callbacks. Count source frames
        // and run DSP in the engine's 48 kHz clock, never in the device clock.
        let in_frames = self.filter.input_frames_next();
        let stereo = &mut self.stereo[..2 * in_frames];
        if !stereo.is_empty() || flushed {
            render_frames(cons, shared, stereo, flushed, blocking);
        }
        let in_buf = InterleavedSlice::new(&self.stereo[..2 * in_frames], 2, in_frames).map_err(
            |_| rubato::ResampleError::InsufficientInputBufferSize {
                expected: in_frames,
                actual: self.stereo.len() / 2,
            },
        )?;
        let mut out_buf = SequentialSliceOfVecs::new_mut(&mut self.output, 2, frames).map_err(
            |_| rubato::ResampleError::InsufficientOutputBufferSize {
                expected: frames,
                actual: BLOCK,
            },
        )?;
        self.filter
            .process_into_buffer(&in_buf, &mut out_buf, None)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ringbuf::{
        HeapRb,
        traits::{Producer, Split},
    };
    use std::f32::consts::TAU;

    fn source() -> (HeapCons<f32>, OutputShared) {
        let shared = OutputShared::new(1.0);
        shared.playing.store(true, Ordering::Release);
        let (mut prod, cons) = HeapRb::new(104_000).split();
        for n in 0..52_000 {
            let phase = TAU * 440.0 * n as f32 / OUTPUT_SAMPLE_RATE as f32;
            assert_eq!(
                prod.push_slice(&[0.2 * phase.sin(), 0.2 * (2.0 * phase).sin()]),
                2
            );
        }
        (cons, shared)
    }

    #[test]
    fn one_device_second_preserves_pitch_and_engine_time() -> Result<()> {
        for rate in [16_000, 44_100, 48_000, 96_000] {
            let (mut cons, shared) = source();
            let mut output = CpalOutput::new(rate, 2)?;
            // Prime the gain envelope and filter lookahead before timing.
            output.render(&mut cons, &shared, &mut [0.0; 2048]);
            let start = shared.played_frames.load(Ordering::Relaxed);
            let mut audio = vec![f32::NAN; rate as usize * 2];
            let mut remaining = audio.as_mut_slice();
            for frames in [1, 127, 512, 2049, 333].into_iter().cycle() {
                let (block, tail) = remaining.split_at_mut(remaining.len().min(frames * 2));
                output.render(&mut cons, &shared, block);
                remaining = tail;
                if remaining.is_empty() {
                    break;
                }
            }
            let consumed = shared.played_frames.load(Ordering::Relaxed) - start;
            assert!(
                consumed.abs_diff(u64::from(OUTPUT_SAMPLE_RATE)) <= 1,
                "{rate} Hz: consumed {consumed}"
            );
            assert!(audio.iter().all(|v| v.is_finite()));
            let frames = audio.as_chunks::<2>().0;
            for (channel, hz) in [440, 880].into_iter().enumerate() {
                let crossings = frames
                    .windows(2)
                    .filter(|w| w[0][channel] <= 0.0 && w[1][channel] > 0.0)
                    .count();
                assert!(
                    crossings.abs_diff(hz) <= 1,
                    "{rate} Hz: expected {hz}, got {crossings}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn flush_discards_filter_history_and_unplayed_samples() -> Result<()> {
        let (mut cons, shared) = source();
        let mut output = CpalOutput::new(44_100, 2)?;
        let mut data = [0.0; 1024];
        output.render(&mut cons, &shared, &mut data);
        assert!(data.iter().any(|v| v.abs() > 0.01));
        shared.flush_requested.store(true, Ordering::Release);
        let position = shared.played_frames.load(Ordering::Relaxed);
        output.render(&mut cons, &shared, &mut data);
        assert!(data.iter().all(|v| *v == 0.0));
        assert_eq!(shared.played_frames.load(Ordering::Relaxed), position);
        Ok(())
    }

    #[test]
    fn explicit_reset_clears_sinc_history_after_preconsumed_flush() -> Result<()> {
        let (mut cons, shared) = source();
        let mut output = CpalOutput::new(44_100, 2)?;
        let mut data = [0.0; 1024];
        output.render(&mut cons, &shared, &mut data);
        assert!(data.iter().any(|v| v.abs() > 0.01));

        // Simulate Android's flush sequence where `render_audio_block_blocking` consumes
        // `flush_requested` first, then `output.reset()` clears the sinc filter history.
        shared.flush_requested.store(true, Ordering::Release);
        render_audio_block(&mut cons, &shared, &mut []);
        assert!(!shared.flush_requested.load(Ordering::Acquire));
        output.reset();

        output.render(&mut cons, &shared, &mut data);
        assert!(data.iter().all(|v| *v == 0.0));
        Ok(())
    }

    #[test]
    fn channel_mapping_uses_the_same_converted_stereo_frames() -> Result<()> {
        for rate in [44_100, 48_000] {
            let render = |channels| -> Result<_> {
                let (mut cons, shared) = source();
                let mut data = vec![f32::NAN; 1500 * channels];
                CpalOutput::new(rate, channels)?.render(&mut cons, &shared, &mut data);
                Ok(data)
            };
            let stereo = render(2)?;
            let mono = render(1)?;
            let surround = render(6)?;
            for ((&[l, r], m), frame) in stereo
                .as_chunks::<2>()
                .0
                .iter()
                .zip(mono)
                .zip(surround.as_chunks::<6>().0)
            {
                assert_eq!(m, (l + r) * 0.5);
                assert_eq!(frame, &[l, r, 0.0, 0.0, 0.0, 0.0]);
            }
        }
        Ok(())
    }
}
