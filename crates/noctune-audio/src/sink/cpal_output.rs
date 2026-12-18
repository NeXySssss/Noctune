use super::{OutputShared, render_audio_block, render_engine_frames};
use crate::dsp::OUTPUT_SAMPLE_RATE;
use anyhow::Result;
use ringbuf::HeapCons;
use rubato::{
    Resampler, SincFixedOut, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use std::sync::atomic::Ordering;

// Bound scratch space even when the host changes callback size mid-stream.
const BLOCK: usize = 1024;

pub(super) struct CpalOutput {
    channels: usize,
    converter: Option<DeviceRate>,
}

struct DeviceRate {
    filter: SincFixedOut<f32>,
    stereo: Vec<f32>,
    input: [Vec<f32>; 2],
    output: [Vec<f32>; 2],
}

impl CpalOutput {
    pub(super) fn new(rate: u32, channels: usize) -> Result<Self> {
        anyhow::ensure!(channels > 0 && rate > 0, "Invalid CPAL output format");
        let converter = if rate == OUTPUT_SAMPLE_RATE {
            None
        } else {
            let filter = SincFixedOut::new(
                f64::from(rate) / f64::from(OUTPUT_SAMPLE_RATE),
                1.0,
                SincInterpolationParameters {
                    sinc_len: 128,
                    f_cutoff: 0.94,
                    interpolation: SincInterpolationType::Linear,
                    oversampling_factor: 128,
                    window: WindowFunction::BlackmanHarris2,
                },
                BLOCK,
                2,
            )?;
            let capacity = filter.input_frames_max();
            Some(DeviceRate {
                filter,
                stereo: vec![0.0; capacity * 2],
                input: std::array::from_fn(|_| vec![0.0; capacity]),
                output: std::array::from_fn(|_| vec![0.0; BLOCK]),
            })
        };
        Ok(Self {
            channels,
            converter,
        })
    }

    pub(super) fn render(
        &mut self,
        cons: &mut HeapCons<f32>,
        shared: &OutputShared,
        data: &mut [f32],
    ) {
        if self.converter.is_none() && self.channels == 2 {
            render_audio_block(cons, shared, data);
            return;
        }

        for chunk in data.chunks_mut(BLOCK * self.channels) {
            let frames = chunk.len() / self.channels;
            if !chunk.len().is_multiple_of(self.channels) {
                chunk.fill(0.0);
                continue;
            }
            if let Some(rate) = &mut self.converter {
                if rate.convert(cons, shared, frames).is_err() {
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
                render_audio_block(cons, shared, &mut stereo[..frames * 2]);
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
    ) -> rubato::ResampleResult<()> {
        // Reset the filter and the engine on the same seek/track-change boundary.
        let flushed = shared.flush_requested.swap(false, Ordering::AcqRel);
        if flushed {
            self.filter.reset();
        }
        self.filter.set_chunk_size(frames)?;
        // The filter carries fractional phase across callbacks. Count source frames
        // and run DSP in the engine's 48 kHz clock, never in the device clock.
        let stereo = &mut self.stereo[..2 * self.filter.input_frames_next()];
        if !stereo.is_empty() || flushed {
            render_engine_frames(cons, shared, stereo, flushed);
        }
        let [left, right] = &mut self.input;
        for (&[l, r], (a, b)) in stereo
            .as_chunks::<2>()
            .0
            .iter()
            .zip(left.iter_mut().zip(right))
        {
            *a = l;
            *b = r;
        }
        self.filter
            .process_into_buffer(&self.input, &mut self.output, None)?;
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
