use crate::dsp::{DspProcessor, EqSettings, OUTPUT_SAMPLE_RATE};
use anyhow::Result;
use parking_lot::Mutex;
use ringbuf::traits::Consumer;
#[cfg(any(test, target_os = "linux"))]
use ringbuf::traits::Split;
use ringbuf::HeapCons;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

pub const SPECTRUM_BANDS: usize = 32;
pub static OUTPUT_SHORT_BLOCKS: AtomicU64 = AtomicU64::new(0);
const FFT_SIZE: usize = 2048;
const FFT_HOP: usize = 512;
const SPECTRUM_MIN_HZ: f32 = 34.0;
const SPECTRUM_MAX_HZ: f32 = 16_000.0;
const SPECTRUM_MIN_DB: f32 = -60.0;
const SPECTRUM_MAX_DB: f32 = -6.0;
const SPECTRUM_ATTACK: f32 = 0.62;
const SPECTRUM_RELEASE: f32 = 0.20;

/// Zero-allocation real-time 32-band logarithmic FFT spectrum analyzer (2048-pt Hann window,
/// ~23.4 Hz bin resolution, 512-sample hop, +3.5 dB/oct pink spectral tilt, and adaptive ceiling).
pub struct SpectrumAnalyzer {
    hann: [f32; FFT_SIZE],
    bitrev: [u16; FFT_SIZE],
    cos_tab: Vec<f32>,
    sin_tab: Vec<f32>,
    fft_re: [f32; FFT_SIZE],
    fft_im: [f32; FFT_SIZE],
    ring: [f32; FFT_SIZE],
    ring_pos: usize,
    hop_accum: usize,
    bin_ranges: [(usize, usize); SPECTRUM_BANDS],
    tilt_gain_db: [f32; SPECTRUM_BANDS],
    smoothed: [f32; SPECTRUM_BANDS],
    agc_peak_db: f32,
}

impl SpectrumAnalyzer {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1) as f32;
        let hann = std::array::from_fn(|n| {
            0.5 * (1.0 - (2.0 * PI * n as f32 / FFT_SIZE as f32).cos())
        });
        let bits = FFT_SIZE.trailing_zeros() as usize;
        let bitrev = std::array::from_fn(|i| {
            let mut x = i;
            let mut r = 0usize;
            for _ in 0..bits {
                r = (r << 1) | (x & 1);
                x >>= 1;
            }
            r as u16
        });

        let half = FFT_SIZE / 2;
        let mut cos_tab = Vec::with_capacity(half);
        let mut sin_tab = Vec::with_capacity(half);
        for k in 0..half {
            let ang = -2.0 * PI * k as f32 / FFT_SIZE as f32;
            cos_tab.push(ang.cos());
            sin_tab.push(ang.sin());
        }

        let bin_hz = sr / FFT_SIZE as f32;
        let max_bin = half - 1;
        let ratio = SPECTRUM_MAX_HZ / SPECTRUM_MIN_HZ;
        let mut bin_ranges = [(1usize, 1usize); SPECTRUM_BANDS];
        let mut tilt_gain_db = [0.0f32; SPECTRUM_BANDS];

        for b in 0..SPECTRUM_BANDS {
            let t0 = (b as f32 - 0.5).max(0.0) / SPECTRUM_BANDS as f32;
            let t1 = ((b as f32 + 0.5) / SPECTRUM_BANDS as f32).min(1.0);
            let f_lo = SPECTRUM_MIN_HZ * ratio.powf(t0);
            let f_hi = SPECTRUM_MIN_HZ * ratio.powf(t1);
            let f_mid = SPECTRUM_MIN_HZ * ratio.powf(b as f32 / (SPECTRUM_BANDS - 1) as f32);

            let mut lo = (f_lo / bin_hz).floor() as usize;
            let mut hi = (f_hi / bin_hz).ceil() as usize;
            lo = lo.clamp(1, max_bin);
            hi = hi.clamp(lo, max_bin);
            bin_ranges[b] = (lo, hi);

            // Compensate -3 dB/oct natural music roll-off above 250 Hz while gently taming sub-bass mud
            tilt_gain_db[b] = (f_mid / 250.0).log2() * 3.5;
        }

        Self {
            hann,
            bitrev,
            cos_tab,
            sin_tab,
            fft_re: [0.0; FFT_SIZE],
            fft_im: [0.0; FFT_SIZE],
            ring: [0.0; FFT_SIZE],
            ring_pos: 0,
            hop_accum: 0,
            bin_ranges,
            tilt_gain_db,
            smoothed: [0.0; SPECTRUM_BANDS],
            agc_peak_db: SPECTRUM_MAX_DB,
        }
    }

    /// Logarithmic center frequencies (Hz) for the 32 bands (~34 Hz .. ~16 kHz).
    pub fn band_frequencies_hz() -> [f32; SPECTRUM_BANDS] {
        let ratio = SPECTRUM_MAX_HZ / SPECTRUM_MIN_HZ;
        let denom = (SPECTRUM_BANDS - 1) as f32;
        std::array::from_fn(|b| SPECTRUM_MIN_HZ * ratio.powf(b as f32 / denom))
    }

    /// Accumulate interleaved stereo f32 samples and run an overlapped 2048-pt FFT every 512 frames.
    /// Performs zero heap allocations on the real-time audio path.
    pub fn process_interleaved(
        &mut self,
        interleaved: &[f32],
        out: &[AtomicU32; SPECTRUM_BANDS],
    ) {
        for pair in interleaved.as_chunks::<2>().0 {
            self.ring[self.ring_pos] = 0.5 * (pair[0] + pair[1]);
            self.ring_pos = (self.ring_pos + 1) & (FFT_SIZE - 1);
            self.hop_accum += 1;
            if self.hop_accum >= FFT_HOP {
                self.hop_accum = 0;
                self.compute_and_store(out);
            }
        }
    }

    /// Smoothly decay all 32 bands toward 0.0 when paused or silent.
    pub fn decay_silence(&mut self, out: &[AtomicU32; SPECTRUM_BANDS]) {
        self.ring.fill(0.0);
        self.hop_accum = 0;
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

    fn compute_and_store(&mut self, out: &[AtomicU32; SPECTRUM_BANDS]) {
        // Permute sliding circular buffer with Hann window into bit-reversed FFT arrays.
        let mut src = self.ring_pos;
        for n in 0..FFT_SIZE {
            let rev = self.bitrev[n] as usize;
            self.fft_re[rev] = self.ring[src] * self.hann[n];
            self.fft_im[rev] = 0.0;
            src = (src + 1) & (FFT_SIZE - 1);
        }

        // Iterative in-place radix-2 Cooley-Tukey FFT.
        let mut half_size = 1usize;
        let mut step = FFT_SIZE / 2;
        while half_size < FFT_SIZE {
            let block = half_size * 2;
            let mut start = 0usize;
            while start < FFT_SIZE {
                let mut tw = 0usize;
                for j in 0..half_size {
                    let a = start + j;
                    let b = a + half_size;
                    let c = self.cos_tab[tw];
                    let s = self.sin_tab[tw];
                    let br = self.fft_re[b];
                    let bi = self.fft_im[b];
                    let tr = br * c - bi * s;
                    let ti = br * s + bi * c;
                    let ar = self.fft_re[a];
                    let ai = self.fft_im[a];
                    self.fft_re[b] = ar - tr;
                    self.fft_im[b] = ai - ti;
                    self.fft_re[a] = ar + tr;
                    self.fft_im[a] = ai + ti;
                    tw += step;
                }
                start += block;
            }
            half_size = block;
            step >>= 1;
        }

        // Coherent gain of Hann window for a full-scale sine wave is N / 4.
        let inv_norm_sq = (4.0 / FFT_SIZE as f32) * (4.0 / FFT_SIZE as f32);

        let mut band_dbs = [SPECTRUM_MIN_DB; SPECTRUM_BANDS];
        let mut frame_max_db = SPECTRUM_MIN_DB;
        for b in 0..SPECTRUM_BANDS {
            let (lo, hi) = self.bin_ranges[b];
            let mut energy_sum = 0.0f32;
            let mut peak_sq = 0.0f32;
            for k in lo..=hi {
                let re = self.fft_re[k];
                let im = self.fft_im[k];
                let mag_sq = (re * re + im * im) * inv_norm_sq;
                energy_sum += mag_sq;
                if mag_sq > peak_sq {
                    peak_sq = mag_sq;
                }
            }
            let count = (hi - lo + 1) as f32;
            let rms_sq = energy_sum / count;
            // Blend bin peak and band RMS so pure sine tones remain sharp while dense mixes show power.
            let mag = (rms_sq * 0.5 + peak_sq * 0.5).sqrt();
            let raw_db = if mag > 1e-7 {
                20.0 * mag.log10() + self.tilt_gain_db[b]
            } else {
                SPECTRUM_MIN_DB
            };
            band_dbs[b] = raw_db;
            if raw_db > frame_max_db {
                frame_max_db = raw_db;
            }
        }

        // Gentle adaptive peak ceiling so quiet passages stay expressive and loud masters stay clean.
        let clamped_peak = frame_max_db.clamp(SPECTRUM_MIN_DB + 18.0, 2.0);
        if clamped_peak > self.agc_peak_db {
            self.agc_peak_db += (clamped_peak - self.agc_peak_db) * 0.15;
        } else {
            self.agc_peak_db += (clamped_peak - self.agc_peak_db) * 0.008;
        }
        let ceiling_db = (0.55 * SPECTRUM_MAX_DB + 0.45 * self.agc_peak_db).clamp(-26.0, 0.0);
        let db_span = (ceiling_db - SPECTRUM_MIN_DB).max(18.0);

        for b in 0..SPECTRUM_BANDS {
            let target = ((band_dbs[b] - SPECTRUM_MIN_DB) / db_span).clamp(0.0, 1.0);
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
    pub volume_bits: AtomicU32,
    pub muted: AtomicBool,
    pub(crate) level_bits: AtomicU32,
    pub(crate) speed_bits: AtomicU32,
    pub eq_dirty: Mutex<Option<EqSettings>>,
    pub spectrum: [AtomicU32; SPECTRUM_BANDS],
    spectrum_analyzer: Mutex<Box<SpectrumAnalyzer>>,
}

impl OutputShared {
    pub fn new(initial_volume: f32) -> Self {
        let vol = initial_volume.clamp(0.0, 1.0);
        Self {
            dsp: Mutex::new(DspProcessor::new(OUTPUT_SAMPLE_RATE)),
            playing: AtomicBool::new(false),
            flush_requested: AtomicBool::new(false),
            played_frames: AtomicU64::new(0),
            volume_bits: AtomicU32::new(vol.to_bits()),
            muted: AtomicBool::new(false),
            level_bits: AtomicU32::new(0),
            speed_bits: AtomicU32::new(1.0f32.to_bits()),
            eq_dirty: Mutex::new(None),
            spectrum: std::array::from_fn(|_| AtomicU32::new(0)),
            spectrum_analyzer: Mutex::new(Box::new(SpectrumAnalyzer::new(OUTPUT_SAMPLE_RATE))),
        }
    }

    pub fn set_volume(&self, volume: f32, muted: bool) {
        self.volume_bits
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.muted.store(muted, Ordering::Release);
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
    let vol = f32::from_bits(shared.volume_bits.load(Ordering::Relaxed));
    let muted = shared.muted.load(Ordering::Acquire);

    let mut dsp = shared.dsp.lock();
    if flushed {
        dsp.reset_source_frame_accum();
    }
    if let Some(mut dirty) = shared.eq_dirty.try_lock()
        && let Some(eq) = dirty.take() {
            dsp.apply_eq(&eq);
        }
    dsp.set_volume(vol, muted);
    dsp.set_playing(is_playing);

    if !is_playing && dsp.is_effectively_silent() {
        out.fill(0.0);
        shared.level_bits.store(0, Ordering::Relaxed);
        shared.decay_spectrum();
        return;
    }

    let popped = cons.pop_slice(out);
    if popped < out.len() {
        if is_playing && !flushed {
            OUTPUT_SHORT_BLOCKS.fetch_add(1, Ordering::Relaxed);
        }
        out[popped..].fill(0.0);
    }
    if popped > 0 {
        let speed = f32::from_bits(shared.speed_bits.load(Ordering::Relaxed)) as f64;
        let source_frames = dsp.advance_source_frames((popped / 2) as f64, speed);
        shared
            .played_frames
            .fetch_add(source_frames, Ordering::Relaxed);
    }

    // Apply EQ first so both signal level and FFT spectrum reflect the user's EQ curve
    // while staying independent of master volume.
    dsp.apply_eq_interleaved(out);
    shared
        .level_bits
        .store(signal_level(out).to_bits(), Ordering::Relaxed);
    if is_playing {
        shared.update_spectrum(out);
    } else {
        shared.decay_spectrum();
    }
    dsp.apply_output_gain(out);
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
        quit_tx: pipewire::channel::Sender<()>,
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
            Self::PipeWire { stop, quit_tx, .. } => {
                stop.store(true, Ordering::Release);
                let _ = quit_tx.send(());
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
                Ok(handle)
            }
            Err((err, returned_cons)) => {
                tracing::warn!("PipeWire sink unavailable ({err:#}), falling back to cpal");
                start_cpal_sink(returned_cons, shared)
            }
        }
    }

    #[cfg(target_os = "android")]
    {
        start_android_sink(cons, shared)
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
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

    let pw_runtime_ok = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| std::path::PathBuf::from(d).join("pipewire-0").exists())
        .unwrap_or(false);
    if !pw_runtime_ok {
        return Err((anyhow::anyhow!("pipewire-0 socket not found"), cons));
    }

    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = stop.clone();
    let cons_slot = Arc::new(Mutex::new(Some(cons)));
    let cons_thread = cons_slot.clone();
    let (quit_tx, quit_rx) = pw::channel::channel::<()>();
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);

    let thread = match std::thread::Builder::new()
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

            let _quit_attached = quit_rx.attach(mainloop.loop_(), {
                let ml = mainloop.clone();
                move |_| ml.quit()
            });

            let mut cons_opt: Option<HeapCons<f32>> = None;
            let cons_for_cb = cons_thread.clone();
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
                    if cons_opt.is_none() {
                        cons_opt = cons_for_cb.lock().take();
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

            let Some(pod) = Pod::from_bytes(&values) else {
                let _ = ready_tx.send(Err(anyhow::anyhow!("Invalid SPA format pod")));
                return;
            };
            let mut params = [pod];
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
        }) {
        Ok(t) => t,
        Err(e) => {
            let recovered = cons_slot.lock().take();
            if let Some(c) = recovered {
                return Err((anyhow::anyhow!("spawn ym-pipewire: {e}"), c));
            }
            unreachable!("consumer never moved before thread spawn");
        }
    };

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(AudioSinkHandle::PipeWire {
            stop,
            quit_tx,
            _thread: thread,
        }),
        Ok(Err(e)) => {
            let _ = quit_tx.send(());
            let _ = thread.join();
            let recovered = cons_slot
                .lock()
                .take()
                .unwrap_or_else(|| ringbuf::HeapRb::<f32>::new(4).split().1);
            Err((e, recovered))
        }
        Err(e) => {
            let _ = thread.join();
            let recovered = cons_slot
                .lock()
                .take()
                .unwrap_or_else(|| ringbuf::HeapRb::<f32>::new(4).split().1);
            Err((anyhow::anyhow!("PipeWire thread exited prematurely: {e}"), recovered))
        }
    }
}

// Oboe's default output follows Android's media route. Keep the engine's stereo
// 48 kHz clock across route changes, even when the new hardware runs at 44.1 kHz.
#[cfg(target_os = "android")]
fn start_android_sink(cons: HeapCons<f32>, shared: Arc<OutputShared>) -> Result<AudioSinkHandle> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::mpsc::{channel, sync_channel, RecvTimeoutError};
    use std::time::Duration;

    let (ready_tx, ready_rx) = sync_channel::<Result<()>>(1);
    let (stop_tx, stop_rx) = channel();
    let thread = std::thread::Builder::new().name("ym-media-route".into()).spawn(move || {
        let input = Arc::new(Mutex::new(cons));
        let mut started = false;
        loop {
            let failed = Arc::new(AtomicBool::new(false));
            let open = || -> Result<cpal::Stream> {
                let device = cpal::default_host().default_output_device()
                    .ok_or_else(|| anyhow::anyhow!("No Android media output"))?;
                let config = cpal::StreamConfig {
                    channels: 2,
                    sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                    buffer_size: cpal::BufferSize::Default,
                };
                let source = input.clone();
                let state = shared.clone();
                let disconnect = failed.clone();
                let stream = device.build_output_stream(&config,
                    move |data: &mut [f32], _| {
                        if let Some(mut consumer) = source.try_lock() {
                            render_audio_block(&mut consumer, &state, data);
                        } else { data.fill(0.0); }
                    },
                    move |_| disconnect.store(true, Ordering::Release), None)?;
                stream.play()?;
                Ok(stream)
            };
            match open() {
                Ok(stream) => {
                    if !started { let _ = ready_tx.send(Ok(())); started = true; }
                    // Both Oboe error callbacks may fire. Only this owner may
                    // destroy or reopen the stream, never the callback itself.
                    while !failed.load(Ordering::Acquire) {
                        if !matches!(stop_rx.recv_timeout(Duration::from_millis(300)), Err(RecvTimeoutError::Timeout)) {
                            return;
                        }
                    }
                    drop(stream);
                }
                Err(err) if !started => { let _ = ready_tx.send(Err(err)); return; }
                Err(_) => {}
            }
            if !matches!(stop_rx.recv_timeout(Duration::from_millis(750)), Err(RecvTimeoutError::Timeout)) {
                return;
            }
        }
    })?;
    ready_rx.recv()??;
    Ok(AudioSinkHandle::Cpal { stop_tx, _thread: thread })
}

#[cfg(not(target_os = "android"))]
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
        let shared = OutputShared::new(1.0);
        assert_eq!(shared.spectrum(), [0.0; SPECTRUM_BANDS]);

        // Generate 8192 frames (~170 ms, 16 hops) of a 440 Hz stereo sine wave so initial ring-fill transient decays
        let frames = 8192usize;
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

        // Find the band closest to 440 Hz and ensure sharp frequency localization
        let freqs = SpectrumAnalyzer::band_frequencies_hz();
        let target_band = freqs
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (*a - 440.0).abs().total_cmp(&(*b - 440.0).abs()))
            .map(|(i, _)| i)
            .unwrap();
        let peak_val = spec[target_band];
        let sub_bass_val = spec[0];
        let far_high_val = spec[SPECTRUM_BANDS - 1];

        assert!(
            peak_val > 0.3,
            "expected band {target_band} ({:.1} Hz) > 0.3, got {peak_val}",
            freqs[target_band]
        );
        assert!(
            sub_bass_val < 0.05 && far_high_val < 0.05,
            "expected crisp 2048-pt FFT selectivity (sub={sub_bass_val}, high={far_high_val})"
        );

        // Feed silence hops and verify smooth monotonic decay toward 0.0
        let silence_block = vec![0.0f32; 512 * 2];
        let mut prev = peak_val;
        for _ in 0..6 {
            shared.update_spectrum(&silence_block);
            let cur = shared.spectrum()[target_band];
            assert!(
                cur < prev && cur >= 0.0,
                "expected smooth decay on silence: prev={prev}, cur={cur}"
            );
            prev = cur;
        }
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
