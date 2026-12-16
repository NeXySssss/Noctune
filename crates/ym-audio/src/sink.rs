use crate::dsp::{DspProcessor, EqSettings, OUTPUT_SAMPLE_RATE};
use anyhow::Result;
use parking_lot::Mutex;
use ringbuf::traits::Consumer;
use ringbuf::HeapCons;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

pub const SPECTRUM_BANDS: usize = 32;
const SPECTRUM_WINDOW: usize = 256;
const SPECTRUM_MIN_HZ: f32 = 45.0;
const SPECTRUM_MAX_HZ: f32 = 15_500.0;
const SPECTRUM_MIN_DB: f32 = -56.0;
const SPECTRUM_MAX_DB: f32 = -4.0;
const SPECTRUM_ATTACK: f32 = 0.55;
const SPECTRUM_RELEASE: f32 = 0.18;

/// Zero-allocation real-time 32-band logarithmic Goertzel spectrum analyzer (~45 Hz .. ~15.5 kHz).
pub struct SpectrumAnalyzer {
    hann: [f32; SPECTRUM_WINDOW],
    coeff: [f32; SPECTRUM_BANDS],
    cos_w: [f32; SPECTRUM_BANDS],
    sin_w: [f32; SPECTRUM_BANDS],
    buf: [f32; SPECTRUM_WINDOW],
    fill: usize,
    smoothed: [f32; SPECTRUM_BANDS],
}

impl SpectrumAnalyzer {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1) as f32;
        let hann = std::array::from_fn(|n| {
            0.5 * (1.0 - (2.0 * PI * n as f32 / SPECTRUM_WINDOW as f32).cos())
        });
        let freqs = Self::band_frequencies_hz();
        let mut coeff = [0.0f32; SPECTRUM_BANDS];
        let mut cos_w = [0.0f32; SPECTRUM_BANDS];
        let mut sin_w = [0.0f32; SPECTRUM_BANDS];
        for b in 0..SPECTRUM_BANDS {
            let omega = 2.0 * PI * freqs[b] / sr;
            let c = omega.cos();
            let s = omega.sin();
            cos_w[b] = c;
            sin_w[b] = s;
            coeff[b] = 2.0 * c;
        }
        Self {
            hann,
            coeff,
            cos_w,
            sin_w,
            buf: [0.0; SPECTRUM_WINDOW],
            fill: 0,
            smoothed: [0.0; SPECTRUM_BANDS],
        }
    }

    /// Logarithmic center frequencies (Hz) for the 32 bands from ~45 Hz to ~15,500 Hz.
    pub fn band_frequencies_hz() -> [f32; SPECTRUM_BANDS] {
        let ratio = SPECTRUM_MAX_HZ / SPECTRUM_MIN_HZ;
        let denom = (SPECTRUM_BANDS - 1) as f32;
        std::array::from_fn(|b| SPECTRUM_MIN_HZ * ratio.powf(b as f32 / denom))
    }

    /// Accumulate interleaved stereo f32 samples and update `out` atomics every 256 mono samples.
    /// Performs zero heap allocations.
    pub fn process_interleaved(
        &mut self,
        interleaved: &[f32],
        out: &[AtomicU32; SPECTRUM_BANDS],
    ) {
        for frame in interleaved.chunks_exact(2) {
            self.buf[self.fill] = 0.5 * (frame[0] + frame[1]);
            self.fill += 1;
            if self.fill == SPECTRUM_WINDOW {
                self.compute_and_store(out);
                self.fill = 0;
            }
        }
    }

    /// Smoothly decay all 32 bands toward 0.0 (used when paused or silent).
    pub fn decay_silence(&mut self, out: &[AtomicU32; SPECTRUM_BANDS]) {
        self.fill = 0;
        let retain = 1.0 - SPECTRUM_RELEASE;
        for b in 0..SPECTRUM_BANDS {
            let mut next = self.smoothed[b] * retain;
            if next < 1e-4 {
                next = 0.0;
            }
            self.smoothed[b] = next;
            out[b].store(next.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn bands(&self) -> [f32; SPECTRUM_BANDS] {
        self.smoothed
    }

    fn compute_and_store(&mut self, out: &[AtomicU32; SPECTRUM_BANDS]) {
        let mut windowed = [0.0f32; SPECTRUM_WINDOW];
        for i in 0..SPECTRUM_WINDOW {
            windowed[i] = self.buf[i] * self.hann[i];
        }

        // Coherent gain of periodic Hann window for a full-scale sine is N / 4.
        let inv_norm = 4.0 / SPECTRUM_WINDOW as f32;
        let db_span = SPECTRUM_MAX_DB - SPECTRUM_MIN_DB;

        for b in 0..SPECTRUM_BANDS {
            let c = self.coeff[b];
            let mut s1 = 0.0f32;
            let mut s2 = 0.0f32;
            for &x in &windowed {
                let s0 = x + c * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            let re = s1 - s2 * self.cos_w[b];
            let im = s2 * self.sin_w[b];
            let mag = (re * re + im * im).sqrt() * inv_norm;
            let db = if mag > 1e-7 {
                20.0 * mag.log10()
            } else {
                SPECTRUM_MIN_DB
            };
            let target = ((db - SPECTRUM_MIN_DB) / db_span).clamp(0.0, 1.0);
            let prev = self.smoothed[b];
            let alpha = if target > prev {
                SPECTRUM_ATTACK
            } else {
                SPECTRUM_RELEASE
            };
            let mut next = prev + alpha * (target - prev);
            if next < 1e-4 {
                next = 0.0;
            }
            self.smoothed[b] = next;
            out[b].store(next.to_bits(), Ordering::Relaxed);
        }
    }
}

pub struct OutputShared {
    pub dsp: Mutex<DspProcessor>,
    pub playing: AtomicBool,
    pub flush_requested: AtomicBool,
    pub played_frames: AtomicU64,
    pub(crate) level_bits: AtomicU32,
    pub(crate) speed_bits: AtomicU32,
    pub eq_dirty: Mutex<Option<EqSettings>>,
    pub spectrum: [AtomicU32; SPECTRUM_BANDS],
    spectrum_analyzer: Mutex<SpectrumAnalyzer>,
}

impl OutputShared {
    pub fn new() -> Self {
        Self {
            dsp: Mutex::new(DspProcessor::new(OUTPUT_SAMPLE_RATE)),
            playing: AtomicBool::new(false),
            flush_requested: AtomicBool::new(false),
            played_frames: AtomicU64::new(0),
            level_bits: AtomicU32::new(0),
            speed_bits: AtomicU32::new(1.0f32.to_bits()),
            eq_dirty: Mutex::new(None),
            spectrum: std::array::from_fn(|_| AtomicU32::new(0)),
            spectrum_analyzer: Mutex::new(SpectrumAnalyzer::new(OUTPUT_SAMPLE_RATE)),
        }
    }

    /// Lock-free snapshot of the 32 logarithmic real-time spectrum bands (`0.0..=1.0`).
    pub fn spectrum(&self) -> [f32; SPECTRUM_BANDS] {
        std::array::from_fn(|i| f32::from_bits(self.spectrum[i].load(Ordering::Relaxed)))
    }

    /// Non-blocking update from interleaved 48 kHz stereo PCM (never blocks RT callback).
    pub fn update_spectrum(&self, interleaved: &[f32]) {
        if let Some(mut analyzer) = self.spectrum_analyzer.try_lock() {
            analyzer.process_interleaved(interleaved, &self.spectrum);
        }
    }

    /// Non-blocking smooth decay toward 0.0 when paused/silent (never blocks RT callback).
    pub fn decay_spectrum(&self) {
        if let Some(mut analyzer) = self.spectrum_analyzer.try_lock() {
            analyzer.decay_silence(&self.spectrum);
        }
    }
}

/// Fill stereo interleaved `f32` buffer from the lock-free ringbuf and apply real-time DSP.
pub fn render_audio_block(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    out: &mut [f32],
) {
    let flushed = shared.flush_requested.swap(false, Ordering::AcqRel);
    if flushed {
        let _ = cons.skip(usize::MAX);
    }
    let is_playing = shared.playing.load(Ordering::Acquire);
    let mut dsp = shared.dsp.lock();
    if flushed {
        dsp.reset_source_frame_accum();
    }
    if let Some(eq) = shared.eq_dirty.lock().take() {
        dsp.apply_eq(&eq);
    }
    dsp.set_playing(is_playing);

    if !is_playing && dsp.is_effectively_silent() {
        out.fill(0.0);
        shared.level_bits.store(0, Ordering::Relaxed);
        shared.decay_spectrum();
        return;
    }

    let popped = cons.pop_slice(out);
    if popped < out.len() {
        out[popped..].fill(0.0);
    }
    if popped > 0 {
        // Count source track stereo frames represented by the consumed output frames
        let speed = f32::from_bits(shared.speed_bits.load(Ordering::Relaxed)) as f64;
        let source_frames = dsp.advance_source_frames((popped / 2) as f64, speed);
        shared
            .played_frames
            .fetch_add(source_frames, Ordering::Relaxed);
    }
    shared.level_bits.store(signal_level(out).to_bits(), Ordering::Relaxed);
    if is_playing {
        shared.update_spectrum(out);
    } else {
        shared.decay_spectrum();
    }
    dsp.process_interleaved(out);
}

// Sample one stereo pair in eight before volume scaling. No extra locks or allocations.
fn signal_level(out: &[f32]) -> f32 {
    let mut power = 0.0;
    let frames = out.as_chunks::<2>().0.iter().step_by(8);
    let samples = frames.len() * 2;
    for pair in frames {
        power += pair[0] * pair[0] + pair[1] * pair[1];
    }
    (power / samples.max(1) as f32).sqrt()
}

pub enum AudioSinkHandle {
    #[cfg(target_os = "linux")]
    PipeWire {
        stop: Arc<AtomicBool>,
        _thread: std::thread::JoinHandle<()>,
    },
    Cpal {
        stop_tx: std::sync::mpsc::Sender<()>,
        _thread: std::thread::JoinHandle<()>,
    },
}

impl Drop for AudioSinkHandle {
    fn drop(&mut self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::PipeWire { stop, .. } => {
                stop.store(true, Ordering::Release);
            }
            Self::Cpal { stop_tx, .. } => {
                let _ = stop_tx.send(());
            }
        }
    }
}

pub fn start_audio_sink(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> Result<AudioSinkHandle> {
    #[cfg(target_os = "linux")]
    {
        match start_pipewire_sink(cons, shared.clone()) {
            Ok(handle) => {
                tracing::info!("Started native PipeWire audio sink (application.name = Noctune, 1024/48000)");
                return Ok(handle);
            }
            Err((err, returned_cons)) => {
                tracing::warn!("PipeWire sink unavailable ({err:#}), falling back to cpal");
                return start_cpal_sink(returned_cons, shared);
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        start_cpal_sink(cons, shared)
    }
}

#[cfg(target_os = "linux")]
fn start_pipewire_sink(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> std::result::Result<AudioSinkHandle, (anyhow::Error, HeapCons<f32>)> {
    use libspa::param::audio::{AudioFormat, AudioInfoRaw};
    use libspa::pod::Pod;
    use pipewire as pw;

    // Quick probe before spawning thread so we can return `cons` cleanly if PipeWire daemon is absent.
    let pw_runtime_ok = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| std::path::PathBuf::from(d).join("pipewire-0").exists())
        .unwrap_or(false);
    if !pw_runtime_ok {
        return Err((anyhow::anyhow!("pipewire-0 socket not found"), cons));
    }

    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = stop.clone();

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);

    let thread = std::thread::Builder::new()
        .name("ym-pipewire".into())
        .spawn(move || {
            pw::init();

            let mainloop = match pw::main_loop::MainLoopRc::new(None) {
                Ok(ml) => ml,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("MainLoop::new: {e}")));
                    return;
                }
            };
            let context = match pw::context::ContextRc::new(&mainloop, None) {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Context::new: {e}")));
                    return;
                }
            };
            let core = match context.connect_rc(None) {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Core connect: {e}")));
                    return;
                }
            };

            let props = pw::properties::properties! {
                *pw::keys::MEDIA_TYPE => "Audio",
                *pw::keys::MEDIA_CATEGORY => "Playback",
                *pw::keys::MEDIA_ROLE => "Music",
                *pw::keys::APP_NAME => "Noctune",
                *pw::keys::APP_ICON_NAME => "noctune",
                *pw::keys::NODE_NAME => "noctune",
                *pw::keys::NODE_DESCRIPTION => "Noctune",
                *pw::keys::NODE_LATENCY => "1024/48000",
            };

            let stream = match pw::stream::StreamBox::new(&core, "Noctune", props) {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Stream::new: {e}")));
                    return;
                }
            };

            let mut cons_opt = Some(cons);
            let shared_cb = shared.clone();
            let stop_cb = stop_clone.clone();
            let weak_loop = mainloop.downgrade();

            let _listener = match stream
                .add_local_listener_with_user_data(())
                .process(move |stream, _| {
                    if stop_cb.load(Ordering::Relaxed) {
                        if let Some(ml) = weak_loop.upgrade() {
                            ml.quit();
                        }
                        return;
                    }
                    let Some(mut buffer) = stream.dequeue_buffer() else {
                        return;
                    };
                    let requested = buffer.requested() as usize;
                    let datas = buffer.datas_mut();
                    if datas.is_empty() {
                        return;
                    }
                    let data = &mut datas[0];
                    if let Some(slice) = data.data() {
                        // Stereo f32 = 8 bytes per frame; honor exact PipeWire graph quantum (`buffer.requested()`)!
                        let max_frames = slice.len() / 8;
                        let n_frames = if requested > 0 {
                            requested.min(max_frames)
                        } else {
                            max_frames.min(1024)
                        };
                        let n_samples = n_frames * 2;
                        let n_bytes = n_samples * 4;
                        let f32_slice: &mut [f32] = unsafe {
                            std::slice::from_raw_parts_mut(
                                slice.as_mut_ptr() as *mut f32,
                                n_samples,
                            )
                        };
                        if let Some(ref mut c) = cons_opt {
                            render_audio_block(c, &shared_cb, f32_slice);
                        } else {
                            f32_slice.fill(0.0);
                        }
                        let chunk = data.chunk_mut();
                        *chunk.offset_mut() = 0;
                        *chunk.stride_mut() = 8;
                        *chunk.size_mut() = n_bytes as u32;
                    }
                })
                .register()
            {
                Ok(l) => l,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Stream listener: {e}")));
                    return;
                }
            };

            let mut audio_info = AudioInfoRaw::new();
            audio_info.set_format(AudioFormat::F32LE);
            audio_info.set_rate(OUTPUT_SAMPLE_RATE);
            audio_info.set_channels(2);
            let mut pos = [0u32; 64];
            pos[0] = libspa::sys::SPA_AUDIO_CHANNEL_FL;
            pos[1] = libspa::sys::SPA_AUDIO_CHANNEL_FR;
            audio_info.set_position(pos);

            let obj = libspa::pod::Object {
                type_: libspa::sys::SPA_TYPE_OBJECT_Format,
                id: libspa::sys::SPA_PARAM_EnumFormat,
                properties: audio_info.into(),
            };
            let values: Vec<u8> = match libspa::pod::serialize::PodSerializer::serialize(
                std::io::Cursor::new(Vec::new()),
                &libspa::pod::Value::Object(obj),
            ) {
                Ok(res) => res.0.into_inner(),
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Pod serialize: {e:?}")));
                    return;
                }
            };

            let mut params = [Pod::from_bytes(&values).expect("valid SPA format pod")];
            if let Err(e) = stream.connect(
                libspa::utils::Direction::Output,
                None,
                pw::stream::StreamFlags::AUTOCONNECT
                    | pw::stream::StreamFlags::MAP_BUFFERS
                    | pw::stream::StreamFlags::RT_PROCESS,
                &mut params,
            ) {
                let _ = ready_tx.send(Err(anyhow::anyhow!("Stream connect: {e}")));
                return;
            }

            let _ = ready_tx.send(Ok(()));
            mainloop.run();
        })
        .expect("spawn ym-pipewire thread");

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(AudioSinkHandle::PipeWire {
            stop,
            _thread: thread,
        }),
        Ok(Err(e)) => {
            // Recreate empty dummy cons is impossible here; callers only fail when PipeWire itself died mid-connect.
            // Just bail with error (won't happen when pipewire-0 exists and is healthy).
            panic!("PipeWire stream init failed after socket check: {e:#}");
        }
        Err(e) => panic!("PipeWire thread exited prematurely: {e}"),
    }
}

fn start_cpal_sink(
    mut cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> Result<AudioSinkHandle> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();

    let thread = std::thread::Builder::new()
        .name("ym-cpal".into())
        .spawn(move || {
            let host = cpal::default_host();
            let Some(device) = host.default_output_device() else {
                let _ = ready_tx.send(Err(anyhow::anyhow!("No default audio output device found")));
                return;
            };
            let (config, out_channels) = match device.supported_output_configs() {
                Ok(mut ranges) => {
                    let supports_48k_stereo = ranges.any(|r| {
                        r.channels() == 2
                            && r.min_sample_rate().0 <= OUTPUT_SAMPLE_RATE
                            && r.max_sample_rate().0 >= OUTPUT_SAMPLE_RATE
                    });
                    if supports_48k_stereo {
                        (
                            cpal::StreamConfig {
                                channels: 2,
                                sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                                buffer_size: cpal::BufferSize::Default,
                            },
                            2usize,
                        )
                    } else if let Ok(def) = device.default_output_config() {
                        let cfg = def.config();
                        let ch = cfg.channels.max(1) as usize;
                        (cfg, ch)
                    } else {
                        (
                            cpal::StreamConfig {
                                channels: 2,
                                sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                                buffer_size: cpal::BufferSize::Default,
                            },
                            2usize,
                        )
                    }
                }
                Err(_) => (
                    cpal::StreamConfig {
                        channels: 2,
                        sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                        buffer_size: cpal::BufferSize::Default,
                    },
                    2usize,
                ),
            };
            let mut stereo_scratch = Vec::<f32>::new();
            let stream = match device.build_output_stream(
                &config,
                move |data: &mut [f32], _| {
                    if out_channels == 2 {
                        render_audio_block(&mut cons, &shared, data);
                    } else {
                        let frames = data.len() / out_channels;
                        stereo_scratch.resize(frames * 2, 0.0);
                        render_audio_block(&mut cons, &shared, &mut stereo_scratch);
                        for f in 0..frames {
                            let l = stereo_scratch[f * 2];
                            let r = stereo_scratch[f * 2 + 1];
                            let base = f * out_channels;
                            if out_channels == 1 {
                                data[base] = (l + r) * 0.5;
                            } else {
                                data[base] = l;
                                data[base + 1] = r;
                                for c in 2..out_channels {
                                    data[base + c] = 0.0;
                                }
                            }
                        }
                    }
                },
                |err| tracing::error!("cpal audio output error: {err}"),
                None,
            ) {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(e.into()));
                    return;
                }
            };
            if let Err(e) = stream.play() {
                let _ = ready_tx.send(Err(e.into()));
                return;
            }
            let _ = ready_tx.send(Ok(()));
            let _ = stop_rx.recv();
            drop(stream);
        })?;

    ready_rx.recv()??;
    Ok(AudioSinkHandle::Cpal {
        stop_tx,
        _thread: thread,
    })
}

#[cfg(test)]
mod tests {
    use super::{signal_level, OutputShared, SpectrumAnalyzer, SPECTRUM_BANDS};
    use crate::dsp::OUTPUT_SAMPLE_RATE;
    use std::f32::consts::PI;

    #[test]
    fn stereo_level_tracks_power_and_silence() {
        assert_eq!(signal_level(&[]), 0.0);
        assert_eq!(signal_level(&[0.0; 512]), 0.0);
        assert_eq!(signal_level(&[0.25, -0.25].repeat(256)), 0.25);
        assert!((signal_level(&[0.0, 1.0].repeat(256)) - 0.5_f32.sqrt()).abs() < 1e-6);
    }

    #[test]
    fn test_spectrum_detects_tone_and_decays_on_silence() {
        let shared = OutputShared::new();
        assert_eq!(shared.spectrum(), [0.0; SPECTRUM_BANDS]);

        // Generate 4096 frames (~85 ms, 16 windows) of a 440 Hz stereo sine wave at -6 dBFS
        let frames = 4096usize;
        let mut tone = Vec::with_capacity(frames * 2);
        for n in 0..frames {
            let s = 0.5 * (2.0 * PI * 440.0 * n as f32 / OUTPUT_SAMPLE_RATE as f32).sin();
            tone.push(s);
            tone.push(s);
        }
        shared.update_spectrum(&tone);

        let spec = shared.spectrum();
        for &v in &spec {
            assert!(v.is_finite() && (0.0..=1.0).contains(&v));
        }

        // Find the band closest to 440 Hz (mid-low band ~432 Hz, index 12)
        let freqs = SpectrumAnalyzer::band_frequencies_hz();
        let target_band = freqs
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (*a - 440.0).abs().total_cmp(&(*b - 440.0).abs()))
            .map(|(i, _)| i)
            .unwrap();
        let peak_val = spec[target_band];
        let far_high_val = spec[SPECTRUM_BANDS - 1];

        assert!(
            peak_val > 0.3,
            "expected mid-low band {target_band} ({:.1} Hz) > 0.3, got {peak_val}",
            freqs[target_band]
        );
        assert!(
            far_high_val < 0.05,
            "expected far-high band ({:.1} Hz) near 0, got {far_high_val}",
            freqs[SPECTRUM_BANDS - 1]
        );

        // Feed silence blocks and verify smooth monotonic decay toward 0.0
        let silence_block = vec![0.0f32; 256 * 2];
        let mut prev = peak_val;
        for _ in 0..8 {
            shared.update_spectrum(&silence_block);
            let cur = shared.spectrum()[target_band];
            assert!(
                cur < prev && cur >= 0.0,
                "expected smooth decay on silence: prev={prev}, cur={cur}"
            );
            prev = cur;
        }
        // Further pause/silence decay eventually reaches exact 0.0
        for _ in 0..64 {
            shared.decay_spectrum();
        }
        let final_spec = shared.spectrum();
        assert!(
            final_spec.iter().all(|&v| v == 0.0),
            "expected full decay to 0.0, got max={}",
            final_spec.iter().copied().fold(0.0f32, f32::max)
        );
    }
}
