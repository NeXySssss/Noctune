use crate::dsp::{r128_gain, EqSettings, OUTPUT_SAMPLE_RATE};
use crate::sink::{start_audio_sink, AudioSinkHandle, OutputShared};
use crate::source::{open_media_source, TrackMediaInput};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use ringbuf::traits::{Observer, Producer, Split};
use ringbuf::HeapRb;
use rubato::{FftFixedInOut, Resampler};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::Duration;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

/// Ring buffer holds ~0.5 seconds of 48kHz stereo f32 (48000 samples = ~192 KiB) — tiny RAM, zero underruns.
const RINGBUF_SAMPLES: usize = 48_000 * 2 / 2;

#[derive(Debug, Clone)]
pub struct PlayTrackRequest {
    pub track_id: String,
    pub media: TrackMediaInput,
    pub duration_ms: u64,
    pub r128_lufs: Option<f32>,
    pub r128_peak: Option<f32>,
    pub start_playing: bool,
}

#[derive(Debug, Clone)]
pub enum AudioCommand {
    LoadTrack(PlayTrackRequest),
    PreloadNext(PlayTrackRequest),
    SetPlaying(bool),
    SeekSecs(f64),
    Stop,
    SetVolume(f32),
    SetMuted(bool),
    SetEq(EqSettings),
    SetNormalization(bool),
    SetCrossfadeSecs(f32),
    Shutdown,
}

#[derive(Debug, Clone, Default)]
pub struct AudioTelemetry {
    pub track_id: Option<String>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub finished_counter: u64,
    pub gapless_switched_track_id: Option<String>,
    pub last_error: Option<String>,
}

pub struct AudioEngine {
    cmd_tx: Sender<AudioCommand>,
    shared: Arc<OutputShared>,
    telemetry: Arc<Mutex<AudioTelemetry>>,
    base_pos_frames: Arc<AtomicU64>,
    volume: Arc<Mutex<(f32, bool)>>,
    _sink: AudioSinkHandle,
}

impl AudioEngine {
    pub fn new(initial_volume: f32) -> Result<Self> {
        let rb = HeapRb::<f32>::new(RINGBUF_SAMPLES);
        let (prod, cons) = rb.split();

        let shared = Arc::new(OutputShared::new());
        shared.dsp.lock().set_volume(initial_volume, false);

        let sink = start_audio_sink(cons, shared.clone())?;
        let (cmd_tx, cmd_rx) = mpsc::channel::<AudioCommand>();
        let telemetry = Arc::new(Mutex::new(AudioTelemetry::default()));
        let base_pos_frames = Arc::new(AtomicU64::new(0));
        let volume = Arc::new(Mutex::new((initial_volume.clamp(0.0, 1.0), false)));

        let dec_shared = shared.clone();
        let dec_telemetry = telemetry.clone();
        let dec_base = base_pos_frames.clone();
        let dec_vol = volume.clone();

        std::thread::Builder::new()
            .name("ym-decoder".into())
            .spawn(move || {
                decoder_loop(cmd_rx, prod, dec_shared, dec_telemetry, dec_base, dec_vol);
            })
            .context("Failed to spawn audio decoder thread")?;

        Ok(Self {
            cmd_tx,
            shared,
            telemetry,
            base_pos_frames,
            volume,
            _sink: sink,
        })
    }

    pub fn send(&self, cmd: AudioCommand) {
        // Apply latency-critical commands IMMEDIATELY before the decoder thread even wakes up!
        match &cmd {
            AudioCommand::SetPlaying(p) => {
                self.shared.playing.store(*p, Ordering::Release);
                self.telemetry.lock().is_playing = *p;
            }
            AudioCommand::SetVolume(v) => {
                let mut g = self.volume.lock();
                g.0 = v.clamp(0.0, 1.0);
                self.shared.dsp.lock().set_volume(g.0, g.1);
            }
            AudioCommand::SetMuted(m) => {
                let mut g = self.volume.lock();
                g.1 = *m;
                self.shared.dsp.lock().set_volume(g.0, g.1);
            }
            AudioCommand::SetEq(eq) => {
                *self.shared.eq_dirty.lock() = Some(eq.clone());
            }
            _ => {}
        }
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn snapshot(&self) -> AudioTelemetry {
        let mut snap = self.telemetry.lock().clone();
        let played = self.shared.played_frames.load(Ordering::Relaxed);
        let base = self.base_pos_frames.load(Ordering::Relaxed);
        let total_frames = base.saturating_add(played);
        snap.position_secs = total_frames as f64 / OUTPUT_SAMPLE_RATE as f64;
        if snap.duration_secs > 0.0 && snap.position_secs > snap.duration_secs {
            snap.position_secs = snap.duration_secs;
        }
        snap.is_playing = self.shared.playing.load(Ordering::Acquire);
        snap
    }

    pub fn take_gapless_switch(&self) -> Option<String> {
        self.telemetry.lock().gapless_switched_track_id.take()
    }

    pub fn volume(&self) -> f32 {
        self.volume.lock().0
    }

    pub fn is_muted(&self) -> bool {
        self.volume.lock().1
    }
}

struct ActiveDecoder {
    req: PlayTrackRequest,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track_id_num: u32,
    resampler: Option<FftFixedInOut<f32>>,
    resamp_in_l: Vec<f32>,
    resamp_in_r: Vec<f32>,
    pending_out: Vec<f32>,
    pending_offset: usize,
    eof: bool,
}

impl ActiveDecoder {
    fn open(req: PlayTrackRequest) -> Result<Self> {
        let media_src = open_media_source(&req.media)?;
        let mss = MediaSourceStream::new(media_src, Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = req.media.extension_hint() {
            hint.with_extension(ext);
        }

        let probed = symphonia::default::get_probe().format(
            &hint,
            mss,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )?;

        let format = probed.format;
        let track = format
            .default_track()
            .ok_or_else(|| anyhow::anyhow!("No audio track found in stream"))?;
        let track_id_num = track.id;
        let src_rate = track.codec_params.sample_rate.unwrap_or(44_100);

        let decoder =
            symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;

        let resampler = if src_rate != OUTPUT_SAMPLE_RATE {
            Some(FftFixedInOut::<f32>::new(
                src_rate as usize,
                OUTPUT_SAMPLE_RATE as usize,
                1024,
                2,
            )?)
        } else {
            None
        };

        Ok(Self {
            req,
            format,
            decoder,
            track_id_num,
            resampler,
            resamp_in_l: Vec::with_capacity(4096),
            resamp_in_r: Vec::with_capacity(4096),
            pending_out: Vec::with_capacity(8192),
            pending_offset: 0,
            eof: false,
        })
    }

    fn seek(&mut self, secs: f64) -> Result<u64> {
        let secs = secs.max(0.0);
        let whole = secs.floor() as u64;
        let frac = secs - whole as f64;
        self.format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time: Time::new(whole, frac),
                track_id: Some(self.track_id_num),
            },
        )?;
        self.decoder.reset();
        self.resamp_in_l.clear();
        self.resamp_in_r.clear();
        self.pending_out.clear();
        self.pending_offset = 0;
        self.eof = false;
        Ok((secs * OUTPUT_SAMPLE_RATE as f64) as u64)
    }

    /// Decode next chunk into `self.pending_out` (48 kHz interleaved stereo `f32`).
    fn decode_next_packet(&mut self) -> Result<bool> {
        if self.eof {
            return Ok(false);
        }
        loop {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    self.eof = true;
                    return Ok(false);
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => {
                    self.eof = true;
                    return Err(e.into());
                }
            };
            if packet.track_id() != self.track_id_num {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(e) => return Err(e.into()),
            };
            let spec = *decoded.spec();
            let channels = spec.channels.count().max(1);
            let mut sbuf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            sbuf.copy_interleaved_ref(decoded);
            let samples = sbuf.samples();

            self.pending_out.clear();
            self.pending_offset = 0;

            if let Some(ref mut rs) = self.resampler {
                for frame in samples.chunks_exact(channels) {
                    let l = frame[0];
                    let r = if channels >= 2 { frame[1] } else { l };
                    self.resamp_in_l.push(l);
                    self.resamp_in_r.push(r);
                }
                let needed = rs.input_frames_next();
                while self.resamp_in_l.len() >= needed {
                    let chunk_l: Vec<f32> = self.resamp_in_l.drain(..needed).collect();
                    let chunk_r: Vec<f32> = self.resamp_in_r.drain(..needed).collect();
                    let out = rs.process(&[chunk_l, chunk_r], None)?;
                    if out.len() == 2 {
                        let n = out[0].len();
                        self.pending_out.reserve(n * 2);
                        for i in 0..n {
                            self.pending_out.push(out[0][i]);
                            self.pending_out.push(out[1][i]);
                        }
                    }
                }
                if !self.pending_out.is_empty() {
                    return Ok(true);
                }
            } else {
                let n_frames = samples.len() / channels;
                self.pending_out.reserve(n_frames * 2);
                for frame in samples.chunks_exact(channels) {
                    let l = frame[0];
                    let r = if channels >= 2 { frame[1] } else { l };
                    self.pending_out.push(l);
                    self.pending_out.push(r);
                }
                if !self.pending_out.is_empty() {
                    return Ok(true);
                }
            }
        }
    }
}

fn decoder_loop(
    cmd_rx: Receiver<AudioCommand>,
    mut prod: ringbuf::HeapProd<f32>,
    shared: Arc<OutputShared>,
    telemetry: Arc<Mutex<AudioTelemetry>>,
    base_pos_frames: Arc<AtomicU64>,
    _volume: Arc<Mutex<(f32, bool)>>,
) {
    let mut active: Option<ActiveDecoder> = None;
    let mut preloaded: Option<ActiveDecoder> = None;
    let mut norm_enabled = true;
    let mut _crossfade_secs = 0.0f32;
    let mut flush_ring = false;

    loop {
        // Drain all pending commands first
        loop {
            let cmd = if active.is_none() {
                match cmd_rx.recv_timeout(Duration::from_millis(25)) {
                    Ok(c) => Ok(c),
                    Err(mpsc::RecvTimeoutError::Timeout) => Err(TryRecvError::Empty),
                    Err(mpsc::RecvTimeoutError::Disconnected) => Err(TryRecvError::Disconnected),
                }
            } else {
                cmd_rx.try_recv()
            };

            match cmd {
                Ok(AudioCommand::Shutdown) | Err(TryRecvError::Disconnected) => {
                    shared.playing.store(false, Ordering::Release);
                    return;
                }
                Ok(AudioCommand::LoadTrack(req)) => {
                    shared.playing.store(false, Ordering::Release);
                    {
                        let mut t = telemetry.lock();
                        t.track_id = Some(req.track_id.clone());
                        t.duration_secs = req.duration_ms as f64 / 1000.0;
                        t.is_buffering = true;
                        t.last_error = None;
                    }
                    // If this exact track was already preloaded for gapless, grab it instantly!
                    let opened = if preloaded
                        .as_ref()
                        .map(|p| p.req.track_id == req.track_id)
                        .unwrap_or(false)
                    {
                        Ok(preloaded.take().unwrap())
                    } else {
                        preloaded = None;
                        ActiveDecoder::open(req.clone())
                    };

                    match opened {
                        Ok(dec) => {
                            apply_track_norm(&shared, &dec.req, norm_enabled);
                            shared.flush_requested.store(true, Ordering::Release);
                            base_pos_frames.store(0, Ordering::Relaxed);
                            shared.played_frames.store(0, Ordering::Relaxed);
                            active = Some(dec);
                            flush_ring = true;
                            {
                                let mut t = telemetry.lock();
                                t.is_buffering = false;
                                t.is_playing = req.start_playing;
                            }
                            shared.playing.store(req.start_playing, Ordering::Release);
                        }
                        Err(e) => {
                            tracing::error!("Failed to open audio stream for {}: {e:#}", req.track_id);
                            active = None;
                            let mut t = telemetry.lock();
                            t.is_buffering = false;
                            t.is_playing = false;
                            t.last_error = Some(format!("Ошибка декодирования: {e}"));
                        }
                    }
                }
                Ok(AudioCommand::PreloadNext(req)) => {
                    if preloaded
                        .as_ref()
                        .map(|p| p.req.track_id != req.track_id)
                        .unwrap_or(true)
                    {
                        match ActiveDecoder::open(req) {
                            Ok(dec) => preloaded = Some(dec),
                            Err(e) => tracing::warn!("Gapless preload skipped: {e:#}"),
                        }
                    }
                }
                Ok(AudioCommand::SeekSecs(secs)) => {
                    if let Some(ref mut dec) = active {
                        match dec.seek(secs) {
                            Ok(frame_pos) => {
                                shared.flush_requested.store(true, Ordering::Release);
                                base_pos_frames.store(frame_pos, Ordering::Relaxed);
                                shared.played_frames.store(0, Ordering::Relaxed);
                                flush_ring = true;
                            }
                            Err(e) => tracing::warn!("Seek failed: {e:#}"),
                        }
                    }
                }
                Ok(AudioCommand::Stop) => {
                    shared.playing.store(false, Ordering::Release);
                    shared.flush_requested.store(true, Ordering::Release);
                    active = None;
                    preloaded = None;
                    base_pos_frames.store(0, Ordering::Relaxed);
                    shared.played_frames.store(0, Ordering::Relaxed);
                    let mut t = telemetry.lock();
                    t.is_playing = false;
                    t.is_buffering = false;
                }
                Ok(AudioCommand::SetNormalization(en)) => {
                    norm_enabled = en;
                    if let Some(ref dec) = active {
                        apply_track_norm(&shared, &dec.req, norm_enabled);
                    } else {
                        shared.dsp.lock().set_norm_gain(1.0);
                    }
                }
                Ok(AudioCommand::SetCrossfadeSecs(s)) => {
                    _crossfade_secs = s.clamp(0.0, 10.0);
                }
                Ok(AudioCommand::SetPlaying(_))
                | Ok(AudioCommand::SetVolume(_))
                | Ok(AudioCommand::SetMuted(_))
                | Ok(AudioCommand::SetEq(_)) => {}
                Err(TryRecvError::Empty) => break,
            }
        }

        if flush_ring {
            // Let the real-time consumer drain quickly when paused, or simply overwrite smoothly.
            flush_ring = false;
        }

        let Some(dec) = active.as_mut() else {
            continue;
        };

        // Wait briefly if ringbuf has plenty of samples already
        if prod.vacant_len() < 2048 {
            std::thread::sleep(Duration::from_millis(4));
            continue;
        }

        // Push pending samples first
        if dec.pending_offset < dec.pending_out.len() {
            let pushed = prod.push_slice(&dec.pending_out[dec.pending_offset..]);
            dec.pending_offset += pushed;
            if dec.pending_offset < dec.pending_out.len() {
                std::thread::sleep(Duration::from_millis(3));
                continue;
            }
        }

        match dec.decode_next_packet() {
            Ok(true) => {
                let pushed = prod.push_slice(&dec.pending_out[dec.pending_offset..]);
                dec.pending_offset += pushed;
            }
            Ok(false) => {
                // End of current track!
                // If gapless next track is preloaded, switch seamlessly with ZERO gap!
                if let Some(next_dec) = preloaded.take() {
                    let next_id = next_dec.req.track_id.clone();
                    let next_dur = next_dec.req.duration_ms as f64 / 1000.0;
                    apply_track_norm(&shared, &next_dec.req, norm_enabled);
                    base_pos_frames.store(0, Ordering::Relaxed);
                    shared.played_frames.store(0, Ordering::Relaxed);
                    active = Some(next_dec);
                    let mut t = telemetry.lock();
                    t.track_id = Some(next_id.clone());
                    t.duration_secs = next_dur;
                    t.gapless_switched_track_id = Some(next_id);
                    t.finished_counter = t.finished_counter.wrapping_add(1);
                } else {
                    // Wait for ringbuf to finish playing out remaining buffered samples
                    if prod.occupied_len() > 256 && shared.playing.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    active = None;
                    shared.playing.store(false, Ordering::Release);
                    let mut t = telemetry.lock();
                    t.is_playing = false;
                    t.finished_counter = t.finished_counter.wrapping_add(1);
                }
            }
            Err(e) => {
                tracing::error!("Audio decode error: {e:#}");
                active = None;
                shared.playing.store(false, Ordering::Release);
                let mut t = telemetry.lock();
                t.is_playing = false;
                t.last_error = Some(format!("Ошибка воспроизведения: {e}"));
                t.finished_counter = t.finished_counter.wrapping_add(1);
            }
        }
    }
}

fn apply_track_norm(shared: &OutputShared, req: &PlayTrackRequest, enabled: bool) {
    let g = if enabled {
        match (req.r128_lufs, req.r128_peak) {
            (Some(i), Some(tp)) => r128_gain(i, tp),
            _ => 1.0,
        }
    } else {
        1.0
    };
    shared.dsp.lock().set_norm_gain(g);
}
