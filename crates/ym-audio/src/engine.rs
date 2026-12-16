use crate::dj::{
    compute_beatmatch_ratio, pick_auto_club_style, DjConfig, DjSetMode, DjTransitionProcessor,
    DjTransitionStyle, TrackDjAnalysis,
};
use crate::dsp::{r128_gain, EqSettings, OUTPUT_SAMPLE_RATE};
use crate::neural_dj::find_sample_accurate_splice_lag;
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

/// Ring buffer holds 1.5 seconds of 48kHz stereo f32 (144000 samples = ~576 KiB) — absorbs CPU/game spikes with zero underruns.
const RINGBUF_SAMPLES: usize = 48_000 * 2 * 3 / 2;

#[derive(Debug, Clone)]
pub struct PlayTrackRequest {
    pub track_id: String,
    pub media: TrackMediaInput,
    pub duration_ms: u64,
    pub r128_lufs: Option<f32>,
    pub r128_peak: Option<f32>,
    pub start_playing: bool,
    pub start_position_secs: f64,
    pub dj_analysis: Option<TrackDjAnalysis>,
}

#[derive(Debug, Clone)]
pub struct PreRenderedTransition {
    pub from_track_id: String,
    pub to_track_id: String,
    /// Exact timestamp (seconds) in Track A where `pcm_48k` starts.
    pub trigger_at_secs: f64,
    /// Exact timestamp (seconds) in Track B where Deck B resumes right after `pcm_48k` finishes.
    pub resume_b_at_secs: f64,
    /// Pre-rendered interleaved 48 kHz stereo f32 PCM (already R128 normalized!).
    pub pcm_48k: Vec<f32>,
    /// Label displayed in the DJ HUD.
    pub fx_label: String,
    /// If true, fire as soon as Deck A reaches `trigger_at_secs` (or immediately if already past it).
    pub immediate: bool,
}

#[derive(Debug, Clone)]
pub enum AudioCommand {
    LoadTrack(PlayTrackRequest),
    PreloadNext(PlayTrackRequest),
    ClearPreload,
    UpdateTrackDjAnalysis {
        track_id: String,
        analysis: TrackDjAnalysis,
    },
    SetPreRenderedTransition(PreRenderedTransition),
    SetDjConfig(DjConfig),
    TriggerDjMixNow,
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
    pub dj_mixing: bool,
    pub dj_mix_progress: f32,
    pub dj_active_fx: String,
    pub dj_next_track_id: Option<String>,
    pub current_bpm: Option<f32>,
    pub current_camelot: Option<String>,
    pub next_bpm: Option<f32>,
    pub next_camelot: Option<String>,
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

    /// Approximate RMS of the latest output block before volume scaling.
    pub fn signal_level(&self) -> f32 {
        f32::from_bits(self.shared.level_bits.load(Ordering::Relaxed))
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
    decoded_frames: u64,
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
            decoded_frames: 0,
            eof: false,
        })
    }

    fn decoded_secs(&self) -> f64 {
        self.decoded_frames as f64 / OUTPUT_SAMPLE_RATE as f64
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
        let fpos = (secs * OUTPUT_SAMPLE_RATE as f64) as u64;
        self.decoded_frames = fpos;
        Ok(fpos)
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
                    self.decoded_frames += (self.pending_out.len() / 2) as u64;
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
                    self.decoded_frames += (self.pending_out.len() / 2) as u64;
                    return Ok(true);
                }
            }
        }
    }
}

struct ActiveNeuralPlayback {
    transition: PreRenderedTransition,
    /// Current sample offset (interleaved stereo, always even) in `transition.pcm_48k`.
    offset: usize,
    /// Short 20ms tail splice from Deck A blended over the first 20ms of `pcm_48k`.
    entry_blend: Vec<f32>,
    /// Short 20ms tail of `pcm_48k` saved to blend cleanly into Deck B on handoff.
    exit_blend_frames: usize,
}

fn track_norm_gain(req: &PlayTrackRequest, norm_enabled: bool) -> f32 {
    if !norm_enabled {
        return 1.0;
    }
    match (req.r128_lufs, req.r128_peak) {
        (Some(i), Some(tp)) => r128_gain(i, tp),
        _ => 1.0,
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
    // Keep sink norm_gain fixed at 1.0 FOREVER — all R128 loudness scaling happens per-sample
    // BEFORE pushing into ringbuf so there is NEVER a volume spike/dip across transitions!
    shared.dsp.lock().set_norm_gain(1.0);

    let mut active: Option<ActiveDecoder> = None;
    let mut preloaded: Option<ActiveDecoder> = None;
    let mut preload_gen: u64 = 0;
    let mut preload_inflight_id: Option<String> = None;
    let (preload_tx, preload_rx) = mpsc::channel::<(u64, ActiveDecoder)>();
    let mut pending_neural: Option<PreRenderedTransition> = None;
    let mut active_neural: Option<ActiveNeuralPlayback> = None;
    let mut norm_enabled = true;
    let mut crossfade_secs = 0.0f32;
    let mut dj_cfg = DjConfig::default();
    let mut dj_proc: Option<DjTransitionProcessor> = None;
    let mut manual_mix_now = false;
    let mut mix_counter = 0u64;
    let mut mix_out_buf: Vec<f32> = Vec::with_capacity(8192);
    let mut scaled_buf: Vec<f32> = Vec::with_capacity(8192);
    let mut flush_ring = false;

    loop {
        // Harvest any background-opened next track without blocking decoding!
        while let Ok((req_gen, dec)) = preload_rx.try_recv() {
            if req_gen == preload_gen && dj_proc.is_none() && active_neural.is_none() {
                let nb = dec
                    .req
                    .dj_analysis
                    .as_ref()
                    .map(|a| a.bpm)
                    .filter(|&b| b > 0.0);
                let nc = dec
                    .req
                    .dj_analysis
                    .as_ref()
                    .map(|a| a.camelot.clone())
                    .filter(|s| !s.is_empty());
                preload_inflight_id = None;
                preloaded = Some(dec);
                let mut t = telemetry.lock();
                t.next_bpm = nb;
                t.next_camelot = nc;
            }
        }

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
                    dj_proc = None;
                    active_neural = None;
                    pending_neural = None;
                    manual_mix_now = false;
                    {
                        let mut t = telemetry.lock();
                        t.track_id = Some(req.track_id.clone());
                        t.duration_secs = req.duration_ms as f64 / 1000.0;
                        t.is_buffering = true;
                        t.last_error = None;
                        t.dj_mixing = false;
                        t.dj_mix_progress = 0.0;
                        t.dj_active_fx.clear();
                        t.dj_next_track_id = None;
                        t.current_bpm = req.dj_analysis.as_ref().map(|a| a.bpm).filter(|&b| b > 0.0);
                        t.current_camelot = req
                            .dj_analysis
                            .as_ref()
                            .map(|a| a.camelot.clone())
                            .filter(|s| !s.is_empty());
                    }
                    // If this exact track was already preloaded for gapless, grab it instantly!
                    preload_gen = preload_gen.wrapping_add(1);
                    preload_inflight_id = None;
                    let opened = if preloaded
                        .as_ref()
                        .map(|p| p.req.track_id == req.track_id)
                        .unwrap_or(false)
                    {
                        let mut d = preloaded.take().unwrap();
                        if d.req.dj_analysis.is_none() {
                            d.req.dj_analysis = req.dj_analysis.clone();
                        }
                        Ok(d)
                    } else {
                        preloaded = None;
                        ActiveDecoder::open(req.clone())
                    };

                    match opened {
                        Ok(mut dec) => {
                            let mut init_frame = 0u64;
                            if req.start_position_secs > 0.25 {
                                if let Ok(fpos) = dec.seek(req.start_position_secs) {
                                    init_frame = fpos;
                                }
                            }
                            shared.flush_requested.store(true, Ordering::Release);
                            base_pos_frames.store(init_frame, Ordering::Relaxed);
                            shared.played_frames.store(0, Ordering::Relaxed);
                            let cur_bpm = dec
                                .req
                                .dj_analysis
                                .as_ref()
                                .map(|a| a.bpm)
                                .filter(|&b| b > 0.0);
                            let cur_cam = dec
                                .req
                                .dj_analysis
                                .as_ref()
                                .map(|a| a.camelot.clone())
                                .filter(|s| !s.is_empty());
                            active = Some(dec);
                            flush_ring = true;
                            {
                                let mut t = telemetry.lock();
                                t.is_buffering = false;
                                t.is_playing = req.start_playing;
                                t.current_bpm = cur_bpm;
                                t.current_camelot = cur_cam;
                                t.next_bpm = None;
                                t.next_camelot = None;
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
                Ok(AudioCommand::ClearPreload) => {
                    preload_gen = preload_gen.wrapping_add(1);
                    preload_inflight_id = None;
                    if dj_proc.is_none() && active_neural.is_none() {
                        preloaded = None;
                        pending_neural = None;
                        let mut t = telemetry.lock();
                        t.next_bpm = None;
                        t.next_camelot = None;
                    }
                }
                Ok(AudioCommand::PreloadNext(req)) => {
                    let already_ready = preloaded
                        .as_ref()
                        .map(|p| p.req.track_id == req.track_id)
                        .unwrap_or(false);
                    let already_inflight = preload_inflight_id.as_deref() == Some(req.track_id.as_str());
                    if dj_proc.is_none()
                        && active_neural.is_none()
                        && !already_ready
                        && !already_inflight
                    {
                        // Drop any stale preloaded track or neural transition targeting a different track
                        preloaded = None;
                        if pending_neural
                            .as_ref()
                            .is_some_and(|p| p.to_track_id != req.track_id)
                        {
                            pending_neural = None;
                        }
                        preload_gen = preload_gen.wrapping_add(1);
                        let my_gen = preload_gen;
                        preload_inflight_id = Some(req.track_id.clone());
                        let tx = preload_tx.clone();
                        // Open stream + Symphonia probe off the decoder thread so playback NEVER stutters!
                        let _ = std::thread::Builder::new()
                            .name("ym-preload".into())
                            .spawn(move || match ActiveDecoder::open(req) {
                                Ok(dec) => {
                                    let _ = tx.send((my_gen, dec));
                                }
                                Err(e) => tracing::warn!("Gapless preload skipped: {e:#}"),
                            });
                    }
                }
                Ok(AudioCommand::UpdateTrackDjAnalysis { track_id, analysis }) => {
                    let bpm_opt = (analysis.bpm > 0.0).then_some(analysis.bpm);
                    let cam_opt = (!analysis.camelot.is_empty()).then(|| analysis.camelot.clone());
                    if let Some(ref mut dec) = active {
                        if dec.req.track_id == track_id {
                            dec.req.dj_analysis = Some(analysis.clone());
                            let mut t = telemetry.lock();
                            t.current_bpm = bpm_opt;
                            t.current_camelot = cam_opt.clone();
                        }
                    }
                    if let Some(ref mut pdec) = preloaded {
                        if pdec.req.track_id == track_id {
                            pdec.req.dj_analysis = Some(analysis);
                            let mut t = telemetry.lock();
                            t.next_bpm = bpm_opt;
                            t.next_camelot = cam_opt;
                        }
                    }
                }
                Ok(AudioCommand::SetPreRenderedTransition(tr)) => {
                    if active_neural.is_none() && dj_proc.is_none() {
                        tracing::info!(
                            "Engine armed neural stem transition: {} -> {} @ {:.2}s ({:.1}s PCM, resume B @ {:.2}s) [{}]",
                            tr.from_track_id,
                            tr.to_track_id,
                            tr.trigger_at_secs,
                            tr.pcm_48k.len() as f64 / (OUTPUT_SAMPLE_RATE as f64 * 2.0),
                            tr.resume_b_at_secs,
                            tr.fx_label
                        );
                        pending_neural = Some(tr);
                    }
                }
                Ok(AudioCommand::SetDjConfig(cfg)) => {
                    dj_cfg = cfg;
                    if !dj_cfg.enabled && (dj_proc.is_some() || active_neural.is_some()) {
                        dj_proc = None;
                        active_neural = None;
                        pending_neural = None;
                        manual_mix_now = false;
                        let mut t = telemetry.lock();
                        t.dj_mixing = false;
                        t.dj_mix_progress = 0.0;
                        t.dj_active_fx.clear();
                    }
                }
                Ok(AudioCommand::TriggerDjMixNow) => {
                    if active.is_some()
                        && preloaded.is_some()
                        && dj_proc.is_none()
                        && active_neural.is_none()
                    {
                        manual_mix_now = true;
                    }
                }
                Ok(AudioCommand::SeekSecs(secs)) => {
                    dj_proc = None;
                    active_neural = None;
                    if let Some(ref mut dec) = active {
                        match dec.seek(secs) {
                            Ok(frame_pos) => {
                                shared.flush_requested.store(true, Ordering::Release);
                                base_pos_frames.store(frame_pos, Ordering::Relaxed);
                                shared.played_frames.store(0, Ordering::Relaxed);
                                flush_ring = true;
                                let mut t = telemetry.lock();
                                t.dj_mixing = false;
                                t.dj_mix_progress = 0.0;
                                t.dj_active_fx.clear();
                            }
                            Err(e) => tracing::warn!("Seek failed: {e:#}"),
                        }
                    }
                }
                Ok(AudioCommand::Stop) => {
                    shared.playing.store(false, Ordering::Release);
                    shared.flush_requested.store(true, Ordering::Release);
                    preload_gen = preload_gen.wrapping_add(1);
                    preload_inflight_id = None;
                    dj_proc = None;
                    active_neural = None;
                    pending_neural = None;
                    active = None;
                    preloaded = None;
                    base_pos_frames.store(0, Ordering::Relaxed);
                    shared.played_frames.store(0, Ordering::Relaxed);
                    let mut t = telemetry.lock();
                    t.is_playing = false;
                    t.is_buffering = false;
                    t.dj_mixing = false;
                    t.dj_mix_progress = 0.0;
                    t.dj_active_fx.clear();
                }
                Ok(AudioCommand::SetNormalization(en)) => {
                    norm_enabled = en;
                }
                Ok(AudioCommand::SetCrossfadeSecs(s)) => {
                    crossfade_secs = s.clamp(0.0, 14.0);
                }
                Ok(AudioCommand::SetPlaying(_))
                | Ok(AudioCommand::SetVolume(_))
                | Ok(AudioCommand::SetMuted(_))
                | Ok(AudioCommand::SetEq(_)) => {}
                Err(TryRecvError::Empty) => break,
            }
        }

        if flush_ring {
            // Wait up to ~25ms for the real-time audio sink to consume the flush flag so we never
            // push fresh samples of a new/seeked track before the old ringbuf tail is discarded.
            for _ in 0..12 {
                if !shared.flush_requested.load(Ordering::Acquire) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            flush_ring = false;
        }

        let Some(dec) = active.as_mut() else {
            continue;
        };

        // 1. Check if a Pre-Rendered Neural 4-Stem AI DJ Transition is armed & ready to fire!
        if active_neural.is_none() && dj_proc.is_none() && (dj_cfg.enabled || manual_mix_now) {
            let neural_ready = pending_neural.as_ref().zip(preloaded.as_ref()).is_some_and(
                |(tr, next_dec)| {
                    tr.from_track_id == dec.req.track_id
                        && tr.to_track_id == next_dec.req.track_id
                        && !tr.pcm_48k.is_empty()
                        && (dec.decoded_secs() >= tr.trigger_at_secs
                            || (manual_mix_now && (dec.decoded_secs() - tr.trigger_at_secs).abs() <= 3.0))
                },
            );
            if neural_ready {
                let mut tr = pending_neural.take().unwrap();
                manual_mix_now = false;
                // Grab a 60ms probe from Deck A (normalized) and correlate against the first 220ms
                // of `tr.pcm_48k` (which starts with 100% raw Track A!) for 0.00ms entry lock!
                let probe_frames = ((OUTPUT_SAMPLE_RATE as usize) * 60) / 1000; // 2880 frames
                let probe_samples = probe_frames * 2;
                let gain_a = track_norm_gain(&dec.req, norm_enabled);
                let mut entry_blend = Vec::with_capacity(probe_samples);
                while entry_blend.len() < probe_samples && !dec.eof {
                    if dec.pending_offset < dec.pending_out.len() {
                        let avail = dec.pending_out.len() - dec.pending_offset;
                        let take = avail.min(probe_samples - entry_blend.len());
                        for &s in &dec.pending_out[dec.pending_offset..dec.pending_offset + take] {
                            entry_blend.push(s * gain_a);
                        }
                        dec.pending_offset += take;
                    } else if dec.decode_next_packet().unwrap_or(false) {
                        continue;
                    } else {
                        break;
                    }
                }

                let search_head_samples = (((OUTPUT_SAMPLE_RATE as usize) * 240) / 1000 * 2)
                    .min(tr.pcm_48k.len());
                let entry_start_frame = if entry_blend.len() >= probe_samples
                    && search_head_samples > probe_samples + 64
                {
                    if let Some((lag, corr)) =
                        find_sample_accurate_splice_lag(&entry_blend, &tr.pcm_48k[..search_head_samples])
                    {
                        tracing::info!(
                            "Neural DJ entry sample-locked @ +{:.1}ms (corr={:.3})",
                            lag as f64 / OUTPUT_SAMPLE_RATE as f64 * 1000.0,
                            corr
                        );
                        lag
                    } else {
                        0
                    }
                } else {
                    0
                };

                // Apply silky 25ms raised-cosine splice right at `entry_start_frame`
                let splice_frames = (((OUTPUT_SAMPLE_RATE as usize) * 25) / 1000)
                    .min(entry_blend.len() / 2);
                let entry_offset_samples = entry_start_frame * 2;
                let avail_pcm_frames = (tr.pcm_48k.len().saturating_sub(entry_offset_samples)) / 2;
                let n_blend_frames = splice_frames.min(avail_pcm_frames);
                if n_blend_frames > 0 {
                    for f in 0..n_blend_frames {
                        let t = f as f32 / n_blend_frames as f32;
                        let w_new = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
                        let w_old = 1.0 - w_new;
                        let idx_e = f * 2;
                        let idx_p = entry_offset_samples + f * 2;
                        tr.pcm_48k[idx_p] = entry_blend[idx_e] * w_old + tr.pcm_48k[idx_p] * w_new;
                        tr.pcm_48k[idx_p + 1] =
                            entry_blend[idx_e + 1] * w_old + tr.pcm_48k[idx_p + 1] * w_new;
                    }
                }

                // Pre-seek Deck B 180ms BEFORE `resume_b_at_secs` so exit cross-correlation
                // can lock onto the EXACT single sample of Deck B (0.00ms rhythm jump!).
                if let Some(ref mut next_dec) = preloaded {
                    let seek_early = (tr.resume_b_at_secs - 0.18).max(0.0);
                    if seek_early > 0.05 {
                        let _ = next_dec.seek(seek_early);
                    }
                }

                let fx_name = tr.fx_label.clone();
                let next_tid = tr.to_track_id.clone();
                active_neural = Some(ActiveNeuralPlayback {
                    transition: tr,
                    offset: entry_offset_samples,
                    entry_blend,
                    exit_blend_frames: (OUTPUT_SAMPLE_RATE as usize) * 60 / 1000, // 60ms needle for exact exit lock!
                });
                let mut t = telemetry.lock();
                t.dj_mixing = true;
                t.dj_mix_progress = 0.0;
                t.dj_active_fx = fx_name;
                t.dj_next_track_id = Some(next_tid);
            }
        }

        // 2. Fallback: engage Dual-Deck DSP Club AI DJ / Crossfade transition if neural isn't armed
        if active_neural.is_none()
            && dj_proc.is_none()
            && (dj_cfg.enabled || crossfade_secs > 0.5 || manual_mix_now)
        {
            if let Some(ref mut next_dec) = preloaded {
                let dur_a = dec.req.duration_ms as f64 / 1000.0;
                let use_dj = dj_cfg.enabled || manual_mix_now;
                let t_secs = if use_dj {
                    dj_cfg.transition_secs.clamp(4.0, 16.0)
                } else {
                    crossfade_secs
                };

                // If a neural transition IS armed for a future timestamp, do NOT prematurely fire fallback DSP!
                let waiting_for_armed_neural = pending_neural.as_ref().is_some_and(|tr| {
                    tr.from_track_id == dec.req.track_id
                        && tr.to_track_id == next_dec.req.track_id
                        && !tr.pcm_48k.is_empty()
                });

                let should_trigger = if waiting_for_armed_neural && !manual_mix_now {
                    false
                } else if manual_mix_now {
                    true
                } else if dur_a > (t_secs as f64 + 6.0) {
                    let trigger_secs = if dj_cfg.enabled {
                        match dj_cfg.set_mode {
                            DjSetMode::Party => {
                                if let Some(ref a) = dec.req.dj_analysis {
                                    a.mid_exit_secs.clamp(28.0, (dur_a - 8.0).max(28.0))
                                } else {
                                    (dur_a * 0.45).clamp(36.0, 62.0).min((dur_a - 8.0).max(20.0))
                                }
                            }
                            DjSetMode::FullTrack => {
                                if let Some(ref a) = dec.req.dj_analysis {
                                    a.outro_cue_secs
                                        .clamp((dur_a - t_secs as f64 - 6.0).max(8.0), dur_a - 3.5)
                                } else {
                                    (dur_a - t_secs as f64).max(dur_a * 0.5)
                                }
                            }
                        }
                    } else {
                        (dur_a - t_secs as f64).max(dur_a * 0.5)
                    };
                    dec.decoded_secs() >= trigger_secs
                } else {
                    false
                };

                if should_trigger {
                    manual_mix_now = false;
                    let eff_style = if !use_dj {
                        DjTransitionStyle::FilterSweep
                    } else if dj_cfg.style == DjTransitionStyle::Auto {
                        pick_auto_club_style(
                            dec.req.dj_analysis.as_ref(),
                            next_dec.req.dj_analysis.as_ref(),
                            mix_counter,
                        )
                    } else {
                        dj_cfg.style
                    };
                    mix_counter = mix_counter.wrapping_add(1);

                    let bpm_a = dec.req.dj_analysis.as_ref().map(|a| a.bpm).unwrap_or(126.0);
                    let bpm_b = next_dec.req.dj_analysis.as_ref().map(|a| a.bpm).unwrap_or(126.0);
                    let ratio = if use_dj && dj_cfg.beatmatch {
                        compute_beatmatch_ratio(bpm_a, bpm_b)
                    } else {
                        1.0
                    };

                    let gain_a = track_norm_gain(&dec.req, norm_enabled);
                    let gain_b = track_norm_gain(&next_dec.req, norm_enabled);

                    let proc = DjTransitionProcessor::new(
                        eff_style, t_secs, bpm_a, ratio, gain_a, gain_b,
                    );

                    // Always cue Deck B cleanly to its intro_cue_secs (leading silence skip only, never mid-lyric!)
                    if use_dj {
                        if let Some(ref b) = next_dec.req.dj_analysis {
                            if b.intro_cue_secs > 0.15 && b.intro_cue_secs < 6.0 {
                                let _ = next_dec.seek(b.intro_cue_secs);
                            }
                        }
                    }

                    let fx_name = proc.fx_label.to_string();
                    let next_tid = next_dec.req.track_id.clone();
                    dj_proc = Some(proc);
                    let mut t = telemetry.lock();
                    t.dj_mixing = true;
                    t.dj_mix_progress = 0.0;
                    t.dj_active_fx = fx_name;
                    t.dj_next_track_id = Some(next_tid);
                }
            }
        }

        // Wait briefly if ringbuf has plenty of samples already
        if prod.vacant_len() < 2048 {
            std::thread::sleep(Duration::from_millis(4));
            continue;
        }

        // ── Active Pre-Rendered Neural 4-Stem DJ Playback Path ──
        if let Some(ref mut np) = active_neural {
            let total = np.transition.pcm_48k.len();
            let exit_blend_samples = (np.exit_blend_frames * 2).min(total);
            let main_end = total.saturating_sub(exit_blend_samples);

            if np.offset < main_end {
                let chunk_end = (np.offset + 2048).min(main_end);
                let pushed = prod.push_slice(&np.transition.pcm_48k[np.offset..chunk_end]);
                np.offset += pushed;
                telemetry.lock().dj_mix_progress =
                    (np.offset as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                continue;
            }

            // Reached the final 60ms exit needle — run sample-accurate cross-correlation against
            // Deck B (~420ms window around `resume_b_at_secs`) so exit has 0.00ms beat jump & 0.00 dB jump!
            let finished_np = active_neural.take().unwrap();
            let tail_slice = &finished_np.transition.pcm_48k[finished_np.offset..];
            let _ = &finished_np.entry_blend;

            if let Some(mut next_dec) = preloaded.take() {
                let gain_b = track_norm_gain(&next_dec.req, norm_enabled);
                let tail_frames = tail_slice.len() / 2;
                let search_frames = (((OUTPUT_SAMPLE_RATE as usize) * 440) / 1000).max(tail_frames + 1024);
                let search_samples = search_frames * 2;

                let mut raw_b_window = Vec::with_capacity(search_samples);
                while raw_b_window.len() < search_samples && !next_dec.eof {
                    if next_dec.pending_offset < next_dec.pending_out.len() {
                        let avail = next_dec.pending_out.len() - next_dec.pending_offset;
                        let take = avail.min(search_samples - raw_b_window.len());
                        raw_b_window.extend_from_slice(
                            &next_dec.pending_out
                                [next_dec.pending_offset..next_dec.pending_offset + take],
                        );
                        next_dec.pending_offset += take;
                    } else if next_dec.decode_next_packet().unwrap_or(false) {
                        continue;
                    } else {
                        break;
                    }
                }

                let mut scaled_b_window = Vec::with_capacity(raw_b_window.len());
                for &s in &raw_b_window {
                    scaled_b_window.push(s * gain_b);
                }

                let b_avail_frames = scaled_b_window.len() / 2;
                let fallback_lag = (((OUTPUT_SAMPLE_RATE as usize) * 180) / 1000)
                    .min(b_avail_frames.saturating_sub(tail_frames));
                let matched_lag = if let Some((lag, corr)) =
                    find_sample_accurate_splice_lag(tail_slice, &scaled_b_window)
                {
                    tracing::info!(
                        "Neural DJ exit sample-locked @ lag={} frames ({:.1}ms, corr={:.3})",
                        lag,
                        (lag as f64 - fallback_lag as f64) / OUTPUT_SAMPLE_RATE as f64 * 1000.0,
                        corr
                    );
                    lag
                } else {
                    tracing::info!("Neural DJ exit fallback lag={} frames", fallback_lag);
                    fallback_lag
                };

                // Blend the final 60ms smoothly from `tail_slice` into `scaled_b_window[matched_lag..]`
                mix_out_buf.clear();
                for f in 0..tail_frames {
                    let t = f as f32 / tail_frames.max(1) as f32;
                    let w_b = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
                    let w_a = 1.0 - w_b;
                    let idx_t = f * 2;
                    let b_frame = matched_lag + f;
                    let (bl, br) = if b_frame < b_avail_frames {
                        (scaled_b_window[b_frame * 2], scaled_b_window[b_frame * 2 + 1])
                    } else {
                        (0.0, 0.0)
                    };
                    mix_out_buf.push(tail_slice[idx_t] * w_a + bl * w_b);
                    mix_out_buf.push(tail_slice[idx_t + 1] * w_a + br * w_b);
                }
                let mut off = 0;
                while off < mix_out_buf.len() {
                    let pushed = prod.push_slice(&mix_out_buf[off..]);
                    off += pushed;
                    if off < mix_out_buf.len() {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }

                // Put the EXACT unscaled remaining frames of `raw_b_window` right after `matched_lag + tail_frames`
                // back at the front of `next_dec.pending_out` so Deck B continues without missing ONE sample!
                let resume_sample_in_win = ((matched_lag + tail_frames) * 2).min(raw_b_window.len());
                if resume_sample_in_win < raw_b_window.len() {
                    let mut combined = raw_b_window[resume_sample_in_win..].to_vec();
                    if next_dec.pending_offset < next_dec.pending_out.len() {
                        combined.extend_from_slice(&next_dec.pending_out[next_dec.pending_offset..]);
                    }
                    next_dec.pending_out = combined;
                    next_dec.pending_offset = 0;
                }

                let next_id = next_dec.req.track_id.clone();
                let next_dur = next_dec.req.duration_ms as f64 / 1000.0;
                let buffered_frames = (prod.occupied_len() / 2) as u64;
                let cur_deck_b_pos = next_dec
                    .decoded_frames
                    .saturating_sub(((next_dec.pending_out.len() - next_dec.pending_offset) / 2) as u64)
                    .saturating_sub(buffered_frames);
                let cur_bpm = next_dec
                    .req
                    .dj_analysis
                    .as_ref()
                    .map(|a| a.bpm)
                    .filter(|&b| b > 0.0);
                let cur_cam = next_dec
                    .req
                    .dj_analysis
                    .as_ref()
                    .map(|a| a.camelot.clone())
                    .filter(|s| !s.is_empty());

                base_pos_frames.store(cur_deck_b_pos, Ordering::Relaxed);
                shared.played_frames.store(0, Ordering::Relaxed);
                active = Some(next_dec);

                let mut t = telemetry.lock();
                t.track_id = Some(next_id.clone());
                t.duration_secs = next_dur;
                t.gapless_switched_track_id = Some(next_id);
                t.finished_counter = t.finished_counter.wrapping_add(1);
                t.dj_mixing = false;
                t.dj_mix_progress = 0.0;
                t.dj_active_fx.clear();
                t.dj_next_track_id = None;
                t.current_bpm = cur_bpm;
                t.current_camelot = cur_cam;
                t.next_bpm = None;
                t.next_camelot = None;
            } else {
                let mut t = telemetry.lock();
                t.dj_mixing = false;
                t.dj_mix_progress = 0.0;
                t.dj_active_fx.clear();
            }
            continue;
        }

        // ── Dual-Deck Active DSP Fallback Transition Mixing Path ──
        if let Some(ref mut proc) = dj_proc {
            let mut promote_next = false;

            if let Some(ref mut next_dec) = preloaded {
                // Keep Deck B fed ahead of Deck A
                while proc.deck_b_available_frames() < 1536 && !next_dec.eof {
                    if next_dec.pending_offset < next_dec.pending_out.len() {
                        proc.push_deck_b(&next_dec.pending_out[next_dec.pending_offset..]);
                        next_dec.pending_offset = next_dec.pending_out.len();
                    } else {
                        match next_dec.decode_next_packet() {
                            Ok(true) => {
                                proc.push_deck_b(&next_dec.pending_out[next_dec.pending_offset..]);
                                next_dec.pending_offset = next_dec.pending_out.len();
                            }
                            Ok(false) | Err(_) => break,
                        }
                    }
                }

                // Ensure Deck A has samples to mix
                if dec.pending_offset >= dec.pending_out.len() && !dec.eof {
                    let _ = dec.decode_next_packet();
                }

                if dec.pending_offset < dec.pending_out.len() && proc.deck_b_available_frames() > 0 {
                    mix_out_buf.clear();
                    let consumed_frames =
                        proc.mix_frames(&dec.pending_out[dec.pending_offset..], &mut mix_out_buf);
                    dec.pending_offset += consumed_frames * 2;
                    let mut off = 0;
                    while off < mix_out_buf.len() {
                        let pushed = prod.push_slice(&mix_out_buf[off..]);
                        off += pushed;
                        if off < mix_out_buf.len() {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                    }
                    telemetry.lock().dj_mix_progress = proc.progress();
                } else {
                    promote_next = true;
                }

                if proc.is_done() || dec.eof {
                    promote_next = true;
                }
            } else {
                // Preloaded disappeared unexpectedly
                dj_proc = None;
                let mut t = telemetry.lock();
                t.dj_mixing = false;
                t.dj_mix_progress = 0.0;
            }

            if promote_next {
                let leftover_b = dj_proc
                    .take()
                    .map(|mut p| p.drain_remaining_deck_b())
                    .unwrap_or_default();
                if let Some(mut next_dec) = preloaded.take() {
                    if !leftover_b.is_empty() {
                        let mut combined = leftover_b;
                        if next_dec.pending_offset < next_dec.pending_out.len() {
                            combined.extend_from_slice(&next_dec.pending_out[next_dec.pending_offset..]);
                        }
                        next_dec.pending_out = combined;
                        next_dec.pending_offset = 0;
                    }
                    let next_id = next_dec.req.track_id.clone();
                    let next_dur = next_dec.req.duration_ms as f64 / 1000.0;
                    let buffered_frames = (prod.occupied_len() / 2) as u64;
                    let cur_deck_b_pos = next_dec
                        .decoded_frames
                        .saturating_sub((next_dec.pending_out.len() / 2) as u64)
                        .saturating_sub(buffered_frames);
                    let cur_bpm = next_dec
                        .req
                        .dj_analysis
                        .as_ref()
                        .map(|a| a.bpm)
                        .filter(|&b| b > 0.0);
                    let cur_cam = next_dec
                        .req
                        .dj_analysis
                        .as_ref()
                        .map(|a| a.camelot.clone())
                        .filter(|s| !s.is_empty());

                    base_pos_frames.store(cur_deck_b_pos, Ordering::Relaxed);
                    shared.played_frames.store(0, Ordering::Relaxed);
                    active = Some(next_dec);

                    let mut t = telemetry.lock();
                    t.track_id = Some(next_id.clone());
                    t.duration_secs = next_dur;
                    t.gapless_switched_track_id = Some(next_id);
                    t.finished_counter = t.finished_counter.wrapping_add(1);
                    t.dj_mixing = false;
                    t.dj_mix_progress = 0.0;
                    t.dj_active_fx.clear();
                    t.dj_next_track_id = None;
                    t.current_bpm = cur_bpm;
                    t.current_camelot = cur_cam;
                    t.next_bpm = None;
                    t.next_camelot = None;
                }
            }
            continue;
        }

        // Push pending samples first (single-deck normal path — per-sample R128 loudness applied!)
        let gain_a = track_norm_gain(&dec.req, norm_enabled);
        if dec.pending_offset < dec.pending_out.len() {
            let slice = &dec.pending_out[dec.pending_offset..];
            let pushed = push_scaled(&mut prod, slice, gain_a, &mut scaled_buf);
            dec.pending_offset += pushed;
            if dec.pending_offset < dec.pending_out.len() {
                std::thread::sleep(Duration::from_millis(3));
                continue;
            }
        }

        match dec.decode_next_packet() {
            Ok(true) => {
                let slice = &dec.pending_out[dec.pending_offset..];
                let pushed = push_scaled(&mut prod, slice, gain_a, &mut scaled_buf);
                dec.pending_offset += pushed;
            }
            Ok(false) => {
                // End of current track!
                // If gapless next track is preloaded, switch seamlessly with ZERO gap & ZERO volume jump!
                if let Some(next_dec) = preloaded.take() {
                    let next_id = next_dec.req.track_id.clone();
                    let next_dur = next_dec.req.duration_ms as f64 / 1000.0;
                    let cur_bpm = next_dec
                        .req
                        .dj_analysis
                        .as_ref()
                        .map(|a| a.bpm)
                        .filter(|&b| b > 0.0);
                    let cur_cam = next_dec
                        .req
                        .dj_analysis
                        .as_ref()
                        .map(|a| a.camelot.clone())
                        .filter(|s| !s.is_empty());
                    base_pos_frames.store(0, Ordering::Relaxed);
                    shared.played_frames.store(0, Ordering::Relaxed);
                    active = Some(next_dec);
                    let mut t = telemetry.lock();
                    t.track_id = Some(next_id.clone());
                    t.duration_secs = next_dur;
                    t.gapless_switched_track_id = Some(next_id);
                    t.finished_counter = t.finished_counter.wrapping_add(1);
                    t.current_bpm = cur_bpm;
                    t.current_camelot = cur_cam;
                    t.next_bpm = None;
                    t.next_camelot = None;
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

fn push_scaled(
    prod: &mut ringbuf::HeapProd<f32>,
    slice: &[f32],
    gain: f32,
    scratch: &mut Vec<f32>,
) -> usize {
    if (gain - 1.0).abs() < 1e-4 {
        return prod.push_slice(slice);
    }
    let cap = prod.vacant_len().min(slice.len());
    // Keep stereo frame alignment (even sample count)
    let n = cap & !1;
    if n == 0 {
        return 0;
    }
    scratch.clear();
    scratch.reserve(n);
    for &s in &slice[..n] {
        scratch.push(s * gain);
    }
    prod.push_slice(scratch)
}
