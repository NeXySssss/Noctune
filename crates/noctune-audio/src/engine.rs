use crate::dj::{
    compute_beatmatch_ratio, pick_auto_club_style, DjConfig, DjSetMode, DjTransitionProcessor,
    DjTransitionStyle, TrackDjAnalysis,
};
use crate::dsp::{r128_gain, EqSettings, OUTPUT_SAMPLE_RATE};
use crate::neural_dj::find_sample_accurate_splice_lag;
use crate::sink::{
    try_start_audio_sink_with_options, AudioSinkHandle, OutputShared,
};
use crate::source::{
    extract_http_fatal_status, open_media_source_with_cancel, OpenCancelToken, TrackMediaInput,
};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use ringbuf::traits::{Observer, Producer, Split};
use ringbuf::HeapRb;
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{Fft, FixedSync, Resampler};
use std::collections::VecDeque;
use std::sync::atomic::{fence, AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::Duration;
use symphonia::core::audio::{AudioSpec, Channels, GenericAudioBufferRef, Position};
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Duration as SymphoniaDuration, Time, TimeBase, Timestamp};

/// Ring buffer holds 1.0s on `lite` (384 KiB) or 2.0s on full/mobile (768 KiB) of 48 kHz stereo f32.
const RINGBUF_SAMPLES: usize = if cfg!(feature = "lite") {
    48_000 * 2
} else {
    48_000 * 2 * 2
};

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
    SetSpeedPitch {
        speed: f32,
        pitch_semitones: f32,
    },
    Shutdown,
}

#[derive(Debug, Clone)]
pub struct AudioTelemetry {
    pub track_id: Option<String>,
    pub stream_quality: Option<String>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub finished_counter: u64,
    pub last_finished_was_error: bool,
    pub gapless_switched_track_id: Option<String>,
    pub last_error: Option<String>,
    pub last_error_http_status: Option<u16>,
    pub expired_yt_open: Option<String>,
    pub dj_mixing: bool,
    pub dj_mix_progress: f32,
    pub dj_active_fx: String,
    pub dj_next_track_id: Option<String>,
    pub current_bpm: Option<f32>,
    pub current_camelot: Option<String>,
    pub next_bpm: Option<f32>,
    pub next_camelot: Option<String>,
    pub speed: f32,
    pub pitch_semitones: f32,
}

impl Default for AudioTelemetry {
    fn default() -> Self {
        Self {
            track_id: None,
            stream_quality: None,
            position_secs: 0.0,
            duration_secs: 0.0,
            is_playing: false,
            is_buffering: false,
            finished_counter: 0,
            last_finished_was_error: false,
            gapless_switched_track_id: None,
            last_error: None,
            last_error_http_status: None,
            expired_yt_open: None,
            dj_mixing: false,
            dj_mix_progress: 0.0,
            dj_active_fx: String::new(),
            dj_next_track_id: None,
            current_bpm: None,
            current_camelot: None,
            next_bpm: None,
            next_camelot: None,
            speed: 1.0,
            pitch_semitones: 0.0,
        }
    }
}

pub const MIN_PLAYBACK_SPEED: f32 = 0.5;
pub const MAX_PLAYBACK_SPEED: f32 = 2.0;
pub const MIN_PITCH_SEMITONES: f32 = -6.0;
pub const MAX_PITCH_SEMITONES: f32 = 6.0;

#[inline]
fn clamp_speed(speed: f32) -> f32 {
    if speed.is_finite() {
        speed.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
    } else {
        1.0
    }
}

#[inline]
fn clamp_pitch(pitch_semitones: f32) -> f32 {
    if pitch_semitones.is_finite() {
        pitch_semitones.clamp(MIN_PITCH_SEMITONES, MAX_PITCH_SEMITONES)
    } else {
        0.0
    }
}

/// Real-time stereo 48 kHz speed & pitch processor backed by lazily-initialized
/// `signalsmith_stretch::Stretch`, with 100% zero-overhead bypass at normal speed/pitch.
/// When compiled without the `stretch` feature (e.g. `noctune-speaker --features lite`),
/// operates as a pure-Rust zero-overhead passthrough without linking C++ (`libstdc++`).
pub struct SpeedPitchProcessor {
    speed: f32,
    pitch_semitones: f32,
    #[cfg(feature = "stretch")]
    applied_pitch: Option<f32>,
    #[cfg(feature = "stretch")]
    stretch: Option<signalsmith_stretch::Stretch>,
    out_buf: Vec<f32>,
    out_offset: usize,
}

impl Default for SpeedPitchProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeedPitchProcessor {
    pub fn new() -> Self {
        Self {
            speed: 1.0,
            pitch_semitones: 0.0,
            #[cfg(feature = "stretch")]
            applied_pitch: None,
            #[cfg(feature = "stretch")]
            stretch: None,
            out_buf: Vec::new(),
            out_offset: 0,
        }
    }

    pub fn set_params(&mut self, speed: f32, pitch_semitones: f32) {
        let was_active = !self.is_bypass();
        self.speed = clamp_speed(speed);
        self.pitch_semitones = clamp_pitch(pitch_semitones);
        if was_active && self.is_bypass() {
            #[cfg(feature = "stretch")]
            {
                self.stretch = None;
                self.applied_pitch = None;
            }
            self.out_buf = Vec::new();
            self.out_offset = 0;
        }
    }

    #[inline]
    pub fn speed(&self) -> f32 {
        self.speed
    }

    #[inline]
    pub fn pitch_semitones(&self) -> f32 {
        self.pitch_semitones
    }

    #[inline]
    pub fn is_bypass(&self) -> bool {
        #[cfg(not(feature = "stretch"))]
        {
            true
        }
        #[cfg(feature = "stretch")]
        {
            (self.speed - 1.0).abs() < 0.005 && self.pitch_semitones.abs() < 0.02
        }
    }

    pub fn reset(&mut self) {
        #[cfg(feature = "stretch")]
        {
            if let Some(ref mut s) = self.stretch {
                s.reset();
            }
            self.applied_pitch = None;
        }
        self.out_buf.clear();
        self.out_offset = 0;
    }

    #[inline]
    pub fn has_pending(&self) -> bool {
        self.out_offset < self.out_buf.len()
    }

    pub fn drain_to_ringbuf(&mut self, prod: &mut ringbuf::HeapProd<f32>) -> usize {
        if self.out_offset >= self.out_buf.len() {
            return 0;
        }
        let pushed = prod.push_slice(&self.out_buf[self.out_offset..]);
        self.out_offset += pushed;
        if self.out_offset >= self.out_buf.len() {
            self.out_buf.clear();
            self.out_offset = 0;
        }
        pushed
    }

    /// Process an interleaved stereo 48 kHz f32 block.
    /// Returns a slice of interleaved stereo output samples.
    /// When bypassed, returns the input slice directly without touching or allocating `Stretch`.
    pub fn process_interleaved<'a>(&'a mut self, input_interleaved: &'a [f32]) -> &'a [f32] {
        let in_frames = input_interleaved.len() / 2;
        if in_frames == 0 {
            self.out_buf.clear();
            self.out_offset = 0;
            return &[];
        }
        let aligned_in = &input_interleaved[..in_frames * 2];
        if self.is_bypass() {
            return aligned_in;
        }

        #[cfg(feature = "stretch")]
        {
            let stretch = self.stretch.get_or_insert_with(|| {
                signalsmith_stretch::Stretch::preset_default(2, OUTPUT_SAMPLE_RATE)
            });
            if self.applied_pitch != Some(self.pitch_semitones) {
                stretch.set_transpose_factor_semitones(self.pitch_semitones, None);
                self.applied_pitch = Some(self.pitch_semitones);
            }

            let out_frames = ((in_frames as f32) / self.speed).round().max(1.0) as usize;
            self.out_buf.resize(out_frames * 2, 0.0);
            stretch.process(aligned_in, &mut self.out_buf);
            self.out_offset = 0;
            &self.out_buf
        }
        #[cfg(not(feature = "stretch"))]
        {
            aligned_in
        }
    }
}

struct DecoderCommand {
    cmd: AudioCommand,
    load_gen: u64,
}

#[derive(Debug, Clone, Default)]
pub struct AudioEngineOptions {
    pub initial_volume: f32,
    pub output_device: Option<String>,
    pub headless: bool,
}

enum SinkState {
    Open(AudioSinkHandle),
    Released(ringbuf::HeapCons<f32>),
    Unavailable,
}

// CPAL 0.18 reports a busy endpoint as ErrorKind::DeviceBusy, and some WASAPI paths
// still surface HRESULT 0x8889000A as BackendError message text.
// A busy default endpoint is retryable; other startup errors are not hidden.
#[cfg(any(target_os = "windows", all(test, not(target_os = "android"))))]
fn defer_busy_windows_default_output(
    err: anyhow::Error,
    cons: ringbuf::HeapCons<f32>,
    opts: &AudioEngineOptions,
) -> Result<(SinkState, Option<String>)> {
    let device_in_use = err.downcast_ref::<cpal::Error>().is_some_and(|cpal_err| {
        cpal_err.kind() == cpal::ErrorKind::DeviceBusy
            || (cpal_err.kind() == cpal::ErrorKind::BackendError
                && cpal_err.message().is_some_and(|msg| {
                    msg.split(|c: char| !c.is_ascii_alphanumeric())
                        .any(|token| token.eq_ignore_ascii_case("0x8889000A"))
                }))
    });
    if opts.headless
        || !crate::sink::is_default_device_selector(opts.output_device.as_deref())
        || !device_in_use
    {
        return Err(err);
    }

    let message = format!("Windows default audio output is in use; playback will retry: {err}");
    tracing::warn!("{message}");
    // Retain the real consumer and retry the default output on playback rather
    // than starting a null sink or selecting an unexpected audio device.
    Ok((SinkState::Released(cons), Some(message)))
}

pub struct AudioEngine {
    cmd_tx: Sender<DecoderCommand>,
    shared: Arc<OutputShared>,
    telemetry: Arc<Mutex<AudioTelemetry>>,
    base_pos_frames: Arc<AtomicU64>,
    pos_seq: Arc<AtomicU64>,
    pending_seek_frames: Arc<AtomicU64>,
    pending_seek_seq: Arc<AtomicU64>,
    has_active_track: Arc<AtomicBool>,
    latest_load_gen: Arc<AtomicU64>,
    active_stream_stalled: Arc<AtomicBool>,
    pending_play_intent: Arc<AtomicU8>,
    replacement_prod: Arc<Mutex<Option<ringbuf::HeapProd<f32>>>>,
    sink_state: Mutex<SinkState>,
    output_device: Option<String>,
    headless: bool,
    #[cfg(test)]
    test_sink_override: Mutex<Option<(Option<String>, bool)>>,
}

struct DecoderClock {
    base_pos_frames: Arc<AtomicU64>,
    pos_seq: Arc<AtomicU64>,
    pending_seek_frames: Arc<AtomicU64>,
    pending_seek_seq: Arc<AtomicU64>,
    has_active_track: Arc<AtomicBool>,
    latest_load_gen: Arc<AtomicU64>,
    active_stream_stalled: Arc<AtomicBool>,
}

fn clear_track_switch_state(
    latest_load_gen: &AtomicU64,
    has_active_track: &AtomicBool,
    pending_seek_frames: &AtomicU64,
    telemetry: &Mutex<AudioTelemetry>,
) -> u64 {
    let mut tel = telemetry.lock();
    let next_gen = latest_load_gen.fetch_add(1, Ordering::AcqRel) + 1;
    has_active_track.store(false, Ordering::Release);
    pending_seek_frames.store(NO_PENDING_SEEK, Ordering::Release);
    tel.track_id = None;
    tel.position_secs = 0.0;
    tel.duration_secs = 0.0;
    tel.is_buffering = false;
    next_gen
}

fn read_live_position_secs(
    has_active_track: &AtomicBool,
    pending_seek_frames: &AtomicU64,
    pos_seq: &AtomicU64,
    base_pos_frames: &AtomicU64,
    played_frames: &AtomicU64,
) -> Option<f64> {
    if !has_active_track.load(Ordering::Acquire) {
        return None;
    }
    let pending = pending_seek_frames.load(Ordering::Acquire);
    if pending != NO_PENDING_SEEK {
        return Some(pending as f64 / OUTPUT_SAMPLE_RATE as f64);
    }
    let total_frames = read_consistent_frames(pos_seq, base_pos_frames, played_frames);
    Some(total_frames as f64 / OUTPUT_SAMPLE_RATE as f64)
}

fn build_telemetry_snapshot(
    telemetry: &Mutex<AudioTelemetry>,
    has_active_track: &AtomicBool,
    pending_seek_frames: &AtomicU64,
    pos_seq: &AtomicU64,
    base_pos_frames: &AtomicU64,
    shared: &OutputShared,
    active_stream_stalled: &AtomicBool,
) -> AudioTelemetry {
    let (mut snap, has_active) = {
        let tel = telemetry.lock();
        let mut s = tel.clone();
        let active = has_active_track.load(Ordering::Acquire);
        if !active {
            s.track_id = None;
            s.position_secs = 0.0;
        } else {
            let pending = pending_seek_frames.load(Ordering::Acquire);
            if pending != NO_PENDING_SEEK {
                s.position_secs = pending as f64 / OUTPUT_SAMPLE_RATE as f64;
            } else {
                let total_frames =
                    read_consistent_frames(pos_seq, base_pos_frames, &shared.played_frames);
                s.position_secs = total_frames as f64 / OUTPUT_SAMPLE_RATE as f64;
            }
        }
        s.is_playing = shared.playing.load(Ordering::Acquire);
        (s, active)
    };
    if snap.duration_secs > 0.0 && snap.position_secs > snap.duration_secs {
        snap.position_secs = snap.duration_secs;
    }
    if has_active && snap.is_playing && active_stream_stalled.load(Ordering::Acquire) {
        snap.is_buffering = true;
    }
    snap
}

const NO_PENDING_SEEK: u64 = u64::MAX;
const PLAY_INTENT_NONE: u8 = 0;
const PLAY_INTENT_PAUSE: u8 = 1;
const PLAY_INTENT_PLAY: u8 = 2;

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(DecoderCommand {
            cmd: AudioCommand::Shutdown,
            load_gen: 0,
        });
    }
}

impl AudioEngine {
    pub fn new(initial_volume: f32) -> Result<Self> {
        Self::new_with_options(AudioEngineOptions {
            initial_volume,
            output_device: None,
            headless: false,
        })
    }

    pub fn new_with_options(opts: AudioEngineOptions) -> Result<Self> {
        let rb = HeapRb::<f32>::new(RINGBUF_SAMPLES);
        let (prod, cons) = rb.split();

        let shared = Arc::new(OutputShared::new(opts.initial_volume));

        let (sink_state, initial_error) = match try_start_audio_sink_with_options(
            cons,
            shared.clone(),
            opts.output_device.as_deref(),
            opts.headless,
        ) {
            Ok(sink) => (SinkState::Open(sink), None),
            #[cfg(target_os = "windows")]
            Err((err, returned_cons)) => {
                defer_busy_windows_default_output(err, returned_cons, &opts)?
            }
            #[cfg(not(target_os = "windows"))]
            Err((err, _cons)) => return Err(err),
        };
        let (cmd_tx, cmd_rx) = mpsc::channel::<DecoderCommand>();
        let telemetry = Arc::new(Mutex::new(AudioTelemetry {
            last_error: initial_error,
            ..AudioTelemetry::default()
        }));
        let base_pos_frames = Arc::new(AtomicU64::new(0));
        let pos_seq = Arc::new(AtomicU64::new(0));
        let pending_seek_frames = Arc::new(AtomicU64::new(NO_PENDING_SEEK));
        let pending_seek_seq = Arc::new(AtomicU64::new(0));
        let has_active_track = Arc::new(AtomicBool::new(false));
        let latest_load_gen = Arc::new(AtomicU64::new(0));
        let active_stream_stalled = Arc::new(AtomicBool::new(false));
        let pending_play_intent = Arc::new(AtomicU8::new(PLAY_INTENT_NONE));
        let replacement_prod = Arc::new(Mutex::new(None));

        let dec_shared = shared.clone();
        let dec_telemetry = telemetry.clone();
        let dec_clock = DecoderClock {
            base_pos_frames: base_pos_frames.clone(),
            pos_seq: pos_seq.clone(),
            pending_seek_frames: pending_seek_frames.clone(),
            pending_seek_seq: pending_seek_seq.clone(),
            has_active_track: has_active_track.clone(),
            latest_load_gen: latest_load_gen.clone(),
            active_stream_stalled: active_stream_stalled.clone(),
        };
        let dec_play_intent = pending_play_intent.clone();
        let dec_replacement_prod = replacement_prod.clone();

        std::thread::Builder::new()
            .name("noctune-decoder".into())
            .spawn(move || {
                decoder_loop_with_recovery(
                    cmd_rx,
                    prod,
                    dec_shared,
                    dec_telemetry,
                    dec_clock,
                    Some(dec_play_intent),
                    Some(dec_replacement_prod),
                );
            })
            .context("Failed to spawn audio decoder thread")?;

        Ok(Self {
            cmd_tx,
            shared,
            telemetry,
            base_pos_frames,
            pos_seq,
            pending_seek_frames,
            pending_seek_seq,
            has_active_track,
            latest_load_gen,
            active_stream_stalled,
            pending_play_intent,
            replacement_prod,
            sink_state: Mutex::new(sink_state),
            output_device: opts.output_device,
            headless: opts.headless,
            #[cfg(test)]
            test_sink_override: Mutex::new(None),
        })
    }

    fn effective_sink_target(&self) -> (Option<String>, bool) {
        #[cfg(test)]
        if let Some((dev, headless)) = self.test_sink_override.lock().clone() {
            return (dev, headless);
        }
        (self.output_device.clone(), self.headless)
    }

    fn recreate_consumer_locked(&self, state: &mut SinkState) -> ringbuf::HeapCons<f32> {
        let (new_prod, new_cons) = HeapRb::<f32>::new(RINGBUF_SAMPLES).split();
        *self.replacement_prod.lock() = Some(new_prod);
        self.shared.flush_requested.store(false, Ordering::Release);
        self.shared.skip_stale_samples.store(0, Ordering::Release);
        *state = SinkState::Unavailable;
        new_cons
    }

    fn ensure_output_open_locked(&self, state: &mut SinkState) -> Result<()> {
        if matches!(state, SinkState::Open(_)) {
            return Ok(());
        }
        let prev = std::mem::replace(state, SinkState::Unavailable);
        let cons = match prev {
            SinkState::Open(handle) => {
                *state = SinkState::Open(handle);
                return Ok(());
            }
            SinkState::Released(cons) => cons,
            SinkState::Unavailable => {
                tracing::warn!("Audio output consumer unavailable; recreating ring buffer");
                self.recreate_consumer_locked(state)
            }
        };
        let (output_device, headless) = self.effective_sink_target();
        match try_start_audio_sink_with_options(
            cons,
            self.shared.clone(),
            output_device.as_deref(),
            headless,
        ) {
            Ok(handle) => {
                *state = SinkState::Open(handle);
                Ok(())
            }
            Err((err, returned_cons)) => {
                *state = SinkState::Released(returned_cons);
                Err(err)
            }
        }
    }

    pub fn is_output_open(&self) -> bool {
        matches!(*self.sink_state.lock(), SinkState::Open(_))
    }

    pub fn release_output(&self) -> bool {
        let mut state = self.sink_state.lock();
        if !matches!(&*state, SinkState::Open(_)) {
            return false;
        }
        self.shared.keep_session_alive.store(false, Ordering::Release);
        self.shared.playing.store(false, Ordering::Release);
        self.shared.wake_sink();
        self.telemetry.lock().is_playing = false;
        let prev = std::mem::replace(&mut *state, SinkState::Unavailable);
        if let SinkState::Open(handle) = prev {
            let cons = handle.stop_and_take_consumer().unwrap_or_else(|| {
                tracing::warn!(
                    "Audio sink teardown did not return ringbuf consumer; recreating ring buffer"
                );
                self.recreate_consumer_locked(&mut state)
            });
            *state = SinkState::Released(cons);
            drop(state);
            crate::trim_process_heap();
            return true;
        }
        false
    }

    pub fn release_output_if_idle(&self) -> bool {
        let mut state = self.sink_state.lock();
        if !matches!(&*state, SinkState::Open(_)) {
            return false;
        }
        {
            let tel = self.telemetry.lock();
            if self.shared.playing.load(Ordering::Acquire) || tel.is_buffering {
                return false;
            }
        }
        let prev = std::mem::replace(&mut *state, SinkState::Unavailable);
        if let SinkState::Open(handle) = prev {
            let cons = handle.stop_and_take_consumer().unwrap_or_else(|| {
                tracing::warn!(
                    "Idle audio sink teardown did not return ringbuf consumer; recreating ring buffer"
                );
                self.recreate_consumer_locked(&mut state)
            });
            *state = SinkState::Released(cons);
            drop(state);
            crate::trim_process_heap();
            return true;
        }
        false
    }

    pub fn ensure_output_open(&self) -> Result<()> {
        let mut state = self.sink_state.lock();
        self.ensure_output_open_locked(&mut state)
    }

    pub fn send(&self, cmd: AudioCommand) {
        // Apply latency-critical commands IMMEDIATELY before the decoder thread even wakes up!
        match &cmd {
            AudioCommand::SetPlaying(p) => {
                if *p {
                    let mut state = self.sink_state.lock();
                    if let Err(err) = self.ensure_output_open_locked(&mut state) {
                        tracing::error!(
                            "Failed to reopen audio output for SetPlaying(true): {err:#}"
                        );
                        let mut tel = self.telemetry.lock();
                        self.pending_play_intent
                            .store(PLAY_INTENT_PAUSE, Ordering::Release);
                        tel.is_playing = false;
                        tel.last_error = Some(err.to_string());
                        self.shared.playing.store(false, Ordering::Release);
                        self.shared.keep_session_alive.store(false, Ordering::Release);
                        return;
                    }
                    let mut tel = self.telemetry.lock();
                    self.shared.stopped.store(false, Ordering::Release);
                    self.shared.keep_session_alive.store(true, Ordering::Release);
                    if self.has_active_track.load(Ordering::Acquire) {
                        self.pending_play_intent
                            .store(PLAY_INTENT_NONE, Ordering::Release);
                        self.shared.playing.store(true, Ordering::Release);
                        tel.is_playing = true;
                    } else {
                        self.pending_play_intent
                            .store(PLAY_INTENT_PLAY, Ordering::Release);
                        self.shared.playing.store(false, Ordering::Release);
                        tel.is_playing = false;
                    }
                    drop(tel);
                    self.shared.wake_sink();
                } else {
                    let mut tel = self.telemetry.lock();
                    self.pending_play_intent
                        .store(PLAY_INTENT_PAUSE, Ordering::Release);
                    self.shared.keep_session_alive.store(false, Ordering::Release);
                    self.shared.playing.store(false, Ordering::Release);
                    tel.is_playing = false;
                    drop(tel);
                    self.shared.wake_sink();
                }
            }
            AudioCommand::LoadTrack(req) => {
                // Immediately hide the previous track's audio clock & telemetry so callers
                // (seekbar, media_sync, lyrics) never read the outgoing track's timestamp.
                let load_gen = self.prepare_track_switch();
                let start_playing = req.start_playing;
                if start_playing {
                    let mut state = self.sink_state.lock();
                    if let Err(err) = self.ensure_output_open_locked(&mut state) {
                        tracing::error!("Failed to reopen audio output for LoadTrack: {err:#}");
                        let mut tel = self.telemetry.lock();
                        tel.is_buffering = false;
                        tel.is_playing = false;
                        tel.last_error = Some(err.to_string());
                        self.shared.playing.store(false, Ordering::Release);
                        if self.latest_load_gen.load(Ordering::Acquire) == load_gen {
                            self.shared.keep_session_alive.store(false, Ordering::Release);
                        }
                        return;
                    }
                    let mut tel = self.telemetry.lock();
                    if self.latest_load_gen.load(Ordering::Acquire) != load_gen {
                        return;
                    }
                    let effective_start =
                        self.pending_play_intent.load(Ordering::Acquire) != PLAY_INTENT_PAUSE;
                    self.shared.stopped.store(false, Ordering::Release);
                    self.shared
                        .keep_session_alive
                        .store(effective_start, Ordering::Release);
                    tel.is_buffering = effective_start;
                    drop(tel);
                    self.shared.wake_sink();
                } else {
                    let mut tel = self.telemetry.lock();
                    if self.latest_load_gen.load(Ordering::Acquire) != load_gen {
                        return;
                    }
                    let effective_start =
                        self.pending_play_intent.load(Ordering::Acquire) == PLAY_INTENT_PLAY;
                    self.shared.stopped.store(false, Ordering::Release);
                    self.shared
                        .keep_session_alive
                        .store(effective_start, Ordering::Release);
                    tel.is_buffering = effective_start;
                }
                let _ = self.cmd_tx.send(DecoderCommand { cmd, load_gen });
                return;
            }
            AudioCommand::SeekSecs(secs) => {
                if !self.has_active_track.load(Ordering::Acquire) {
                    return;
                }
                let safe_secs = if secs.is_finite() { secs.max(0.0) } else { 0.0 };
                let target_frames =
                    (safe_secs * OUTPUT_SAMPLE_RATE as f64).round() as u64;
                self.pending_seek_seq.fetch_add(1, Ordering::AcqRel);
                self.pending_seek_frames
                    .store(target_frames.min(NO_PENDING_SEEK - 1), Ordering::Release);
            }
            AudioCommand::Stop => {
                {
                    let mut tel = self.telemetry.lock();
                    self.latest_load_gen.fetch_add(1, Ordering::AcqRel);
                    self.pending_play_intent
                        .store(PLAY_INTENT_NONE, Ordering::Release);
                    self.has_active_track.store(false, Ordering::Release);
                    self.active_stream_stalled.store(false, Ordering::Release);
                    self.pending_seek_frames
                        .store(NO_PENDING_SEEK, Ordering::Release);
                    self.shared.stopped.store(true, Ordering::Release);
                    self.shared.keep_session_alive.store(false, Ordering::Release);
                    self.shared.playing.store(false, Ordering::Release);
                    tel.track_id = None;
                    tel.position_secs = 0.0;
                    tel.duration_secs = 0.0;
                    tel.is_playing = false;
                    tel.is_buffering = false;
                }
                self.shared.wake_sink();
            }
            AudioCommand::SetVolume(v) => {
                let muted = self.shared.muted.load(Ordering::Acquire);
                self.shared.set_volume(*v, muted);
            }
            AudioCommand::SetMuted(m) => {
                self.shared.muted.store(*m, Ordering::Release);
            }
            AudioCommand::SetEq(eq) => {
                *self.shared.eq_dirty.lock() = Some(eq.clone());
            }
            AudioCommand::SetSpeedPitch {
                speed,
                pitch_semitones,
            } => {
                let s = clamp_speed(*speed);
                let p = clamp_pitch(*pitch_semitones);
                let mut t = self.telemetry.lock();
                t.speed = s;
                t.pitch_semitones = p;
            }
            _ => {}
        }
        let _ = self.cmd_tx.send(DecoderCommand { cmd, load_gen: 0 });
    }

    /// Immediately hide the outgoing track's live audio clock before async URL resolution begins
    /// so seekbars & lyrics never read the old track's position against the incoming track's duration.
    /// Returns the newly assigned load generation for pairing with [`Self::load_track_for_switch`].
    pub fn prepare_track_switch(&self) -> u64 {
        self.active_stream_stalled.store(false, Ordering::Release);
        self.pending_play_intent
            .store(PLAY_INTENT_NONE, Ordering::Release);
        self.shared.keep_session_alive.store(true, Ordering::Release);
        self.shared.wake_sink();
        clear_track_switch_state(
            &self.latest_load_gen,
            &self.has_active_track,
            &self.pending_seek_frames,
            &self.telemetry,
        )
    }

    /// Enqueue `LoadTrack` only if no newer `prepare_track_switch()` or `Stop` superseded
    /// `expected_gen`. Returns `false` if the request was dropped as stale.
    pub fn load_track_for_switch(&self, req: PlayTrackRequest, expected_gen: u64) -> bool {
        let start_playing = req.start_playing;
        if start_playing {
            let mut state = self.sink_state.lock();
            if self.latest_load_gen.load(Ordering::Acquire) != expected_gen {
                return false;
            }
            if let Err(err) = self.ensure_output_open_locked(&mut state) {
                tracing::error!(
                    "Failed to reopen audio output for load_track_for_switch: {err:#}"
                );
                let mut tel = self.telemetry.lock();
                tel.is_buffering = false;
                tel.is_playing = false;
                tel.last_error = Some(err.to_string());
                self.shared.playing.store(false, Ordering::Release);
                if self.latest_load_gen.load(Ordering::Acquire) == expected_gen {
                    self.shared.keep_session_alive.store(false, Ordering::Release);
                }
                return false;
            }
            let mut tel = self.telemetry.lock();
            if self.latest_load_gen.load(Ordering::Acquire) != expected_gen {
                return false;
            }
            let effective_start =
                self.pending_play_intent.load(Ordering::Acquire) != PLAY_INTENT_PAUSE;
            self.shared.stopped.store(false, Ordering::Release);
            self.shared
                .keep_session_alive
                .store(effective_start, Ordering::Release);
            tel.is_buffering = effective_start;
            drop(tel);
            self.shared.wake_sink();
        } else {
            let mut tel = self.telemetry.lock();
            if self.latest_load_gen.load(Ordering::Acquire) != expected_gen {
                return false;
            }
            let effective_start =
                self.pending_play_intent.load(Ordering::Acquire) == PLAY_INTENT_PLAY;
            self.shared.stopped.store(false, Ordering::Release);
            self.shared
                .keep_session_alive
                .store(effective_start, Ordering::Release);
            tel.is_buffering = effective_start;
        }
        let _ = self.cmd_tx.send(DecoderCommand {
            cmd: AudioCommand::LoadTrack(req),
            load_gen: expected_gen,
        });
        true
    }

    /// Enable or disable the 2048-pt FFT spectrum analyzer lazily (drops FFT buffers when off).
    pub fn set_spectrum_enabled(&self, enabled: bool) {
        self.shared.set_spectrum_enabled(enabled);
    }

    pub fn is_spectrum_enabled(&self) -> bool {
        self.shared.is_spectrum_enabled()
    }

    /// Wait-free, lock-free audio position in seconds without mutex locking or heap allocations.
    pub fn position_secs(&self) -> Option<f64> {
        read_live_position_secs(
            &self.has_active_track,
            &self.pending_seek_frames,
            &self.pos_seq,
            &self.base_pos_frames,
            &self.shared.played_frames,
        )
    }

    /// Atomically reads `(track_id, live_position_secs)` when an active track is loaded.
    pub fn active_track_position(&self) -> Option<(String, f64)> {
        if !self.has_active_track.load(Ordering::Acquire) {
            return None;
        }
        let tel = self.telemetry.lock();
        let pos = read_live_position_secs(
            &self.has_active_track,
            &self.pending_seek_frames,
            &self.pos_seq,
            &self.base_pos_frames,
            &self.shared.played_frames,
        )?;
        let track_id = tel.track_id.clone()?;
        Some((track_id, pos))
    }

    /// Approximate RMS of the latest output block before volume scaling.
    pub fn signal_level(&self) -> f32 {
        f32::from_bits(self.shared.level_bits.load(Ordering::Relaxed))
    }

    /// Lock-free 32-band logarithmic real-time audio spectrum (`0.0..=1.0`, ~34 Hz .. ~16 kHz).
    pub fn spectrum(&self) -> [f32; 32] {
        self.shared.spectrum()
    }

    /// Lock-free audio-thread beat onset counters and adaptive linear `[bass, mid, high]` bands.
    pub fn audio_beat(&self) -> crate::sink::AudioBeatSnapshot {
        self.shared.audio_beat()
    }

    pub fn snapshot(&self) -> AudioTelemetry {
        build_telemetry_snapshot(
            &self.telemetry,
            &self.has_active_track,
            &self.pending_seek_frames,
            &self.pos_seq,
            &self.base_pos_frames,
            &self.shared,
            &self.active_stream_stalled,
        )
    }

    pub fn take_expired_yt_open(&self) -> Option<String> {
        self.telemetry.lock().expired_yt_open.take()
    }

    pub fn take_gapless_switch(&self) -> Option<String> {
        self.telemetry.lock().gapless_switched_track_id.take()
    }
}

#[inline]
fn read_consistent_frames(
    seq: &AtomicU64,
    base_pos_frames: &AtomicU64,
    played_frames: &AtomicU64,
) -> u64 {
    let mut spins = 0u32;
    loop {
        let s1 = seq.load(Ordering::Acquire);
        if s1 & 1 == 1 {
            if spins < 8 {
                spins += 1;
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
            continue;
        }
        let base = base_pos_frames.load(Ordering::Acquire);
        let played = played_frames.load(Ordering::Acquire);
        fence(Ordering::Acquire);
        let s2 = seq.load(Ordering::Relaxed);
        if s1 == s2 {
            return base.saturating_add(played);
        }
        if spins < 8 {
            spins += 1;
            std::hint::spin_loop();
        } else {
            std::thread::yield_now();
        }
    }
}

#[inline]
fn reset_position_seqlock(
    seq: &AtomicU64,
    base_pos_frames: &AtomicU64,
    played_frames: &AtomicU64,
    new_base: u64,
) {
    seq.fetch_add(1, Ordering::AcqRel);
    base_pos_frames.store(new_base, Ordering::Release);
    played_frames.store(0, Ordering::Release);
    seq.fetch_add(1, Ordering::Release);
}

#[inline]
fn commit_gapless_seqlock(
    seq: &AtomicU64,
    base_pos_frames: &AtomicU64,
    played_frames: &AtomicU64,
    handoff_at_played: u64,
    new_base_frames: u64,
) {
    seq.fetch_add(1, Ordering::AcqRel);
    base_pos_frames.store(new_base_frames, Ordering::Release);
    let mut cur = played_frames.load(Ordering::Acquire);
    while let Err(actual) = played_frames.compare_exchange_weak(
        cur,
        cur.saturating_sub(handoff_at_played),
        Ordering::AcqRel,
        Ordering::Acquire,
    ) {
        cur = actual;
    }
    seq.fetch_add(1, Ordering::Release);
}

fn format_stream_quality(
    cp: &AudioCodecParameters,
    num_frames: Option<u64>,
    byte_len: Option<u64>,
    req_duration_ms: u64,
) -> Option<String> {
    use symphonia::core::codecs::audio::well_known::{
        CODEC_ID_AAC, CODEC_ID_ALAC, CODEC_ID_FLAC, CODEC_ID_MP3, CODEC_ID_OPUS,
        CODEC_ID_PCM_F32LE, CODEC_ID_PCM_F64LE, CODEC_ID_PCM_S16BE, CODEC_ID_PCM_S16LE,
        CODEC_ID_PCM_S24BE, CODEC_ID_PCM_S24LE, CODEC_ID_PCM_S32BE, CODEC_ID_PCM_S32LE,
        CODEC_ID_PCM_S8, CODEC_ID_PCM_U16LE, CODEC_ID_PCM_U24LE, CODEC_ID_PCM_U32LE,
        CODEC_ID_PCM_U8, CODEC_ID_VORBIS,
    };

    let (codec_label, is_lossless) = match cp.codec {
        CODEC_ID_FLAC => ("FLAC", true),
        CODEC_ID_ALAC => ("ALAC", true),
        CODEC_ID_PCM_S16LE
        | CODEC_ID_PCM_S24LE
        | CODEC_ID_PCM_S32LE
        | CODEC_ID_PCM_F32LE
        | CODEC_ID_PCM_F64LE
        | CODEC_ID_PCM_U8
        | CODEC_ID_PCM_S16BE
        | CODEC_ID_PCM_S24BE
        | CODEC_ID_PCM_S32BE
        | CODEC_ID_PCM_S8
        | CODEC_ID_PCM_U16LE
        | CODEC_ID_PCM_U24LE
        | CODEC_ID_PCM_U32LE => ("PCM", true),
        CODEC_ID_MP3 => ("MP3", false),
        CODEC_ID_AAC => ("AAC", false),
        CODEC_ID_VORBIS => ("OGG", false),
        CODEC_ID_OPUS => ("OPUS", false),
        _ => return None,
    };

    if is_lossless {
        let bits = cp.bits_per_sample.or(cp.bits_per_coded_sample);
        let sr = cp.sample_rate.map(|hz| {
            if hz % 1000 == 0 {
                format!("{}k", hz / 1000)
            } else {
                format!("{:.1}k", hz as f64 / 1000.0)
            }
        });
        return Some(match (bits, sr) {
            (Some(b), Some(s)) => format!("{codec_label} {b}/{s}"),
            (None, Some(s)) => format!("{codec_label} {s}"),
            _ => codec_label.to_string(),
        });
    }

    let dur_secs = match (num_frames, cp.sample_rate) {
        (Some(frames), Some(rate)) if frames > 0 && rate > 0 => frames as f64 / rate as f64,
        _ => req_duration_ms as f64 / 1000.0,
    };
    if let Some(bytes) = byte_len.filter(|&b| b > 0)
        && dur_secs > 1.0 {
            let raw_kbps = (bytes as f64 * 8.0) / (dur_secs * 1000.0);
            const TIERS: &[u32] = &[64, 96, 128, 160, 192, 224, 256, 320];
            let snapped = TIERS
                .iter()
                .copied()
                .min_by(|a, b| {
                    (raw_kbps - *a as f64)
                        .abs()
                        .total_cmp(&(raw_kbps - *b as f64).abs())
                })
                .filter(|t| (raw_kbps - *t as f64).abs() <= 12.0)
                .unwrap_or_else(|| (raw_kbps.round() as u32).clamp(32, 1500));
            return Some(format!("{codec_label} {snapped}"));
        }
    Some(codec_label.to_string())
}

struct ActiveDecoder {
    req: PlayTrackRequest,
    stream_quality: Option<String>,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id_num: u32,
    src_rate: u32,
    time_base: Option<TimeBase>,
    sample_spec: Option<AudioSpec>,
    sample_buf: Vec<f32>,
    resampler: Option<Fft<f32>>,
    resamp_trim_delay: usize,
    resamp_in_l: Vec<f32>,
    resamp_in_r: Vec<f32>,
    resamp_in_pos: usize,
    resamp_scratch: [Vec<f32>; 2],
    resamp_out_scratch: [Vec<f32>; 2],
    pending_out: Vec<f32>,
    pending_offset: usize,
    decoded_frames: u64,
    eof: bool,
}

impl ActiveDecoder {
    #[cfg(test)]
    fn open(req: PlayTrackRequest) -> Result<Self> {
        Self::open_with_stall_and_cancel(req, None, None)
    }

    fn open_with_stall_and_cancel(
        req: PlayTrackRequest,
        stalled: Option<Arc<AtomicBool>>,
        cancel: Option<&OpenCancelToken>,
    ) -> Result<Self> {
        let media_src = open_media_source_with_cancel(&req.media, stalled, cancel)?;
        let byte_len = media_src.byte_len();
        let mss = MediaSourceStream::new(media_src, Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = req.media.extension_hint() {
            hint.with_extension(ext);
        }

        let format = symphonia::default::get_probe().probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )?;

        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| anyhow::anyhow!("No audio track found in stream"))?;
        let track_id_num = track.id;
        let audio_params = track
            .codec_params
            .as_ref()
            .and_then(|cp| cp.audio())
            .ok_or_else(|| anyhow::anyhow!("No audio codec parameters found in stream"))?;
        let src_rate = audio_params.sample_rate.unwrap_or(44_100);
        let time_base = track.time_base;
        let stream_quality =
            format_stream_quality(audio_params, track.num_frames, byte_len, req.duration_ms);

        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(audio_params, &AudioDecoderOptions::default())?;

        let (resampler, resamp_trim_delay, resamp_out_cap) = if src_rate != OUTPUT_SAMPLE_RATE {
            let rs = Fft::<f32>::new(
                src_rate as usize,
                OUTPUT_SAMPLE_RATE as usize,
                1024,
                2,
                FixedSync::Both,
            )?;
            let delay = rs.output_delay();
            let out_cap = rs.output_frames_max();
            (Some(rs), delay, out_cap)
        } else {
            (None, 0, 0)
        };

        Ok(Self {
            req,
            stream_quality,
            format,
            decoder,
            track_id_num,
            src_rate,
            time_base,
            sample_spec: None,
            sample_buf: Vec::new(),
            resampler,
            resamp_trim_delay,
            resamp_in_l: Vec::with_capacity(4096),
            resamp_in_r: Vec::with_capacity(4096),
            resamp_in_pos: 0,
            resamp_scratch: [Vec::with_capacity(1024), Vec::with_capacity(1024)],
            resamp_out_scratch: [vec![0.0; resamp_out_cap], vec![0.0; resamp_out_cap]],
            pending_out: Vec::with_capacity(8192),
            pending_offset: 0,
            decoded_frames: 0,
            eof: false,
        })
    }

    fn decoded_secs(&self) -> f64 {
        self.decoded_frames as f64 / OUTPUT_SAMPLE_RATE as f64
    }

    fn ts_to_secs(&self, ts: Timestamp) -> f64 {
        ts_to_secs_raw(self.time_base, self.src_rate, ts)
    }

    fn ensure_src_rate(&mut self, rate: u32) -> Result<()> {
        if rate == 0 || rate == self.src_rate {
            return Ok(());
        }
        tracing::info!(
            "Updating decoder resampler sample rate {} -> {} Hz for track {}",
            self.src_rate,
            rate,
            self.req.track_id
        );
        self.src_rate = rate;
        self.resamp_in_l.clear();
        self.resamp_in_r.clear();
        self.resamp_in_pos = 0;
        if self.src_rate != OUTPUT_SAMPLE_RATE {
            let rs = Fft::<f32>::new(
                self.src_rate as usize,
                OUTPUT_SAMPLE_RATE as usize,
                1024,
                2,
                FixedSync::Both,
            )?;
            let out_cap = rs.output_frames_max();
            self.resamp_trim_delay = rs.output_delay();
            self.resamp_out_scratch[0].resize(out_cap, 0.0);
            self.resamp_out_scratch[1].resize(out_cap, 0.0);
            self.resampler = Some(rs);
        } else {
            self.resampler = None;
            self.resamp_trim_delay = 0;
        }
        Ok(())
    }

    fn emit_sample_buf(&mut self, skip_src_frames: usize) -> Result<()> {
        let Some(spec) = self.sample_spec.clone() else {
            return Ok(());
        };
        let channels = spec.channels().count().max(1);
        self.ensure_src_rate(spec.rate())?;

        let samples = self.sample_buf.as_slice();
        let skip_samples = skip_src_frames.saturating_mul(channels).min(samples.len());
        let trimmed = &samples[skip_samples..];

        let mut weights_buf = [(0.0f32, 0.0f32); 32];
        let weights_len = if channels > 2 {
            build_downmix_weights(spec.channels(), channels, &mut weights_buf)
        } else {
            0
        };
        let weights = &weights_buf[..weights_len];

        self.pending_out.clear();
        self.pending_offset = 0;

        if let Some(ref mut rs) = self.resampler {
            for frame in trimmed.chunks_exact(channels) {
                let (l, r) = if channels == 1 {
                    (frame[0], frame[0])
                } else if channels == 2 {
                    (frame[0], frame[1])
                } else {
                    downmix_frame_to_stereo(frame, weights)
                };
                self.resamp_in_l.push(l);
                self.resamp_in_r.push(r);
            }
            let needed = rs.input_frames_next();
            let out_cap = rs.output_frames_max();
            while self.resamp_in_l.len().saturating_sub(self.resamp_in_pos) >= needed {
                let start = self.resamp_in_pos;
                let end = start + needed;
                self.resamp_scratch[0].clear();
                self.resamp_scratch[1].clear();
                self.resamp_scratch[0].extend_from_slice(&self.resamp_in_l[start..end]);
                self.resamp_scratch[1].extend_from_slice(&self.resamp_in_r[start..end]);
                self.resamp_in_pos = end;
                let in_buf = SequentialSliceOfVecs::new(&self.resamp_scratch, 2, needed)?;
                let mut out_buf =
                    SequentialSliceOfVecs::new_mut(&mut self.resamp_out_scratch, 2, out_cap)?;
                let (_, out_n) = rs.process_into_buffer(&in_buf, &mut out_buf, None)?;
                let skip = self.resamp_trim_delay.min(out_n);
                self.resamp_trim_delay -= skip;
                let emit = out_n.saturating_sub(skip);
                self.pending_out.reserve(emit * 2);
                for i in skip..out_n {
                    self.pending_out.push(self.resamp_out_scratch[0][i]);
                    self.pending_out.push(self.resamp_out_scratch[1][i]);
                }
            }
            if self.resamp_in_pos >= self.resamp_in_l.len() {
                self.resamp_in_l.clear();
                self.resamp_in_r.clear();
                self.resamp_in_pos = 0;
            } else if self.resamp_in_pos >= 4096 {
                self.resamp_in_l.drain(..self.resamp_in_pos);
                self.resamp_in_r.drain(..self.resamp_in_pos);
                self.resamp_in_pos = 0;
            }
        } else {
            let n_frames = trimmed.len() / channels;
            self.pending_out.reserve(n_frames * 2);
            for frame in trimmed.chunks_exact(channels) {
                let (l, r) = if channels == 1 {
                    (frame[0], frame[0])
                } else if channels == 2 {
                    (frame[0], frame[1])
                } else {
                    downmix_frame_to_stereo(frame, weights)
                };
                self.pending_out.push(l);
                self.pending_out.push(r);
            }
        }
        Ok(())
    }

    fn seek(&mut self, secs: f64) -> Result<u64> {
        let secs = secs.max(0.0);
        let time = Time::try_from_secs_f64(secs).unwrap_or(Time::ZERO);
        let seeked = self.format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time,
                track_id: Some(self.track_id_num),
            },
        )?;
        self.decoder.reset();
        if let Some(ref mut rs) = self.resampler {
            rs.reset();
            self.resamp_trim_delay = rs.output_delay();
        } else {
            self.resamp_trim_delay = 0;
        }
        self.resamp_in_l.clear();
        self.resamp_in_r.clear();
        self.resamp_in_pos = 0;
        self.pending_out.clear();
        self.pending_offset = 0;
        self.eof = false;

        let required_secs = self.ts_to_secs(seeked.required_ts);
        let actual_secs = self.ts_to_secs(seeked.actual_ts);
        let mut landed_secs = actual_secs;

        // Symphonia `SeekMode::Accurate` lands at the nearest keyframe/packet <= `required_ts`
        // (up to several seconds earlier on coarse FLAC seektables or VBR MP3). Decode & trim
        // pre-roll packets up to `required_ts` so audio clock, Jam sync, and lyrics stay exact!
        if seeked.required_ts > seeked.actual_ts && (required_secs - actual_secs) <= 15.0 {
            let mut preroll_decoded_secs = 0.0f64;
            for _ in 0..4096 {
                let packet = match self.format.next_packet() {
                    Ok(Some(p)) => p,
                    Ok(None) => {
                        self.eof = true;
                        break;
                    }
                    Err(SymphoniaError::ResetRequired) => {
                        self.decoder.reset();
                        continue;
                    }
                    Err(SymphoniaError::IoError(e))
                        if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                    {
                        self.eof = true;
                        break;
                    }
                    Err(_) => break,
                };
                if packet.track_id != self.track_id_num {
                    continue;
                }
                let pkt_ts = packet.pts;
                let pkt_dur = packet.dur;
                let time_base = self.time_base;
                let src_rate = self.src_rate;
                let mut exceeded_preroll = false;
                let decoded_info = {
                    let decoded = match self.decoder.decode(&packet) {
                        Ok(d) => d,
                        Err(SymphoniaError::DecodeError(_)) => continue,
                        Err(_) => break,
                    };
                    let pkt_rate = decoded.spec().rate().max(1);
                    let pkt_frames = decoded.frames();
                    let pkt_secs = ts_to_secs_raw(time_base, src_rate, pkt_ts);
                    let pkt_dur_secs = pkt_frames as f64 / f64::from(pkt_rate);
                    let pkt_end_ts = if !pkt_dur.is_zero() {
                        pkt_ts.saturating_add(pkt_dur)
                    } else if pkt_secs + pkt_dur_secs > required_secs {
                        seeked.required_ts.saturating_add(SymphoniaDuration::new(1))
                    } else {
                        pkt_ts
                    };
                    if pkt_ts >= seeked.required_ts {
                        copy_into_sample_buf(&mut self.sample_spec, &mut self.sample_buf, decoded);
                        Some((0usize, pkt_secs))
                    } else if pkt_end_ts > seeked.required_ts {
                        let skip_frames = ((required_secs - pkt_secs).max(0.0)
                            * f64::from(pkt_rate))
                        .round() as usize;
                        let clamped_skip = skip_frames.min(pkt_frames);
                        copy_into_sample_buf(&mut self.sample_spec, &mut self.sample_buf, decoded);
                        Some((
                            clamped_skip,
                            pkt_secs + (clamped_skip as f64 / f64::from(pkt_rate)),
                        ))
                    } else {
                        landed_secs = ts_to_secs_raw(time_base, src_rate, pkt_end_ts);
                        preroll_decoded_secs += pkt_dur_secs;
                        if preroll_decoded_secs > 20.0 {
                            exceeded_preroll = true;
                        }
                        None
                    }
                };
                if let Some((skip_frames, exact_secs)) = decoded_info {
                    self.emit_sample_buf(skip_frames)?;
                    landed_secs = exact_secs;
                    break;
                }
                if exceeded_preroll {
                    break;
                }
            }
        }

        let fpos = (landed_secs.max(0.0) * OUTPUT_SAMPLE_RATE as f64).round() as u64;
        self.decoded_frames = fpos + (self.pending_out.len() / 2) as u64;
        Ok(fpos)
    }

    /// Flush both buffered partial input and Fft's internal overlap-add delay on EOF
    /// so gapless 44.1 kHz tracks never clip their final ~11.7 ms tail.
    fn flush_resampler_tail(&mut self) -> bool {
        let Some(ref mut rs) = self.resampler else {
            return false;
        };
        let remaining = self.resamp_in_l.len().saturating_sub(self.resamp_in_pos);
        let delay_out = rs.output_delay();
        let expected_tail = ((remaining as f64 * f64::from(OUTPUT_SAMPLE_RATE))
            / f64::from(self.src_rate.max(1)))
        .round() as usize;
        let mut need_out = expected_tail + delay_out.saturating_sub(self.resamp_trim_delay);
        if need_out == 0 {
            return false;
        }
        let needed = rs.input_frames_next();
        let out_cap = rs.output_frames_max();
        self.pending_out.clear();
        self.pending_offset = 0;
        self.pending_out.reserve(need_out * 2);
        let mut first_block = true;
        for _ in 0..3 {
            if need_out == 0 {
                break;
            }
            self.resamp_scratch[0].clear();
            self.resamp_scratch[1].clear();
            if first_block {
                self.resamp_scratch[0].extend_from_slice(&self.resamp_in_l[self.resamp_in_pos..]);
                self.resamp_scratch[1].extend_from_slice(&self.resamp_in_r[self.resamp_in_pos..]);
                self.resamp_in_l.clear();
                self.resamp_in_r.clear();
                self.resamp_in_pos = 0;
                first_block = false;
            }
            self.resamp_scratch[0].resize(needed, 0.0);
            self.resamp_scratch[1].resize(needed, 0.0);
            let Ok(in_buf) = SequentialSliceOfVecs::new(&self.resamp_scratch, 2, needed) else {
                break;
            };
            let Ok(mut out_buf) =
                SequentialSliceOfVecs::new_mut(&mut self.resamp_out_scratch, 2, out_cap)
            else {
                break;
            };
            let Ok((_, out_n)) = rs.process_into_buffer(&in_buf, &mut out_buf, None) else {
                break;
            };
            let skip = self.resamp_trim_delay.min(out_n);
            self.resamp_trim_delay -= skip;
            let avail = out_n.saturating_sub(skip);
            let take = avail.min(need_out);
            for i in skip..(skip + take) {
                self.pending_out.push(self.resamp_out_scratch[0][i]);
                self.pending_out.push(self.resamp_out_scratch[1][i]);
            }
            need_out -= take;
        }
        if !self.pending_out.is_empty() {
            self.decoded_frames += (self.pending_out.len() / 2) as u64;
            true
        } else {
            false
        }
    }

    /// Decode next chunk into `self.pending_out` (48 kHz interleaved stereo `f32`).
    fn decode_next_packet(&mut self) -> Result<bool> {
        if self.eof {
            return Ok(false);
        }
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.eof = true;
                    return Ok(self.flush_resampler_tail());
                }
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    self.eof = true;
                    return Ok(self.flush_resampler_tail());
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
            if packet.track_id != self.track_id_num {
                continue;
            }
            {
                let decoded = match self.decoder.decode(&packet) {
                    Ok(d) => d,
                    Err(SymphoniaError::DecodeError(_)) => continue,
                    Err(e) => return Err(e.into()),
                };
                copy_into_sample_buf(&mut self.sample_spec, &mut self.sample_buf, decoded);
            }
            self.emit_sample_buf(0)?;
            if !self.pending_out.is_empty() {
                self.decoded_frames += (self.pending_out.len() / 2) as u64;
                return Ok(true);
            }
        }
    }
}

#[inline]
fn ts_to_secs_raw(time_base: Option<TimeBase>, src_rate: u32, ts: Timestamp) -> f64 {
    if let Some(tb) = time_base {
        tb.calc_time_saturating(ts).as_secs_f64()
    } else {
        ts.get() as f64 / f64::from(src_rate.max(1))
    }
}

fn build_downmix_weights(channels: &Channels, ch_count: usize, buf: &mut [(f32, f32); 32]) -> usize {
    let n = ch_count.min(32);
    let mut sum_l = 0.0f32;
    let mut sum_r = 0.0f32;
    let frac = std::f32::consts::FRAC_1_SQRT_2;

    if let Channels::Positioned(positions) = channels {
        let bits = positions.bits();
        let mut idx = 0usize;
        for bit in 0..64u32 {
            let mask = 1u64 << bit;
            if bits & mask == 0 {
                continue;
            }
            if idx >= n {
                break;
            }
            let pos = Position::from_bits_truncate(mask);
            let (wl, wr) = if pos == Position::FRONT_LEFT {
                (1.0, 0.0)
            } else if pos == Position::FRONT_RIGHT {
                (0.0, 1.0)
            } else if pos == Position::LFE1 || pos == Position::LFE2 {
                (0.0, 0.0)
            } else if pos == Position::FRONT_LEFT_CENTER {
                (0.85, 0.15)
            } else if pos == Position::FRONT_RIGHT_CENTER {
                (0.15, 0.85)
            } else if pos == Position::REAR_LEFT
                || pos == Position::SIDE_LEFT
                || pos == Position::TOP_FRONT_LEFT
                || pos == Position::TOP_REAR_LEFT
                || pos == Position::TOP_SIDE_LEFT
                || pos == Position::BOTTOM_FRONT_LEFT
                || pos == Position::FRONT_LEFT_WIDE
            {
                (frac, 0.0)
            } else if pos == Position::REAR_RIGHT
                || pos == Position::SIDE_RIGHT
                || pos == Position::TOP_FRONT_RIGHT
                || pos == Position::TOP_REAR_RIGHT
                || pos == Position::TOP_SIDE_RIGHT
                || pos == Position::BOTTOM_FRONT_RIGHT
                || pos == Position::FRONT_RIGHT_WIDE
            {
                (0.0, frac)
            } else {
                (frac, frac)
            };
            buf[idx] = (wl, wr);
            sum_l += wl;
            sum_r += wr;
            idx += 1;
        }
        for w in &mut buf[idx..n] {
            *w = (0.0, 0.0);
        }
    } else {
        for (idx, w) in buf.iter_mut().take(n).enumerate() {
            let (wl, wr) = match idx {
                0 => (1.0, 0.0),
                1 => (0.0, 1.0),
                2 => (frac, frac),
                3 if n >= 6 => (0.0, 0.0),
                3 => (0.5, 0.5),
                i if i.is_multiple_of(2) => (frac, 0.0),
                _ => (0.0, frac),
            };
            *w = (wl, wr);
            sum_l += wl;
            sum_r += wr;
        }
    }

    let norm = sum_l.max(sum_r).max(1.0);
    let inv = 1.0 / norm;
    for w in &mut buf[..n] {
        w.0 *= inv;
        w.1 *= inv;
    }
    n
}

#[inline]
fn downmix_frame_to_stereo(frame: &[f32], weights: &[(f32, f32)]) -> (f32, f32) {
    let mut l = 0.0f32;
    let mut r = 0.0f32;
    for (&s, &(wl, wr)) in frame.iter().zip(weights.iter()) {
        l += s * wl;
        r += s * wr;
    }
    (l, r)
}

fn copy_into_sample_buf(
    spec_slot: &mut Option<AudioSpec>,
    buf: &mut Vec<f32>,
    decoded: GenericAudioBufferRef<'_>,
) {
    *spec_slot = Some(decoded.spec().clone());
    decoded.copy_to_vec_interleaved(buf);
}

struct ActiveNeuralPlayback {
    transition: PreRenderedTransition,
    /// Current sample offset (interleaved stereo, always even) in `transition.pcm_48k`.
    offset: usize,
    /// Short 20ms tail of `pcm_48k` saved to blend cleanly into Deck B on handoff.
    exit_blend_frames: usize,
}

fn track_norm_gain(req: &PlayTrackRequest, norm_enabled: bool) -> f32 {
    if !norm_enabled {
        return 1.0;
    }
    match req.r128_lufs {
        Some(i) => r128_gain(i, req.r128_peak.unwrap_or(f32::NAN)),
        None => 1.0,
    }
}

fn request_ring_flush(
    prod: &ringbuf::HeapProd<f32>,
    shared: &OutputShared,
    flush_ring: &mut bool,
) {
    shared.flush_generation.fetch_add(1, Ordering::Release);
    if shared.stream_playing.load(Ordering::Acquire) {
        shared.flush_requested.store(true, Ordering::Release);
        *flush_ring = true;
    } else {
        let _flush_guard = shared.flush_sync.lock();
        if shared.stream_playing.load(Ordering::Acquire) {
            shared.flush_requested.store(true, Ordering::Release);
            *flush_ring = true;
        } else {
            shared.flush_requested.store(false, Ordering::Release);
            let stale = prod.occupied_len();
            shared.skip_stale_samples.store(stale, Ordering::Release);
            *flush_ring = false;
        }
    }
    shared.wake_sink();
}

struct PendingGaplessSwitch {
    handoff_at_played: u64,
    handoff_base_frames: u64,
    next_id: String,
    next_dur: f64,
    next_q: Option<String>,
    cur_bpm: Option<f32>,
    cur_cam: Option<String>,
}

fn commit_pending_gapless(
    pg: PendingGaplessSwitch,
    pos_seq: &AtomicU64,
    base_pos_frames: &AtomicU64,
    played_frames: &AtomicU64,
    pushed_source_frames: &mut u64,
    telemetry: &Mutex<AudioTelemetry>,
) {
    commit_gapless_seqlock(
        pos_seq,
        base_pos_frames,
        played_frames,
        pg.handoff_at_played,
        pg.handoff_base_frames,
    );
    *pushed_source_frames = pushed_source_frames.saturating_sub(pg.handoff_at_played);
    let mut t = telemetry.lock();
    t.track_id = Some(pg.next_id.clone());
    t.stream_quality = pg.next_q;
    t.duration_secs = pg.next_dur;
    t.gapless_switched_track_id = Some(pg.next_id);
    t.finished_counter = t.finished_counter.wrapping_add(1);
    t.dj_mixing = false;
    t.dj_mix_progress = 0.0;
    t.dj_active_fx.clear();
    t.dj_next_track_id = None;
    t.current_bpm = pg.cur_bpm;
    t.current_camelot = pg.cur_cam;
    t.next_bpm = None;
    t.next_camelot = None;
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn commit_opened_load_track(
    load_gen: u64,
    req: &PlayTrackRequest,
    opened: Result<ActiveDecoder>,
    latest_load_gen: &AtomicU64,
    has_active_track: &AtomicBool,
    pos_seq: &AtomicU64,
    base_pos_frames: &AtomicU64,
    prod: &ringbuf::HeapProd<f32>,
    shared: &OutputShared,
    telemetry: &Mutex<AudioTelemetry>,
    flush_ring: &mut bool,
    pushed_source_frames: &mut u64,
    active: &mut Option<ActiveDecoder>,
) -> bool {
    commit_opened_load_track_with_intent(
        load_gen,
        req,
        opened,
        latest_load_gen,
        has_active_track,
        pos_seq,
        base_pos_frames,
        prod,
        shared,
        telemetry,
        flush_ring,
        pushed_source_frames,
        active,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn commit_opened_load_track_with_intent(
    load_gen: u64,
    req: &PlayTrackRequest,
    opened: Result<ActiveDecoder>,
    latest_load_gen: &AtomicU64,
    has_active_track: &AtomicBool,
    pos_seq: &AtomicU64,
    base_pos_frames: &AtomicU64,
    prod: &ringbuf::HeapProd<f32>,
    shared: &OutputShared,
    telemetry: &Mutex<AudioTelemetry>,
    flush_ring: &mut bool,
    pushed_source_frames: &mut u64,
    active: &mut Option<ActiveDecoder>,
    pending_play_intent: Option<&AtomicU8>,
) -> bool {
    if latest_load_gen.load(Ordering::Acquire) != load_gen {
        return false;
    }
    match opened {
        Ok(mut dec) => {
            let mut init_frame = 0u64;
            if req.start_position_secs > 0.05
                && let Ok(fpos) = dec.seek(req.start_position_secs)
            {
                init_frame = fpos;
            }
            if latest_load_gen.load(Ordering::Acquire) != load_gen {
                return false;
            }
            request_ring_flush(prod, shared, flush_ring);
            reset_position_seqlock(pos_seq, base_pos_frames, &shared.played_frames, init_frame);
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
            let stream_quality = dec.stream_quality.clone();
            let effective_playing = {
                let mut t = telemetry.lock();
                if latest_load_gen.load(Ordering::Acquire) != load_gen {
                    return false;
                }
                let intent = pending_play_intent
                    .map(|a| a.swap(PLAY_INTENT_NONE, Ordering::AcqRel))
                    .unwrap_or(PLAY_INTENT_NONE);
                let play = match intent {
                    PLAY_INTENT_PAUSE => false,
                    PLAY_INTENT_PLAY => true,
                    _ => req.start_playing,
                };
                *pushed_source_frames = 0;
                has_active_track.store(true, Ordering::Release);
                *active = Some(dec);
                t.track_id = Some(req.track_id.clone());
                t.stream_quality = stream_quality;
                t.duration_secs = req.duration_ms as f64 / 1000.0;
                t.is_buffering = false;
                t.is_playing = play;
                t.current_bpm = cur_bpm;
                t.current_camelot = cur_cam;
                t.next_bpm = None;
                t.next_camelot = None;
                shared.playing.store(play, Ordering::Release);
                shared.keep_session_alive.store(play, Ordering::Release);
                play
            };
            if effective_playing {
                shared.wake_sink();
            }
            true
        }
        Err(e) => {
            let mut t = telemetry.lock();
            if latest_load_gen.load(Ordering::Acquire) != load_gen {
                return false;
            }
            if let Some(intent) = pending_play_intent {
                intent.store(PLAY_INTENT_NONE, Ordering::Release);
            }
            tracing::error!("Failed to open audio stream for {}: {e:#}", req.track_id);
            *active = None;
            has_active_track.store(false, Ordering::Release);
            t.track_id = None;
            t.stream_quality = None;
            t.is_buffering = false;
            t.is_playing = false;
            t.last_error = Some(format!("Ошибка декодирования: {e:#}"));
            t.last_error_http_status = extract_http_fatal_status(&e);
            if req.start_playing
                && matches!(req.media, TrackMediaInput::YtStreamUrl { .. })
                && matches!(t.last_error_http_status, Some(403 | 410))
            {
                t.expired_yt_open = Some(req.track_id.clone());
            } else {
                shared.keep_session_alive.store(false, Ordering::Release);
            }
            shared.playing.store(false, Ordering::Release);
            false
        }
    }
}

#[cfg(test)]
fn decoder_loop(
    cmd_rx: Receiver<DecoderCommand>,
    prod: ringbuf::HeapProd<f32>,
    shared: Arc<OutputShared>,
    telemetry: Arc<Mutex<AudioTelemetry>>,
    clock: DecoderClock,
) {
    decoder_loop_with_recovery(cmd_rx, prod, shared, telemetry, clock, None, None);
}

fn decoder_loop_with_recovery(
    cmd_rx: Receiver<DecoderCommand>,
    mut prod: ringbuf::HeapProd<f32>,
    shared: Arc<OutputShared>,
    telemetry: Arc<Mutex<AudioTelemetry>>,
    clock: DecoderClock,
    pending_play_intent: Option<Arc<AtomicU8>>,
    replacement_prod: Option<Arc<Mutex<Option<ringbuf::HeapProd<f32>>>>>,
) {
    let DecoderClock {
        base_pos_frames,
        pos_seq,
        pending_seek_frames,
        pending_seek_seq,
        has_active_track,
        latest_load_gen,
        active_stream_stalled,
    } = clock;

    let mut active: Option<ActiveDecoder> = None;
    let mut preloaded: Option<ActiveDecoder> = None;
    let mut pending_gapless: Option<PendingGaplessSwitch> = None;
    let mut pushed_source_frames: u64 = 0;
    let preload_gen = Arc::new(AtomicU64::new(0));
    let mut preload_inflight: Option<(String, TrackMediaInput)> = None;
    let (preload_tx, preload_rx) = mpsc::channel::<(u64, Option<ActiveDecoder>)>();
    let mut pending_neural: Option<PreRenderedTransition> = None;
    let mut active_neural: Option<ActiveNeuralPlayback> = None;
    let mut norm_enabled = true;
    let mut crossfade_secs = 0.0f32;
    let mut dj_cfg = DjConfig::default();
    let mut dj_proc: Option<DjTransitionProcessor> = None;
    let mut dj_b_start_frame: u64 = 0;
    let mut manual_mix_now = false;
    let mut mix_counter = 0u64;
    let mut mix_out_buf: Vec<f32> = Vec::with_capacity(8192);
    let mut mix_out_offset: usize = 0;
    let mut scaled_buf: Vec<f32> = Vec::with_capacity(8192);
    let mut speed_pitch = SpeedPitchProcessor::new();
    let mut flush_ring = false;
    let mut pending_cmds: VecDeque<DecoderCommand> = VecDeque::new();

    loop {
        // Install a recreated ringbuf producer if sink teardown failed to return the old consumer.
        if let Some(ref slot) = replacement_prod
            && let Some(new_prod) = slot.lock().take()
        {
            prod = new_prod;
            flush_ring = false;
            shared.flush_requested.store(false, Ordering::Release);
            shared.skip_stale_samples.store(0, Ordering::Release);
            speed_pitch.reset();
            mix_out_buf.clear();
            mix_out_offset = 0;
            if let Some(pg) = pending_gapless.take() {
                commit_pending_gapless(
                    pg,
                    &pos_seq,
                    &base_pos_frames,
                    &shared.played_frames,
                    &mut pushed_source_frames,
                    &telemetry,
                );
            }
            if let Some(ref mut dec) = active {
                let cur_frames =
                    read_consistent_frames(&pos_seq, &base_pos_frames, &shared.played_frames);
                let cur_secs = cur_frames as f64 / OUTPUT_SAMPLE_RATE as f64;
                if let Ok(frame_pos) = dec.seek(cur_secs) {
                    reset_position_seqlock(
                        &pos_seq,
                        &base_pos_frames,
                        &shared.played_frames,
                        frame_pos,
                    );
                }
                pushed_source_frames = 0;
            }
        }

        // Commit a queued gapless track switch the exact moment the audio sink finishes
        // draining the outgoing track's tail from the ringbuf (eliminating the ~1.4s clock jump!).
        if let Some(ref pg) = pending_gapless
            && (shared.played_frames.load(Ordering::Acquire) >= pg.handoff_at_played
                || (prod.occupied_len() == 0 && mix_out_offset >= mix_out_buf.len()))
            && let Some(pg) = pending_gapless.take()
        {
            commit_pending_gapless(
                pg,
                &pos_seq,
                &base_pos_frames,
                &shared.played_frames,
                &mut pushed_source_frames,
                &telemetry,
            );
        }

        // Harvest any background-opened next track without blocking decoding!
        while let Ok((req_gen, dec_opt)) = preload_rx.try_recv() {
            if req_gen == preload_gen.load(Ordering::Acquire) {
                preload_inflight = None;
                if let Some(dec) = dec_opt
                    && dj_proc.is_none()
                    && active_neural.is_none()
                {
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
                    preloaded = Some(dec);
                    let mut t = telemetry.lock();
                    t.next_bpm = nb;
                    t.next_camelot = nc;
                }
            }
        }

        // Drain all pending commands first (non-blocking; parking happens below when idle/paused)
        loop {
            let cmd = if let Some(c) = pending_cmds.pop_front() {
                Ok(c)
            } else {
                cmd_rx.try_recv()
            };

            match cmd {
                Ok(DecoderCommand {
                    cmd: AudioCommand::Shutdown,
                    ..
                })
                | Err(TryRecvError::Disconnected) => {
                    preload_gen.fetch_add(1, Ordering::AcqRel);
                    shared.stopped.store(true, Ordering::Release);
                    shared.playing.store(false, Ordering::Release);
                    shared.wake_sink();
                    return;
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::LoadTrack(req),
                    load_gen,
                }) => {
                    let accepted = {
                        let mut t = telemetry.lock();
                        if latest_load_gen.load(Ordering::Acquire) != load_gen {
                            false
                        } else {
                            let intent = pending_play_intent
                                .as_ref()
                                .map(|a| a.load(Ordering::Acquire))
                                .unwrap_or(PLAY_INTENT_NONE);
                            let buffering = matches!(intent, PLAY_INTENT_PLAY)
                                || (req.start_playing && intent != PLAY_INTENT_PAUSE);
                            shared.stopped.store(false, Ordering::Release);
                            shared.playing.store(false, Ordering::Release);
                            has_active_track.store(false, Ordering::Release);
                            t.track_id = Some(req.track_id.clone());
                            t.stream_quality = None;
                            t.duration_secs = req.duration_ms as f64 / 1000.0;
                            t.is_buffering = buffering;
                            t.expired_yt_open = None;
                            t.last_error = None;
                            t.last_error_http_status = None;
                            t.dj_mixing = false;
                            t.dj_mix_progress = 0.0;
                            t.dj_active_fx.clear();
                            t.dj_next_track_id = None;
                            t.current_bpm = req
                                .dj_analysis
                                .as_ref()
                                .map(|a| a.bpm)
                                .filter(|&b| b > 0.0);
                            t.current_camelot = req
                                .dj_analysis
                                .as_ref()
                                .map(|a| a.camelot.clone())
                                .filter(|s| !s.is_empty());
                            true
                        }
                    };
                    if !accepted {
                        continue;
                    }
                    active = None;
                    dj_proc = None;
                    dj_b_start_frame = 0;
                    active_neural = None;
                    pending_neural = None;
                    pending_gapless = None;
                    manual_mix_now = false;
                    mix_out_buf.clear();
                    mix_out_offset = 0;
                    speed_pitch.reset();
                    // If this exact track was already preloaded for gapless, grab it instantly!
                    // If `noctune-preload` is currently halfway through opening this exact track,
                    // adopt it cleanly instead of discarding GVS warmup + probing already done!
                    let opened = if let Some(mut d) = preloaded.take_if(|p| {
                        p.req.track_id == req.track_id && p.req.media.same_source(&req.media)
                    }) {
                        preload_gen.fetch_add(1, Ordering::AcqRel);
                        preload_inflight = None;
                        if d.req.dj_analysis.is_none() {
                            d.req.dj_analysis = req.dj_analysis.clone();
                        }
                        Ok(d)
                    } else if preload_inflight.as_ref().is_some_and(|(id, media)| {
                        id == &req.track_id && media.same_source(&req.media)
                    }) {
                        let expected_preload_gen = preload_gen.load(Ordering::Acquire);
                        let mut adopted = None;
                        loop {
                            if latest_load_gen.load(Ordering::Acquire) != load_gen {
                                break;
                            }
                            loop {
                                match cmd_rx.try_recv() {
                                    Ok(DecoderCommand {
                                        cmd: AudioCommand::Shutdown,
                                        ..
                                    })
                                    | Err(TryRecvError::Disconnected) => {
                                        preload_gen.fetch_add(1, Ordering::AcqRel);
                                        shared.stopped.store(true, Ordering::Release);
                                        shared.playing.store(false, Ordering::Release);
                                        shared.wake_sink();
                                        return;
                                    }
                                    Ok(c) => pending_cmds.push_back(c),
                                    Err(TryRecvError::Empty) => break,
                                }
                            }
                            if latest_load_gen.load(Ordering::Acquire) != load_gen {
                                break;
                            }
                            match preload_rx.recv_timeout(Duration::from_millis(25)) {
                                Ok((req_gen, dec_opt)) => {
                                    if req_gen == expected_preload_gen {
                                        preload_inflight = None;
                                        if let Some(mut d) = dec_opt
                                            && d.req.track_id == req.track_id
                                            && d.req.media.same_source(&req.media)
                                        {
                                            if d.req.dj_analysis.is_none() {
                                                d.req.dj_analysis = req.dj_analysis.clone();
                                            }
                                            adopted = Some(d);
                                        }
                                        break;
                                    }
                                }
                                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                                Err(mpsc::RecvTimeoutError::Disconnected) => {
                                    preload_inflight = None;
                                    break;
                                }
                            }
                        }
                        preload_gen.fetch_add(1, Ordering::AcqRel);
                        if latest_load_gen.load(Ordering::Acquire) != load_gen {
                            continue;
                        }
                        if let Some(d) = adopted {
                            Ok(d)
                        } else {
                            preloaded = None;
                            active_stream_stalled.store(false, Ordering::Release);
                            let cancel = OpenCancelToken::new(latest_load_gen.clone(), load_gen);
                            ActiveDecoder::open_with_stall_and_cancel(
                                req.clone(),
                                Some(active_stream_stalled.clone()),
                                Some(&cancel),
                            )
                        }
                    } else {
                        preload_gen.fetch_add(1, Ordering::AcqRel);
                        preload_inflight = None;
                        preloaded = None;
                        active_stream_stalled.store(false, Ordering::Release);
                        let cancel = OpenCancelToken::new(latest_load_gen.clone(), load_gen);
                        ActiveDecoder::open_with_stall_and_cancel(
                            req.clone(),
                            Some(active_stream_stalled.clone()),
                            Some(&cancel),
                        )
                    };

                    commit_opened_load_track_with_intent(
                        load_gen,
                        &req,
                        opened,
                        &latest_load_gen,
                        &has_active_track,
                        &pos_seq,
                        &base_pos_frames,
                        &prod,
                        &shared,
                        &telemetry,
                        &mut flush_ring,
                        &mut pushed_source_frames,
                        &mut active,
                        pending_play_intent.as_deref(),
                    );
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::ClearPreload,
                    ..
                }) => {
                    preload_gen.fetch_add(1, Ordering::AcqRel);
                    preload_inflight = None;
                    if dj_proc.is_none() && active_neural.is_none() {
                        preloaded = None;
                        pending_neural = None;
                        let mut t = telemetry.lock();
                        t.next_bpm = None;
                        t.next_camelot = None;
                    }
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::PreloadNext(req),
                    ..
                }) => {
                    let already_ready = preloaded.as_ref().is_some_and(|p| {
                        p.req.track_id == req.track_id && p.req.media.same_source(&req.media)
                    });
                    let already_inflight = preload_inflight.as_ref().is_some_and(|(id, media)| {
                        id == &req.track_id && media.same_source(&req.media)
                    });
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
                        let my_gen = preload_gen.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
                        preload_inflight = Some((req.track_id.clone(), req.media.clone()));
                        let tx = preload_tx.clone();
                        let cancel = OpenCancelToken::new(preload_gen.clone(), my_gen);
                        // Open stream + Symphonia probe off the decoder thread so playback NEVER stutters!
                        let spawn_res = std::thread::Builder::new()
                            .name("noctune-preload".into())
                            .spawn(move || {
                                match ActiveDecoder::open_with_stall_and_cancel(
                                    req,
                                    None,
                                    Some(&cancel),
                                ) {
                                    Ok(dec) => {
                                        let _ = tx.send((my_gen, Some(dec)));
                                    }
                                    Err(e) => {
                                        tracing::warn!("Gapless preload skipped: {e:#}");
                                        let _ = tx.send((my_gen, None));
                                    }
                                }
                            });
                        if let Err(e) = spawn_res {
                            tracing::warn!("Failed to spawn preload thread: {e}");
                            preload_inflight = None;
                        }
                    }
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::UpdateTrackDjAnalysis { track_id, analysis },
                    ..
                }) => {
                    let bpm_opt = (analysis.bpm > 0.0).then_some(analysis.bpm);
                    let cam_opt = (!analysis.camelot.is_empty()).then(|| analysis.camelot.clone());
                    if let Some(ref mut dec) = active
                        && dec.req.track_id == track_id {
                            dec.req.dj_analysis = Some(analysis.clone());
                            let mut t = telemetry.lock();
                            t.current_bpm = bpm_opt;
                            t.current_camelot = cam_opt.clone();
                        }
                    if let Some(ref mut pdec) = preloaded
                        && pdec.req.track_id == track_id {
                            pdec.req.dj_analysis = Some(analysis);
                            let mut t = telemetry.lock();
                            t.next_bpm = bpm_opt;
                            t.next_camelot = cam_opt;
                        }
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::SetPreRenderedTransition(tr),
                    ..
                }) => {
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
                Ok(DecoderCommand {
                    cmd: AudioCommand::SetDjConfig(cfg),
                    ..
                }) => {
                    dj_cfg = cfg;
                    if !dj_cfg.enabled && (dj_proc.is_some() || active_neural.is_some()) {
                        dj_proc = None;
                        dj_b_start_frame = 0;
                        active_neural = None;
                        pending_neural = None;
                        manual_mix_now = false;
                        let mut t = telemetry.lock();
                        t.dj_mixing = false;
                        t.dj_mix_progress = 0.0;
                        t.dj_active_fx.clear();
                        t.dj_next_track_id = None;
                    }
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::TriggerDjMixNow,
                    ..
                }) => {
                    if active.is_some()
                        && preloaded.is_some()
                        && dj_proc.is_none()
                        && active_neural.is_none()
                    {
                        manual_mix_now = true;
                    }
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::SeekSecs(secs),
                    ..
                }) => {
                    let seq_before = pending_seek_seq.load(Ordering::Acquire);
                    let safe_secs = if secs.is_finite() { secs.max(0.0) } else { 0.0 };
                    let had_dj = dj_proc.take().is_some() || active_neural.take().is_some();
                    dj_b_start_frame = 0;
                    if had_dj {
                        manual_mix_now = false;
                        let mut t = telemetry.lock();
                        t.dj_mixing = false;
                        t.dj_mix_progress = 0.0;
                        t.dj_active_fx.clear();
                        t.dj_next_track_id = None;
                    }
                    if pending_neural
                        .as_ref()
                        .is_some_and(|tr| safe_secs >= tr.trigger_at_secs - 0.25)
                    {
                        pending_neural = None;
                    }
                    if let Some(pg) = pending_gapless.take() {
                        commit_pending_gapless(
                            pg,
                            &pos_seq,
                            &base_pos_frames,
                            &shared.played_frames,
                            &mut pushed_source_frames,
                            &telemetry,
                        );
                    }
                    mix_out_buf.clear();
                    mix_out_offset = 0;
                    speed_pitch.reset();
                    if let Some(ref mut dec) = active {
                        match dec.seek(safe_secs) {
                            Ok(frame_pos) => {
                                request_ring_flush(&prod, &shared, &mut flush_ring);
                                reset_position_seqlock(&pos_seq, &base_pos_frames, &shared.played_frames, frame_pos);
                                pushed_source_frames = 0;
                                let landed_secs = frame_pos as f64 / OUTPUT_SAMPLE_RATE as f64;
                                if pending_neural
                                    .as_ref()
                                    .is_some_and(|tr| landed_secs >= tr.trigger_at_secs - 0.25)
                                {
                                    pending_neural = None;
                                }
                                let mut t = telemetry.lock();
                                t.dj_mixing = false;
                                t.dj_mix_progress = 0.0;
                                t.dj_active_fx.clear();
                                t.dj_next_track_id = None;
                            }
                            Err(e) => tracing::warn!("Seek failed: {e:#}"),
                        }
                    }
                    if pending_seek_seq.load(Ordering::Acquire) == seq_before {
                        pending_seek_frames.store(NO_PENDING_SEEK, Ordering::Release);
                    }
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::Stop,
                    ..
                }) => {
                    shared.stopped.store(true, Ordering::Release);
                    shared.playing.store(false, Ordering::Release);
                    request_ring_flush(&prod, &shared, &mut flush_ring);
                    shared.wake_sink();
                    preload_gen.fetch_add(1, Ordering::AcqRel);
                    preload_inflight = None;
                    dj_proc = None;
                    dj_b_start_frame = 0;
                    active_neural = None;
                    pending_neural = None;
                    pending_gapless = None;
                    active = None;
                    preloaded = None;
                    has_active_track.store(false, Ordering::Release);
                    pending_seek_frames.store(NO_PENDING_SEEK, Ordering::Release);
                    mix_out_buf.clear();
                    mix_out_offset = 0;
                    speed_pitch.reset();
                    reset_position_seqlock(&pos_seq, &base_pos_frames, &shared.played_frames, 0);
                    pushed_source_frames = 0;
                    if mix_out_buf.capacity() > 65536 {
                        mix_out_buf = Vec::with_capacity(8192);
                    }
                    if scaled_buf.capacity() > 65536 {
                        scaled_buf = Vec::with_capacity(8192);
                    }
                    let mut t = telemetry.lock();
                    t.track_id = None;
                    t.stream_quality = None;
                    t.is_playing = false;
                    t.is_buffering = false;
                    t.last_error_http_status = None;
                    t.dj_mixing = false;
                    t.dj_mix_progress = 0.0;
                    t.dj_active_fx.clear();
                    t.dj_next_track_id = None;
                    t.current_bpm = None;
                    t.current_camelot = None;
                    t.next_bpm = None;
                    t.next_camelot = None;
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::SetNormalization(en),
                    ..
                }) => {
                    norm_enabled = en;
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::SetCrossfadeSecs(s),
                    ..
                }) => {
                    crossfade_secs = s.clamp(0.0, 14.0);
                }
                Ok(DecoderCommand {
                    cmd:
                        AudioCommand::SetSpeedPitch {
                            speed,
                            pitch_semitones,
                        },
                    ..
                }) => {
                    let prev_s = speed_pitch.speed();
                    let prev_p = speed_pitch.pitch_semitones();
                    speed_pitch.set_params(speed, pitch_semitones);
                    let new_s = speed_pitch.speed();
                    let new_p = speed_pitch.pitch_semitones();
                    shared.speed_bits.store(new_s.to_bits(), Ordering::Relaxed);
                    let changed = (new_s - prev_s).abs() > 0.005 || (new_p - prev_p).abs() > 0.02;
                    if changed && dj_proc.is_none() && active_neural.is_none()
                        && let Some(ref mut dec) = active {
                            let cur_frames = read_consistent_frames(
                                &pos_seq,
                                &base_pos_frames,
                                &shared.played_frames,
                            );
                            let cur_secs = cur_frames as f64 / OUTPUT_SAMPLE_RATE as f64;
                            if let Ok(frame_pos) = dec.seek(cur_secs) {
                                mix_out_buf.clear();
                                mix_out_offset = 0;
                                request_ring_flush(&prod, &shared, &mut flush_ring);
                                reset_position_seqlock(
                                    &pos_seq,
                                    &base_pos_frames,
                                    &shared.played_frames,
                                    frame_pos,
                                );
                                pushed_source_frames = 0;
                            }
                        }
                    let mut t = telemetry.lock();
                    t.speed = new_s;
                    t.pitch_semitones = new_p;
                }
                Ok(DecoderCommand {
                    cmd: AudioCommand::SetPlaying(p),
                    ..
                }) => {
                    if p && shared.flush_requested.load(Ordering::Acquire) {
                        flush_ring = true;
                    }
                }
                Ok(DecoderCommand {
                    cmd:
                        AudioCommand::SetVolume(_)
                        | AudioCommand::SetMuted(_)
                        | AudioCommand::SetEq(_),
                    ..
                }) => {}
                Err(TryRecvError::Empty) => break,
            }
        }

        // Park at 0 Hz when idle or paused with ringbuf full / at EOF (zero 4ms/25ms spin!).
        if active.is_none() && shared.playing.load(Ordering::Acquire) {
            shared.playing.store(false, Ordering::Release);
            telemetry.lock().is_playing = false;
        }
        let is_playing = shared.playing.load(Ordering::Acquire);
        let ring_full = prod.vacant_len() < 2048;
        let at_eof = active.as_ref().is_some_and(|d| d.eof);
        let has_pending_mix = mix_out_offset < mix_out_buf.len();
        let should_park = active.is_none()
            || (!is_playing
                && !flush_ring
                && !manual_mix_now
                && (ring_full || (at_eof && !speed_pitch.has_pending() && !has_pending_mix)));
        if should_park {
            if active.is_none() {
                mix_out_buf.clear();
                mix_out_offset = 0;
                if mix_out_buf.capacity() > 65536 {
                    mix_out_buf = Vec::with_capacity(8192);
                }
                if scaled_buf.capacity() > 65536 {
                    scaled_buf = Vec::with_capacity(8192);
                }
                #[cfg(feature = "lite")]
                crate::trim_process_heap();
            }
            if preload_inflight.is_some() {
                match cmd_rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(c) => pending_cmds.push_back(c),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        preload_gen.fetch_add(1, Ordering::AcqRel);
                        shared.playing.store(false, Ordering::Release);
                        shared.wake_sink();
                        return;
                    }
                }
            } else {
                match cmd_rx.recv() {
                    Ok(c) => pending_cmds.push_back(c),
                    Err(_) => {
                        preload_gen.fetch_add(1, Ordering::AcqRel);
                        shared.playing.store(false, Ordering::Release);
                        shared.wake_sink();
                        return;
                    }
                }
            }
            continue;
        }

        if flush_ring {
            // Wait for the real-time audio sink to consume the flush flag while active so
            // fresh samples are never discarded by a delayed flush across large buffers.
            if shared.stream_playing.load(Ordering::Acquire) {
                for _ in 0..40 {
                    if !shared.flush_requested.load(Ordering::Acquire)
                        || !shared.stream_playing.load(Ordering::Acquire)
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            if shared.flush_requested.load(Ordering::Acquire) {
                let _flush_guard = shared.flush_sync.lock();
                if shared.flush_requested.swap(false, Ordering::AcqRel) {
                    let stale = prod.occupied_len();
                    shared.skip_stale_samples.store(stale, Ordering::Release);
                }
            }
            flush_ring = false;
        }

        // Drain any residual DJ/Neural mixed output non-blockingly so commands stay responsive
        // and pausing never drops unpushed blended frames.
        if mix_out_offset < mix_out_buf.len()
            && !flush_pending_mix_out(
                &mut prod,
                &mut mix_out_buf,
                &mut mix_out_offset,
                &mut scaled_buf,
                &mut speed_pitch,
            )
        {
            std::thread::sleep(Duration::from_millis(3));
            continue;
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
                        && dec.req.track_id != next_dec.req.track_id
                        && !tr.pcm_48k.is_empty()
                        && (dec.decoded_secs() >= tr.trigger_at_secs
                            || (manual_mix_now && (dec.decoded_secs() - tr.trigger_at_secs).abs() <= 3.0))
                },
            );
            if neural_ready && let Some(mut tr) = pending_neural.take() {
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
                    exit_blend_frames: (OUTPUT_SAMPLE_RATE as usize) * 60 / 1000, // 60ms needle for exact exit lock!
                });
                let mut t = telemetry.lock();
                t.dj_mixing = true;
                t.dj_mix_progress = 0.0;
                t.dj_active_fx = fx_name;
                t.dj_next_track_id = Some(next_tid);
            }
        }

        // 2. Fallback: engage Dual-Deck DSP Club AI DJ / Crossfade transition if neural isn't armed.
        // Never self-mix a track into itself (e.g. Repeat One) — let it gapless-loop cleanly.
        if active_neural.is_none()
            && dj_proc.is_none()
            && (dj_cfg.enabled || crossfade_secs > 0.5 || manual_mix_now)
            && let Some(ref mut next_dec) = preloaded
            && (dec.req.track_id != next_dec.req.track_id || manual_mix_now) {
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
                        && tr.from_track_id != tr.to_track_id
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
                                let max_trigger = (dur_a - 4.0).max(6.0);
                                if dur_a < 36.0 {
                                    let fallback = (dur_a * 0.45).clamp(6.0, max_trigger);
                                    if let Some(ref a) = dec.req.dj_analysis
                                        && a.mid_exit_secs.is_finite()
                                    {
                                        a.mid_exit_secs.clamp(6.0, max_trigger)
                                    } else {
                                        fallback
                                    }
                                } else if let Some(ref a) = dec.req.dj_analysis
                                    && a.mid_exit_secs.is_finite()
                                {
                                    let hi = (dur_a - 8.0).max(28.0);
                                    a.mid_exit_secs.clamp(28.0, hi)
                                } else {
                                    (dur_a * 0.45).clamp(36.0, 62.0).min((dur_a - 8.0).max(20.0))
                                }
                            }
                            DjSetMode::FullTrack => {
                                if let Some(ref a) = dec.req.dj_analysis
                                    && a.outro_cue_secs.is_finite()
                                {
                                    let lo = (dur_a - t_secs as f64 - 6.0).max(8.0);
                                    let hi = (dur_a - 3.5).max(lo);
                                    a.outro_cue_secs.clamp(lo, hi)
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
                    if use_dj
                        && let Some(ref b) = next_dec.req.dj_analysis
                        && b.intro_cue_secs > 0.15
                        && b.intro_cue_secs < 6.0
                    {
                        let _ = next_dec.seek(b.intro_cue_secs);
                    }
                    let unconsumed_b =
                        (next_dec.pending_out.len().saturating_sub(next_dec.pending_offset) / 2)
                            as u64;
                    dj_b_start_frame = next_dec.decoded_frames.saturating_sub(unconsumed_b);

                    let fx_name = proc.fx_label.to_string();
                    let next_tid = next_dec.req.track_id.clone();
                    dj_proc = Some(proc);
                    // Only surface the "⚡ AI DJ" HUD banner when AI DJ is actually enabled;
                    // plain crossfade blends smoothly without claiming to be AI DJ.
                    if use_dj {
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

            if speed_pitch.has_pending() {
                speed_pitch.drain_to_ringbuf(&mut prod);
                if speed_pitch.has_pending() {
                    std::thread::sleep(Duration::from_millis(3));
                    continue;
                }
            }

            if np.offset < main_end {
                let chunk_end = (np.offset + 2048).min(main_end);
                let pushed = push_pcm_chunk(
                    &mut prod,
                    &np.transition.pcm_48k[np.offset..chunk_end],
                    1.0,
                    &mut scaled_buf,
                    &mut speed_pitch,
                );
                np.offset += pushed;
                telemetry.lock().dj_mix_progress =
                    (np.offset as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                continue;
            }

            // Reached the final 60ms exit needle — run sample-accurate cross-correlation against
            // Deck B (~420ms window around `resume_b_at_secs`) so exit has 0.00ms beat jump & 0.00 dB jump!
            let Some(finished_np) = active_neural.take() else {
                continue;
            };
            let tail_slice = &finished_np.transition.pcm_48k[finished_np.offset..];

            if let Some(mut next_dec) = preloaded.take() {
                let gain_b = track_norm_gain(&next_dec.req, norm_enabled);
                let tail_frames = tail_slice.len() / 2;
                let search_frames = (((OUTPUT_SAMPLE_RATE as usize) * 440) / 1000).max(tail_frames + 1024);
                let search_samples = search_frames * 2;

                let mut raw_b_window = Vec::with_capacity(search_samples);
                let mut next_dec_err: Option<anyhow::Error> = None;
                while raw_b_window.len() < search_samples && !next_dec.eof {
                    if next_dec.pending_offset < next_dec.pending_out.len() {
                        let avail = next_dec.pending_out.len() - next_dec.pending_offset;
                        let take = avail.min(search_samples - raw_b_window.len());
                        raw_b_window.extend_from_slice(
                            &next_dec.pending_out
                                [next_dec.pending_offset..next_dec.pending_offset + take],
                        );
                        next_dec.pending_offset += take;
                    } else {
                        match next_dec.decode_next_packet() {
                            Ok(true) => continue,
                            Ok(false) => break,
                            Err(e) => {
                                tracing::error!(
                                    "Deck B decode error during Neural DJ exit for {}: {e:#}",
                                    next_dec.req.track_id
                                );
                                next_dec_err = Some(e);
                                break;
                            }
                        }
                    }
                }
                if let Some(err) = next_dec_err {
                    let mut t = telemetry.lock();
                    t.dj_mixing = false;
                    t.dj_mix_progress = 0.0;
                    t.dj_active_fx.clear();
                    t.dj_next_track_id = None;
                    t.next_bpm = None;
                    t.next_camelot = None;
                    t.last_error = Some(format!("Ошибка декодирования: {err:#}"));
                    t.last_error_http_status = extract_http_fatal_status(&err);
                    continue;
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
                mix_out_offset = 0;
                let _ = flush_pending_mix_out(
                    &mut prod,
                    &mut mix_out_buf,
                    &mut mix_out_offset,
                    &mut scaled_buf,
                    &mut speed_pitch,
                );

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
                let speed = speed_pitch.speed() as f64;
                let unpushed_mix_frames =
                    ((mix_out_buf.len().saturating_sub(mix_out_offset) / 2) as f64 * speed) as u64;
                let buffered_frames = (((prod.occupied_len() / 2) as f64 * speed) as u64)
                    .saturating_add(unpushed_mix_frames);
                let unconsumed_b_frames =
                    (next_dec.pending_out.len().saturating_sub(next_dec.pending_offset) / 2) as u64;
                let next_emitted_frames = next_dec
                    .decoded_frames
                    .saturating_sub(unconsumed_b_frames);
                let blended_b_frames = b_avail_frames
                    .saturating_sub(matched_lag)
                    .min(tail_frames) as u64;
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
                let next_q = next_dec.stream_quality.clone();
                active = Some(next_dec);

                if blended_b_frames >= buffered_frames {
                    let cur_deck_b_pos = next_emitted_frames.saturating_sub(buffered_frames);
                    reset_position_seqlock(
                        &pos_seq,
                        &base_pos_frames,
                        &shared.played_frames,
                        cur_deck_b_pos,
                    );
                    pushed_source_frames = buffered_frames;
                    let mut t = telemetry.lock();
                    t.track_id = Some(next_id.clone());
                    t.stream_quality = next_q;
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
                    if let Some(prev_pg) = pending_gapless.take() {
                        commit_pending_gapless(
                            prev_pg,
                            &pos_seq,
                            &base_pos_frames,
                            &shared.played_frames,
                            &mut pushed_source_frames,
                            &telemetry,
                        );
                    }
                    let cur_played = shared.played_frames.load(Ordering::Acquire);
                    let delay_frames = buffered_frames - blended_b_frames;
                    let handoff_at_played = cur_played.saturating_add(delay_frames);
                    let handoff_base_frames = next_emitted_frames.saturating_sub(blended_b_frames);
                    pushed_source_frames = cur_played.saturating_add(buffered_frames);
                    pending_gapless = Some(PendingGaplessSwitch {
                        handoff_at_played,
                        handoff_base_frames,
                        next_id,
                        next_dur,
                        next_q,
                        cur_bpm,
                        cur_cam,
                    });
                    telemetry.lock().dj_mix_progress = 1.0;
                }
            } else {
                let mut t = telemetry.lock();
                t.dj_mixing = false;
                t.dj_mix_progress = 0.0;
                t.dj_active_fx.clear();
                t.dj_next_track_id = None;
            }
            continue;
        }

        // ── Dual-Deck Active DSP Fallback Transition Mixing Path ──
        if let Some(ref mut proc) = dj_proc {
            let mut promote_next = false;
            let mut abort_broken_next = false;
            let mut broken_next_err: Option<anyhow::Error> = None;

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
                            Ok(false) => break,
                            Err(e) => {
                                tracing::error!(
                                    "Deck B decode error during DJ transition for {}: {e:#}",
                                    next_dec.req.track_id
                                );
                                abort_broken_next = true;
                                broken_next_err = Some(e);
                                break;
                            }
                        }
                    }
                }

                if !abort_broken_next {
                    // Ensure Deck A has samples to mix
                    if dec.pending_offset >= dec.pending_out.len()
                        && !dec.eof
                        && let Err(e) = dec.decode_next_packet()
                    {
                        tracing::error!(
                            "Deck A decode error during DJ transition for {}: {e:#}",
                            dec.req.track_id
                        );
                        promote_next = true;
                    }

                    if !promote_next
                        && dec.pending_offset < dec.pending_out.len()
                        && proc.deck_b_available_frames() > 0
                    {
                        mix_out_buf.clear();
                        let consumed_frames =
                            proc.mix_frames(&dec.pending_out[dec.pending_offset..], &mut mix_out_buf);
                        dec.pending_offset += consumed_frames * 2;
                        mix_out_offset = 0;
                        let _ = flush_pending_mix_out(
                            &mut prod,
                            &mut mix_out_buf,
                            &mut mix_out_offset,
                            &mut scaled_buf,
                            &mut speed_pitch,
                        );
                        telemetry.lock().dj_mix_progress = proc.progress();
                    } else {
                        promote_next = true;
                    }

                    if proc.is_done() || dec.eof {
                        promote_next = true;
                    }
                }
            } else {
                // Preloaded disappeared unexpectedly
                dj_proc = None;
                dj_b_start_frame = 0;
                let mut t = telemetry.lock();
                t.dj_mixing = false;
                t.dj_mix_progress = 0.0;
                t.dj_active_fx.clear();
                t.dj_next_track_id = None;
            }

            if abort_broken_next {
                dj_proc = None;
                dj_b_start_frame = 0;
                preloaded = None;
                let mut t = telemetry.lock();
                t.dj_mixing = false;
                t.dj_mix_progress = 0.0;
                t.dj_active_fx.clear();
                t.dj_next_track_id = None;
                t.next_bpm = None;
                t.next_camelot = None;
                if let Some(err) = broken_next_err {
                    t.last_error = Some(format!("Ошибка декодирования: {err:#}"));
                    t.last_error_http_status = extract_http_fatal_status(&err);
                }
                continue;
            }

            if promote_next {
                let b_start_frame = dj_b_start_frame;
                dj_b_start_frame = 0;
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
                    let speed = speed_pitch.speed() as f64;
                    let unpushed_mix_frames =
                        ((mix_out_buf.len().saturating_sub(mix_out_offset) / 2) as f64 * speed)
                            as u64;
                    let buffered_frames = (((prod.occupied_len() / 2) as f64 * speed) as u64)
                        .saturating_add(unpushed_mix_frames);
                    let unconsumed_b_frames = (next_dec
                        .pending_out
                        .len()
                        .saturating_sub(next_dec.pending_offset)
                        / 2) as u64;
                    let next_emitted_frames = next_dec
                        .decoded_frames
                        .saturating_sub(unconsumed_b_frames);
                    let emitted_since_b_start =
                        next_emitted_frames.saturating_sub(b_start_frame);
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
                    let next_q = next_dec.stream_quality.clone();
                    active = Some(next_dec);

                    if emitted_since_b_start >= buffered_frames {
                        let cur_deck_b_pos = next_emitted_frames.saturating_sub(buffered_frames);
                        reset_position_seqlock(
                            &pos_seq,
                            &base_pos_frames,
                            &shared.played_frames,
                            cur_deck_b_pos,
                        );
                        pushed_source_frames = buffered_frames;
                        let mut t = telemetry.lock();
                        t.track_id = Some(next_id.clone());
                        t.stream_quality = next_q;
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
                        if let Some(prev_pg) = pending_gapless.take() {
                            commit_pending_gapless(
                                prev_pg,
                                &pos_seq,
                                &base_pos_frames,
                                &shared.played_frames,
                                &mut pushed_source_frames,
                                &telemetry,
                            );
                        }
                        let cur_played = shared.played_frames.load(Ordering::Acquire);
                        let delay_frames = buffered_frames - emitted_since_b_start;
                        let handoff_at_played = cur_played.saturating_add(delay_frames);
                        pushed_source_frames = cur_played.saturating_add(buffered_frames);
                        pending_gapless = Some(PendingGaplessSwitch {
                            handoff_at_played,
                            handoff_base_frames: b_start_frame,
                            next_id,
                            next_dur,
                            next_q,
                            cur_bpm,
                            cur_cam,
                        });
                        telemetry.lock().dj_mix_progress = 1.0;
                    }
                }
            }
            continue;
        }

        // Push pending samples first (single-deck normal path — per-sample R128 loudness applied!)
        if speed_pitch.has_pending() {
            speed_pitch.drain_to_ringbuf(&mut prod);
            if speed_pitch.has_pending() {
                std::thread::sleep(Duration::from_millis(3));
                continue;
            }
        }
        let gain_a = track_norm_gain(&dec.req, norm_enabled);
        if dec.pending_offset < dec.pending_out.len() {
            let slice = &dec.pending_out[dec.pending_offset..];
            let pushed = push_pcm_chunk(&mut prod, slice, gain_a, &mut scaled_buf, &mut speed_pitch);
            dec.pending_offset += pushed;
            pushed_source_frames = pushed_source_frames.saturating_add((pushed / 2) as u64);
            if dec.pending_offset < dec.pending_out.len() {
                if pushed == 0 || speed_pitch.has_pending() {
                    std::thread::sleep(Duration::from_millis(3));
                }
                continue;
            }
        }

        match dec.decode_next_packet() {
            Ok(true) => {
                let slice = &dec.pending_out[dec.pending_offset..];
                let pushed =
                    push_pcm_chunk(&mut prod, slice, gain_a, &mut scaled_buf, &mut speed_pitch);
                dec.pending_offset += pushed;
                pushed_source_frames = pushed_source_frames.saturating_add((pushed / 2) as u64);
            }
            Ok(false) => {
                // End of current track!
                // Drain any pending speed-pitch buffer first, and wait until the ringbuf has
                // <= 250 ms of the outgoing track left before promoting Track B (so seeking near
                // the end of Track A still targets Track A, while keeping gapless 100% seamless!).
                if preloaded.is_some() {
                    if speed_pitch.has_pending() {
                        speed_pitch.drain_to_ringbuf(&mut prod);
                        std::thread::sleep(Duration::from_millis(3));
                        continue;
                    }
                    if !shared.playing.load(Ordering::Acquire) {
                        continue;
                    }
                    if prod.occupied_len() > (OUTPUT_SAMPLE_RATE as usize / 4) * 2 {
                        std::thread::sleep(Duration::from_millis(8));
                        continue;
                    }
                }
                if let Some(next_dec) = preloaded.take() {
                    if let Some(prev_pg) = pending_gapless.take() {
                        commit_pending_gapless(
                            prev_pg,
                            &pos_seq,
                            &base_pos_frames,
                            &shared.played_frames,
                            &mut pushed_source_frames,
                            &telemetry,
                        );
                    }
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
                    let next_q = next_dec.stream_quality.clone();
                    let handoff_at_played = pushed_source_frames;
                    active = Some(next_dec);
                    pending_gapless = Some(PendingGaplessSwitch {
                        handoff_at_played,
                        handoff_base_frames: 0,
                        next_id,
                        next_dur,
                        next_q,
                        cur_bpm,
                        cur_cam,
                    });
                } else {
                    if speed_pitch.has_pending() {
                        speed_pitch.drain_to_ringbuf(&mut prod);
                        std::thread::sleep(Duration::from_millis(3));
                        continue;
                    }
                    // Do not finish a track while paused; park at 0 Hz on the next iteration.
                    if !shared.playing.load(Ordering::Acquire) {
                        continue;
                    }
                    // Wait for ringbuf to finish playing out remaining buffered samples
                    if prod.occupied_len() > 256 {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    active = None;
                    preloaded = None;
                    pending_gapless = None;
                    active_neural = None;
                    pending_neural = None;
                    dj_proc = None;
                    dj_b_start_frame = 0;
                    preload_gen.fetch_add(1, Ordering::AcqRel);
                    preload_inflight = None;
                    has_active_track.store(false, Ordering::Release);
                    active_stream_stalled.store(false, Ordering::Release);
                    shared.stopped.store(true, Ordering::Release);
                    // Keep AVAudioSession alive across track EOF while PlayerCore resolves the next track.
                    // PlayerCore clears this via AudioCommand::Stop / SetPlaying(false) if playback ends.
                    shared.keep_session_alive.store(true, Ordering::Release);
                    shared.playing.store(false, Ordering::Release);
                    shared.wake_sink();
                    let mut t = telemetry.lock();
                    t.track_id = None;
                    t.stream_quality = None;
                    t.is_playing = false;
                    t.is_buffering = false;
                    t.dj_mixing = false;
                    t.dj_mix_progress = 0.0;
                    t.dj_active_fx.clear();
                    t.dj_next_track_id = None;
                    t.current_bpm = None;
                    t.current_camelot = None;
                    t.next_bpm = None;
                    t.next_camelot = None;
                    t.last_error_http_status = None;
                    t.last_finished_was_error = false;
                    t.finished_counter = t.finished_counter.wrapping_add(1);
                }
            }
            Err(e) => {
                tracing::error!("Audio decode error: {e:#}");
                active = None;
                preloaded = None;
                pending_gapless = None;
                active_neural = None;
                pending_neural = None;
                dj_proc = None;
                dj_b_start_frame = 0;
                mix_out_buf.clear();
                mix_out_offset = 0;
                speed_pitch.reset();
                preload_gen.fetch_add(1, Ordering::AcqRel);
                preload_inflight = None;
                has_active_track.store(false, Ordering::Release);
                active_stream_stalled.store(false, Ordering::Release);
                shared.stopped.store(true, Ordering::Release);
                // Keep AVAudioSession alive so PlayerCore can recover or advance in background.
                shared.keep_session_alive.store(true, Ordering::Release);
                shared.playing.store(false, Ordering::Release);
                shared.wake_sink();
                let mut t = telemetry.lock();
                t.track_id = None;
                t.stream_quality = None;
                t.is_playing = false;
                t.is_buffering = false;
                t.dj_mixing = false;
                t.dj_mix_progress = 0.0;
                t.dj_active_fx.clear();
                t.dj_next_track_id = None;
                t.current_bpm = None;
                t.current_camelot = None;
                t.next_bpm = None;
                t.next_camelot = None;
                t.last_error = Some(format!("Ошибка воспроизведения: {e:#}"));
                t.last_error_http_status = extract_http_fatal_status(&e);
                t.last_finished_was_error = true;
                t.finished_counter = t.finished_counter.wrapping_add(1);
            }
        }
    }
}

fn push_pcm_chunk(
    prod: &mut ringbuf::HeapProd<f32>,
    slice: &[f32],
    gain: f32,
    scaled_buf: &mut Vec<f32>,
    speed_pitch: &mut SpeedPitchProcessor,
) -> usize {
    if speed_pitch.has_pending() {
        speed_pitch.drain_to_ringbuf(prod);
        if speed_pitch.has_pending() {
            return 0;
        }
    }
    if speed_pitch.is_bypass() {
        return push_scaled(prod, slice, gain, scaled_buf);
    }
    // Cap each stretch block to 1024 stereo frames (2048 samples) for low latency & bounded memory
    let n = slice.len().min(2048) & !1;
    if n == 0 {
        return 0;
    }
    if (gain - 1.0).abs() < 1e-4 {
        speed_pitch.process_interleaved(&slice[..n]);
    } else {
        scaled_buf.clear();
        scaled_buf.reserve(n);
        for &s in &slice[..n] {
            scaled_buf.push(s * gain);
        }
        speed_pitch.process_interleaved(scaled_buf);
    }
    speed_pitch.drain_to_ringbuf(prod);
    n
}

/// Push as much of `mix_out_buf[mix_out_offset..]` (and any pending `speed_pitch` output)
/// into `prod` as currently fits without blocking or dropping frames.
/// Returns `true` when both `mix_out_buf` and `speed_pitch` are fully drained.
fn flush_pending_mix_out(
    prod: &mut ringbuf::HeapProd<f32>,
    mix_out_buf: &mut Vec<f32>,
    mix_out_offset: &mut usize,
    scaled_buf: &mut Vec<f32>,
    speed_pitch: &mut SpeedPitchProcessor,
) -> bool {
    if speed_pitch.has_pending() {
        speed_pitch.drain_to_ringbuf(prod);
        if speed_pitch.has_pending() {
            return false;
        }
    }
    while *mix_out_offset < mix_out_buf.len() {
        let consumed = push_pcm_chunk(
            prod,
            &mix_out_buf[*mix_out_offset..],
            1.0,
            scaled_buf,
            speed_pitch,
        );
        *mix_out_offset += consumed;
        if speed_pitch.has_pending() {
            speed_pitch.drain_to_ringbuf(prod);
        }
        if consumed == 0 || speed_pitch.has_pending() {
            return false;
        }
    }
    mix_out_buf.clear();
    *mix_out_offset = 0;
    true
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

#[cfg(test)]
mod tests {
    #[cfg(feature = "stretch")]
    use super::SpeedPitchProcessor;
    use super::{format_stream_quality, AudioTelemetry};
    use crate::dsp::OUTPUT_SAMPLE_RATE;
    use std::f32::consts::PI;

    #[test]
    fn repeated_expired_youtube_opens_produce_distinct_events() {
        use ringbuf::traits::Split;
        use std::sync::atomic::{AtomicBool, AtomicU64};
        let (prod, _consumer) = ringbuf::HeapRb::<f32>::new(64).split();
        let telemetry = parking_lot::Mutex::new(AudioTelemetry::default());
        let mut req = super::PlayTrackRequest {
            track_id: "yt:test".into(),
            media: super::TrackMediaInput::YtStreamUrl {
                url: String::new(), head_url: None, codec_hint: None,
                proxy_url: None, headers: vec![], content_length: None,
            },
            duration_ms: 90000, r128_lufs: None, r128_peak: None,
            start_playing: true, start_position_secs: 0., dj_analysis: None,
        };
        let shared = crate::sink::OutputShared::new(1.0);
        for (code, playing, expected) in [(403, true, true), (403, true, true),
            (410, true, true), (403, false, false), (404, true, false)] {
            req.start_playing = playing;
            let error = crate::source::HttpFatalStatusError { status: code };
            super::commit_opened_load_track(1, &req, Err(error.into()), &AtomicU64::new(1),
                &AtomicBool::new(false), &AtomicU64::new(0), &AtomicU64::new(0),
                &prod, &shared, &telemetry, &mut false, &mut 0, &mut None);
            assert_eq!(telemetry.lock().expired_yt_open.take().is_some(), expected);
        }
    }

    #[cfg(feature = "stretch")]
    #[test]
    fn test_speed_pitch_processor_slowed_and_nightcore_no_nan() {
        // Default telemetry exposes speed = 1.0, pitch_semitones = 0.0
        let telemetry = AudioTelemetry::default();
        assert_eq!(telemetry.speed, 1.0);
        assert_eq!(telemetry.pitch_semitones, 0.0);

        // Generate 48 kHz interleaved stereo 440 Hz / 554.37 Hz test signal
        let block_frames = 1024usize;
        let make_block = |phase_start: usize| -> Vec<f32> {
            let mut buf = Vec::with_capacity(block_frames * 2);
            for i in 0..block_frames {
                let t = (phase_start + i) as f32 / OUTPUT_SAMPLE_RATE as f32;
                buf.push(0.4 * (2.0 * PI * 440.0 * t).sin());
                buf.push(0.4 * (2.0 * PI * 554.37 * t).sin());
            }
            buf
        };

        // 1. Zero-overhead bypass at default (1.0x, 0.0 st)
        let mut proc = SpeedPitchProcessor::new();
        assert!(proc.is_bypass());
        let b0 = make_block(0);
        assert_eq!(proc.process_interleaved(&b0), b0.as_slice());
        assert!(proc.stretch.is_none(), "bypass must not instantiate Stretch");

        // 2. Slowed preset: 0.85x speed, -2.0 semitones
        proc.set_params(0.85, -2.0);
        assert!(!proc.is_bypass());
        let expected_slowed_frames = ((block_frames as f32) / 0.85).round().max(1.0) as usize;
        let mut slowed_peak = 0.0f32;
        for blk in 0..8 {
            let input = make_block(blk * block_frames);
            let out = proc.process_interleaved(&input);
            assert_eq!(out.len(), expected_slowed_frames * 2);
            for &s in out {
                assert!(s.is_finite(), "Slowed output contained NaN/Inf: {s}");
                slowed_peak = slowed_peak.max(s.abs());
            }
        }
        assert!(
            slowed_peak > 0.05,
            "Slowed output should contain audible signal energy, got peak={slowed_peak}"
        );

        // 3. Reset cleanly and test Nightcore preset: 1.22x speed, +3.0 semitones
        proc.reset();
        proc.set_params(1.22, 3.0);
        assert!(!proc.is_bypass());
        let expected_nc_frames = ((block_frames as f32) / 1.22).round().max(1.0) as usize;
        let mut nc_peak = 0.0f32;
        for blk in 0..8 {
            let input = make_block(blk * block_frames);
            let out = proc.process_interleaved(&input);
            assert_eq!(out.len(), expected_nc_frames * 2);
            for &s in out {
                assert!(s.is_finite(), "Nightcore output contained NaN/Inf: {s}");
                nc_peak = nc_peak.max(s.abs());
            }
        }
        assert!(
            nc_peak > 0.05,
            "Nightcore output should contain audible signal energy, got peak={nc_peak}"
        );

        // 4. Parameter clamping & NaN safety
        proc.set_params(0.1, -12.0);
        assert_eq!(proc.speed(), 0.5);
        assert_eq!(proc.pitch_semitones(), -6.0);
        proc.set_params(5.0, 12.0);
        assert_eq!(proc.speed(), 2.0);
        assert_eq!(proc.pitch_semitones(), 6.0);
        proc.set_params(f32::NAN, f32::INFINITY);
        assert_eq!(proc.speed(), 1.0);
        assert_eq!(proc.pitch_semitones(), 0.0);
        assert!(proc.is_bypass());
    }

    #[test]
    fn test_format_stream_quality_variants() {
        use symphonia::core::codecs::audio::well_known::{
            CODEC_ID_AAC, CODEC_ID_FLAC, CODEC_ID_MP3, CODEC_ID_OPUS,
        };
        use symphonia::core::codecs::audio::AudioCodecParameters;

        let mut cp_flac24 = AudioCodecParameters::new();
        cp_flac24
            .for_codec(CODEC_ID_FLAC)
            .with_sample_rate(96_000)
            .with_bits_per_sample(24);
        assert_eq!(
            format_stream_quality(&cp_flac24, None, None, 180_000).as_deref(),
            Some("FLAC 24/96k")
        );

        let mut cp_flac16 = AudioCodecParameters::new();
        cp_flac16
            .for_codec(CODEC_ID_FLAC)
            .with_sample_rate(44_100)
            .with_bits_per_sample(16);
        assert_eq!(
            format_stream_quality(&cp_flac16, None, None, 180_000).as_deref(),
            Some("FLAC 16/44.1k")
        );

        // MP3 320 kbps with ~220 KiB ID3v2 cover art tag
        let mut cp_mp3 = AudioCodecParameters::new();
        cp_mp3.for_codec(CODEC_ID_MP3).with_sample_rate(44_100);
        let bytes_mp3_with_art = (225 * 320 * 1000 / 8) + 220_000;
        assert_eq!(
            format_stream_quality(
                &cp_mp3,
                Some(225 * 44_100),
                Some(bytes_mp3_with_art as u64),
                225_000
            )
            .as_deref(),
            Some("MP3 320")
        );

        let mut cp_aac = AudioCodecParameters::new();
        cp_aac.for_codec(CODEC_ID_AAC).with_sample_rate(44_100);
        let bytes_aac = 180 * 256 * 1000 / 8;
        assert_eq!(
            format_stream_quality(&cp_aac, None, Some(bytes_aac as u64), 180_000).as_deref(),
            Some("AAC 256")
        );

        let mut cp_opus = AudioCodecParameters::new();
        cp_opus.for_codec(CODEC_ID_OPUS).with_sample_rate(48_000);
        assert_eq!(
            format_stream_quality(&cp_opus, None, None, 180_000).as_deref(),
            Some("OPUS")
        );
    }

    #[test]
    fn paused_seek_preserves_post_seek_audio_and_position_without_wipe() {
        use super::AudioCommand;
        use crate::sink::{render_audio_block, OutputShared};
        use crate::source::TrackMediaInput;
        use ringbuf::traits::{Observer, Split};
        use ringbuf::HeapRb;
        use std::io::Write;
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        use std::sync::{mpsc, Arc};
        use std::time::{Duration, Instant};

        // Write a 3.5-second 48 kHz stereo 16-bit PCM WAV:
        //   [0.0s .. 1.8s) -> ~0.1 amplitude
        //   [1.8s .. 3.5s) -> ~0.7 amplitude
        let sr = OUTPUT_SAMPLE_RATE;
        let total_frames = (sr as usize * 7) / 2; // 3.5s = 168_000 frames
        let split_frame = (sr as usize * 9) / 5; // 1.8s = 86_400 frames
        let data_bytes = (total_frames * 2 * 2) as u32;
        let wav_path = std::env::temp_dir().join(format!(
            "noctune-paused-seek-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let mut f = std::fs::File::create(&wav_path).unwrap();
            f.write_all(b"RIFF").unwrap();
            f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
            f.write_all(b"WAVEfmt ").unwrap();
            f.write_all(&16u32.to_le_bytes()).unwrap();
            f.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
            f.write_all(&2u16.to_le_bytes()).unwrap(); // stereo
            f.write_all(&sr.to_le_bytes()).unwrap();
            f.write_all(&(sr * 4).to_le_bytes()).unwrap();
            f.write_all(&4u16.to_le_bytes()).unwrap();
            f.write_all(&16u16.to_le_bytes()).unwrap();
            f.write_all(b"data").unwrap();
            f.write_all(&data_bytes.to_le_bytes()).unwrap();
            let lo = (0.1f32 * 32767.0).round() as i16;
            let hi = (0.7f32 * 32767.0).round() as i16;
            let mut buf = Vec::with_capacity(total_frames * 4);
            for frame in 0..total_frames {
                let s = if frame < split_frame { lo } else { hi };
                let bytes = s.to_le_bytes();
                buf.extend_from_slice(&bytes);
                buf.extend_from_slice(&bytes);
            }
            f.write_all(&buf).unwrap();
        }

        struct TempWavGuard(std::path::PathBuf);
        impl Drop for TempWavGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let _wav_guard = TempWavGuard(wav_path.clone());

        let rb = HeapRb::<f32>::new(super::RINGBUF_SAMPLES);
        let (prod, mut cons) = rb.split();
        let shared = Arc::new(OutputShared::new(1.0));
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let telemetry = Arc::new(parking_lot::Mutex::new(AudioTelemetry::default()));
        let base_pos_frames = Arc::new(AtomicU64::new(0));
        let pos_seq = Arc::new(AtomicU64::new(0));
        let pending_seek_frames = Arc::new(AtomicU64::new(super::NO_PENDING_SEEK));
        let pending_seek_seq = Arc::new(AtomicU64::new(0));
        let has_active_track = Arc::new(AtomicBool::new(false));
        let latest_load_gen = Arc::new(AtomicU64::new(1));

        let dec_handle = {
            let s = shared.clone();
            let t = telemetry.clone();
            let dec_clock = super::DecoderClock {
                base_pos_frames: base_pos_frames.clone(),
                pos_seq: pos_seq.clone(),
                pending_seek_frames: pending_seek_frames.clone(),
                pending_seek_seq: pending_seek_seq.clone(),
                has_active_track: has_active_track.clone(),
                latest_load_gen: latest_load_gen.clone(),
                active_stream_stalled: Arc::new(AtomicBool::new(false)),
            };
            std::thread::spawn(move || {
                super::decoder_loop(cmd_rx, prod, s, t, dec_clock);
            })
        };

        let req = super::PlayTrackRequest {
            track_id: "test-wav".into(),
            media: TrackMediaInput::LocalFile {
                path: wav_path.clone(),
                codec_hint: Some("wav".into()),
            },
            duration_ms: 3500,
            r128_lufs: None,
            r128_peak: None,
            start_playing: false,
            start_position_secs: 0.0,
            dj_analysis: None,
        };
        cmd_tx
            .send(super::DecoderCommand {
                cmd: AudioCommand::LoadTrack(req),
                load_gen: 1,
            })
            .unwrap();

        // Wait until the paused decoder completely fills the ringbuffer with ~0.1 pre-seek
        // audio and parks on `cmd_rx.recv()`.
        let deadline = Instant::now() + Duration::from_secs(3);
        while cons.occupied_len() < super::RINGBUF_SAMPLES - 2048 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            cons.occupied_len() >= super::RINGBUF_SAMPLES - 2048,
            "decoder did not prefill ringbuf while paused: {}",
            cons.occupied_len()
        );
        std::thread::sleep(Duration::from_millis(20));

        // Drain ~48_000 samples (0.5s) via render_audio_block as if played briefly, then pause
        // and settle DSP `play_env` to 0 while the decoder stays parked with free ringbuf space.
        shared.playing.store(true, Ordering::Release);
        shared.stream_playing.store(true, Ordering::Release);
        let mut out = vec![0.0f32; 2048];
        for _ in 0..24 {
            render_audio_block(&mut cons, &shared, &mut out);
        }
        shared.playing.store(false, Ordering::Release);
        shared.stream_playing.store(false, Ordering::Release);
        for _ in 0..8 {
            render_audio_block(&mut cons, &shared, &mut out);
        }
        assert!(
            cons.occupied_len() >= 65_536 && super::RINGBUF_SAMPLES - cons.occupied_len() >= 32_768,
            "expected pre-seek samples and >=32768 free slots before SeekSecs, occupied={}",
            cons.occupied_len()
        );

        // Now ringbuf has pre-seek (~0.1) samples AND free space. Seek to 2.0s while paused!
        cmd_tx
            .send(super::DecoderCommand {
                cmd: AudioCommand::SeekSecs(2.0),
                load_gen: 0,
            })
            .unwrap();
        let seek_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < seek_deadline {
            let frames = super::read_consistent_frames(&pos_seq, &base_pos_frames, &shared.played_frames);
            let skip = shared.skip_stale_samples.load(Ordering::Acquire);
            if frames >= sr as u64 * 2 && skip > 0 && cons.occupied_len() >= skip + 16_384 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            !shared.flush_requested.load(Ordering::Acquire),
            "paused seek must not arm flush_requested to wipe future samples"
        );
        assert!(
            shared.skip_stale_samples.load(Ordering::Acquire) > 0,
            "paused seek should record exact stale sample count to skip"
        );

        // Resume playback and immediately read blocks from render_audio_block!
        shared.playing.store(true, Ordering::Release);
        shared.stream_playing.store(true, Ordering::Release);
        let _ = cmd_tx.send(super::DecoderCommand {
            cmd: AudioCommand::SetPlaying(true),
            load_gen: 0,
        });

        // First 2 blocks include the 8ms fade-in ramp; block 3 must be steady post-seek ~0.7 PCM!
        for _ in 0..2 {
            render_audio_block(&mut cons, &shared, &mut out);
        }
        render_audio_block(&mut cons, &shared, &mut out);

        let min_abs = out.iter().map(|s| s.abs()).fold(f32::INFINITY, f32::min);
        assert!(
            min_abs > 0.5,
            "expected post-seek ~0.7 audio without wipe/underrun or stale ~0.1 leak, got min_abs={min_abs}"
        );
        let pos_secs = super::read_consistent_frames(&pos_seq, &base_pos_frames, &shared.played_frames)
            as f64
            / sr as f64;
        assert!(
            (2.0..=2.2).contains(&pos_secs),
            "expected position_secs right after 2.0s seek, got {pos_secs}"
        );

        let _ = cmd_tx.send(super::DecoderCommand {
            cmd: AudioCommand::Shutdown,
            load_gen: 0,
        });
        let _ = dec_handle.join();
    }

    #[test]
    fn active_decoder_resamples_44100_cleanly_and_flushes_eof_tail() {
        use crate::source::TrackMediaInput;
        use std::io::Write;

        // 44.1 kHz stereo 16-bit PCM WAV with an exact non-multiple-of-1029 frame count
        // (~0.55 s = 24_255 frames -> leaves a partial tail in the FFT resampler on EOF!).
        let src_sr = 44_100u32;
        let total_frames = 24_255usize;
        let data_bytes = (total_frames * 2 * 2) as u32;
        let wav_path = std::env::temp_dir().join(format!(
            "noctune-resample-44k-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let mut f = std::fs::File::create(&wav_path).unwrap();
            f.write_all(b"RIFF").unwrap();
            f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
            f.write_all(b"WAVEfmt ").unwrap();
            f.write_all(&16u32.to_le_bytes()).unwrap();
            f.write_all(&1u16.to_le_bytes()).unwrap();
            f.write_all(&2u16.to_le_bytes()).unwrap();
            f.write_all(&src_sr.to_le_bytes()).unwrap();
            f.write_all(&(src_sr * 4).to_le_bytes()).unwrap();
            f.write_all(&4u16.to_le_bytes()).unwrap();
            f.write_all(&16u16.to_le_bytes()).unwrap();
            f.write_all(b"data").unwrap();
            f.write_all(&data_bytes.to_le_bytes()).unwrap();
            let mut buf = Vec::with_capacity(total_frames * 4);
            for n in 0..total_frames {
                let s = (0.5 * (2.0 * PI * 440.0 * n as f32 / src_sr as f32).sin() * 32767.0)
                    .round() as i16;
                let bytes = s.to_le_bytes();
                buf.extend_from_slice(&bytes);
                buf.extend_from_slice(&bytes);
            }
            f.write_all(&buf).unwrap();
        }

        let req = super::PlayTrackRequest {
            track_id: "test-44k".into(),
            media: TrackMediaInput::LocalFile {
                path: wav_path.clone(),
                codec_hint: Some("wav".into()),
            },
            duration_ms: 550,
            r128_lufs: None,
            r128_peak: None,
            start_playing: true,
            start_position_secs: 0.0,
            dj_analysis: None,
        };
        let mut dec = super::ActiveDecoder::open(req).unwrap();
        assert_eq!(dec.src_rate, src_sr);

        let mut all_out = Vec::new();
        while dec.decode_next_packet().unwrap() {
            all_out.extend_from_slice(&dec.pending_out);
        }
        let _ = std::fs::remove_file(&wav_path);

        let out_frames = all_out.len() / 2;
        let expected_frames =
            ((total_frames as f64) * f64::from(OUTPUT_SAMPLE_RATE) / f64::from(src_sr)).round()
                as usize;
        // With EOF tail flush, total output frames match 48 kHz duration within a few samples!
        assert!(
            out_frames.abs_diff(expected_frames) <= 16,
            "expected ~{expected_frames} frames after 44.1k->48k resample + EOF flush, got {out_frames}"
        );

        // Verify 440 Hz pitch accuracy in steady middle section (frames 4000..20000)
        let mid = &all_out.as_chunks::<2>().0[4000..20000];
        let crossings = mid
            .windows(2)
            .filter(|w| w[0][0] <= 0.0 && w[1][0] > 0.0)
            .count();
        let expected_crossings = (440.0 * (16000.0 / f64::from(OUTPUT_SAMPLE_RATE))).round() as usize;
        assert!(
            crossings.abs_diff(expected_crossings) <= 2,
            "expected ~{expected_crossings} zero-crossings for 440 Hz at 48 kHz, got {crossings}"
        );

        // Verify ZERO leading silence gap (output_delay trimmed) and ZERO clipped EOF tail!
        let frames_slice = all_out.as_chunks::<2>().0;
        let head_peak = frames_slice[..256]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        let tail_peak = frames_slice[out_frames - 256..]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        assert!(
            head_peak > 0.4,
            "expected no leading FFT resampler silence gap, got head_peak={head_peak}"
        );
        assert!(
            tail_peak > 0.4,
            "expected full EOF overlap tail without 11.7 ms truncation, got tail_peak={tail_peak}"
        );
    }

    #[test]
    fn active_decoder_flushes_overlap_tail_even_when_input_is_exact_block_multiple() {
        use crate::source::TrackMediaInput;
        use std::io::Write;

        // Exact multiple of 1029 frames (10 * 1029 = 10_290 frames @ 44.1 kHz -> 11_200 frames @ 48 kHz),
        // leaving `resamp_in_l` completely empty on EOF while 560 frames remain in FFT overlap!
        let src_sr = 44_100u32;
        let total_frames = 10_290usize;
        let data_bytes = (total_frames * 2 * 2) as u32;
        let wav_path = std::env::temp_dir().join(format!(
            "noctune-resample-exact-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let mut f = std::fs::File::create(&wav_path).unwrap();
            f.write_all(b"RIFF").unwrap();
            f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
            f.write_all(b"WAVEfmt ").unwrap();
            f.write_all(&16u32.to_le_bytes()).unwrap();
            f.write_all(&1u16.to_le_bytes()).unwrap();
            f.write_all(&2u16.to_le_bytes()).unwrap();
            f.write_all(&src_sr.to_le_bytes()).unwrap();
            f.write_all(&(src_sr * 4).to_le_bytes()).unwrap();
            f.write_all(&4u16.to_le_bytes()).unwrap();
            f.write_all(&16u16.to_le_bytes()).unwrap();
            f.write_all(b"data").unwrap();
            f.write_all(&data_bytes.to_le_bytes()).unwrap();
            let mut buf = Vec::with_capacity(total_frames * 4);
            for n in 0..total_frames {
                let s = (0.5 * (2.0 * PI * 440.0 * n as f32 / src_sr as f32).sin() * 32767.0)
                    .round() as i16;
                let bytes = s.to_le_bytes();
                buf.extend_from_slice(&bytes);
                buf.extend_from_slice(&bytes);
            }
            f.write_all(&buf).unwrap();
        }

        let req = super::PlayTrackRequest {
            track_id: "test-44k-exact".into(),
            media: TrackMediaInput::LocalFile {
                path: wav_path.clone(),
                codec_hint: Some("wav".into()),
            },
            duration_ms: 233,
            r128_lufs: None,
            r128_peak: None,
            start_playing: true,
            start_position_secs: 0.0,
            dj_analysis: None,
        };
        let mut dec = super::ActiveDecoder::open(req).unwrap();
        let mut all_out = Vec::new();
        while dec.decode_next_packet().unwrap() {
            all_out.extend_from_slice(&dec.pending_out);
        }
        let _ = std::fs::remove_file(&wav_path);

        let out_frames = all_out.len() / 2;
        assert_eq!(
            out_frames, 11_200,
            "exact block multiple must still flush all 560 overlap frames on EOF"
        );
        let tail_peak = all_out.as_chunks::<2>().0[out_frames - 256..]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        assert!(tail_peak > 0.4, "tail must contain full audio, got {tail_peak}");
    }

    #[test]
    fn gapless_switch_waits_for_outgoing_ringbuf_tail_so_clock_starts_at_zero() {
        use super::AudioCommand;
        use crate::sink::{render_audio_block, OutputShared};
        use crate::source::TrackMediaInput;
        use ringbuf::traits::Split;
        use ringbuf::HeapRb;
        use std::io::Write;
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        use std::sync::{mpsc, Arc};
        use std::time::{Duration, Instant};

        let make_wav = |name: &str, amp: f32, secs: f64| -> std::path::PathBuf {
            let sr = OUTPUT_SAMPLE_RATE;
            let total_frames = (sr as f64 * secs).round() as usize;
            let data_bytes = (total_frames * 4) as u32;
            let path = std::env::temp_dir().join(format!(
                "noctune-gapless-{name}-{}-{}.wav",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let mut f = std::fs::File::create(&path).unwrap();
            f.write_all(b"RIFF").unwrap();
            f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
            f.write_all(b"WAVEfmt ").unwrap();
            f.write_all(&16u32.to_le_bytes()).unwrap();
            f.write_all(&1u16.to_le_bytes()).unwrap();
            f.write_all(&2u16.to_le_bytes()).unwrap();
            f.write_all(&sr.to_le_bytes()).unwrap();
            f.write_all(&(sr * 4).to_le_bytes()).unwrap();
            f.write_all(&4u16.to_le_bytes()).unwrap();
            f.write_all(&16u16.to_le_bytes()).unwrap();
            f.write_all(b"data").unwrap();
            f.write_all(&data_bytes.to_le_bytes()).unwrap();
            let sample = (amp * 32767.0).round() as i16;
            let bytes = sample.to_le_bytes();
            let mut buf = Vec::with_capacity(total_frames * 4);
            for _ in 0..total_frames {
                buf.extend_from_slice(&bytes);
                buf.extend_from_slice(&bytes);
            }
            f.write_all(&buf).unwrap();
            path
        };

        // Track A is 1.0s (shorter than 1.5s ringbuf!), so decoder hits Track A EOF while the
        // ENTIRE 1.0s of Track A is still buffered in the ringbuf.
        let wav_a = make_wav("a", 0.2, 1.0);
        let wav_b = make_wav("b", 0.7, 2.0);

        let rb = HeapRb::<f32>::new(super::RINGBUF_SAMPLES);
        let (prod, mut cons) = rb.split();
        let shared = Arc::new(OutputShared::new(1.0));
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let telemetry = Arc::new(parking_lot::Mutex::new(AudioTelemetry::default()));
        let base_pos_frames = Arc::new(AtomicU64::new(0));
        let pos_seq = Arc::new(AtomicU64::new(0));
        let pending_seek_frames = Arc::new(AtomicU64::new(super::NO_PENDING_SEEK));
        let pending_seek_seq = Arc::new(AtomicU64::new(0));
        let has_active_track = Arc::new(AtomicBool::new(false));
        let latest_load_gen = Arc::new(AtomicU64::new(1));

        let dec_handle = {
            let s = shared.clone();
            let t = telemetry.clone();
            let dec_clock = super::DecoderClock {
                base_pos_frames: base_pos_frames.clone(),
                pos_seq: pos_seq.clone(),
                pending_seek_frames: pending_seek_frames.clone(),
                pending_seek_seq: pending_seek_seq.clone(),
                has_active_track: has_active_track.clone(),
                latest_load_gen: latest_load_gen.clone(),
                active_stream_stalled: Arc::new(AtomicBool::new(false)),
            };
            std::thread::spawn(move || {
                super::decoder_loop(cmd_rx, prod, s, t, dec_clock);
            })
        };

        shared.playing.store(true, Ordering::Release);
        shared.stream_playing.store(true, Ordering::Release);
        cmd_tx
            .send(super::DecoderCommand {
                cmd: AudioCommand::LoadTrack(super::PlayTrackRequest {
                    track_id: "track-a".into(),
                    media: TrackMediaInput::LocalFile {
                        path: wav_a.clone(),
                        codec_hint: Some("wav".into()),
                    },
                    duration_ms: 1000,
                    r128_lufs: None,
                    r128_peak: None,
                    start_playing: true,
                    start_position_secs: 0.0,
                    dj_analysis: None,
                }),
                load_gen: 1,
            })
            .unwrap();
        cmd_tx
            .send(super::DecoderCommand {
                cmd: AudioCommand::PreloadNext(super::PlayTrackRequest {
                    track_id: "track-b".into(),
                    media: TrackMediaInput::LocalFile {
                        path: wav_b.clone(),
                        codec_hint: Some("wav".into()),
                    },
                    duration_ms: 2000,
                    r128_lufs: None,
                    r128_peak: None,
                    start_playing: true,
                    start_position_secs: 0.0,
                    dj_analysis: None,
                }),
                load_gen: 0,
            })
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if has_active_track.load(Ordering::Acquire)
                && telemetry.lock().track_id.as_deref() == Some("track-a")
            {
                std::thread::sleep(Duration::from_millis(80));
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        let mut out = vec![0.0f32; 2048];
        let mut switched_pos_secs = None;
        for _ in 0..80 {
            render_audio_block(&mut cons, &shared, &mut out);
            std::thread::sleep(Duration::from_millis(4));
            if telemetry.lock().gapless_switched_track_id.as_deref() == Some("track-b") {
                let frames = super::read_consistent_frames(&pos_seq, &base_pos_frames, &shared.played_frames);
                switched_pos_secs = Some(frames as f64 / OUTPUT_SAMPLE_RATE as f64);
                break;
            }
        }

        let _ = cmd_tx.send(super::DecoderCommand {
            cmd: AudioCommand::Shutdown,
            load_gen: 0,
        });
        let _ = dec_handle.join();
        let _ = std::fs::remove_file(&wav_a);
        let _ = std::fs::remove_file(&wav_b);

        let pos = switched_pos_secs.expect("expected gapless switch to track-b");
        assert!(
            pos < 0.15,
            "gapless switch clock must start near 0.0s (not +1.0s ahead from Track A's tail!), got {pos:.3}s"
        );
    }

    #[test]
    fn prepare_track_switch_hides_stale_position_in_snapshot_and_clock() {
        use crate::sink::OutputShared;
        use std::sync::atomic::{AtomicBool, AtomicU64};

        let shared = OutputShared::new(0.8);
        let telemetry = parking_lot::Mutex::new(AudioTelemetry {
            track_id: Some("old-track".into()),
            duration_secs: 200.0,
            is_buffering: true,
            ..Default::default()
        });
        let base_pos_frames = AtomicU64::new(185 * OUTPUT_SAMPLE_RATE as u64);
        let pos_seq = AtomicU64::new(0);
        let pending_seek_frames = AtomicU64::new(super::NO_PENDING_SEEK);
        let has_active_track = AtomicBool::new(true);
        let latest_load_gen = AtomicU64::new(0);
        let active_stream_stalled = AtomicBool::new(false);

        let before_pos = super::read_live_position_secs(
            &has_active_track,
            &pending_seek_frames,
            &pos_seq,
            &base_pos_frames,
            &shared.played_frames,
        );
        assert!(before_pos.unwrap() >= 184.9);
        let before_snap = super::build_telemetry_snapshot(
            &telemetry,
            &has_active_track,
            &pending_seek_frames,
            &pos_seq,
            &base_pos_frames,
            &shared,
            &active_stream_stalled,
        );
        assert!(before_snap.position_secs >= 184.9);

        // Switching tracks must immediately hide the stale 185s timestamp from BOTH readers,
        // increment load_gen, and clear is_buffering (load_busy drives spinner until LoadTrack).
        let switch_gen = super::clear_track_switch_state(
            &latest_load_gen,
            &has_active_track,
            &pending_seek_frames,
            &telemetry,
        );
        assert_eq!(switch_gen, 1);
        assert_eq!(
            super::read_live_position_secs(
                &has_active_track,
                &pending_seek_frames,
                &pos_seq,
                &base_pos_frames,
                &shared.played_frames,
            ),
            None
        );
        let snap = super::build_telemetry_snapshot(
            &telemetry,
            &has_active_track,
            &pending_seek_frames,
            &pos_seq,
            &base_pos_frames,
            &shared,
            &active_stream_stalled,
        );
        assert_eq!(snap.track_id, None);
        assert_eq!(snap.position_secs, 0.0);
        assert_eq!(snap.duration_secs, 0.0);
        assert!(!snap.is_buffering);

        // Even if a stale pending_seek_frames were set while `!has_active_track`,
        // both readers MUST check `has_active_track` first and never leak a seek position.
        pending_seek_frames.store(42 * OUTPUT_SAMPLE_RATE as u64, std::sync::atomic::Ordering::Release);
        assert_eq!(
            super::read_live_position_secs(
                &has_active_track,
                &pending_seek_frames,
                &pos_seq,
                &base_pos_frames,
                &shared.played_frames,
            ),
            None
        );
        let snap2 = super::build_telemetry_snapshot(
            &telemetry,
            &has_active_track,
            &pending_seek_frames,
            &pos_seq,
            &base_pos_frames,
            &shared,
            &active_stream_stalled,
        );
        assert_eq!(snap2.track_id, None);
        assert_eq!(snap2.position_secs, 0.0);
    }

    #[test]
    fn stale_load_track_superseded_before_and_after_open_is_discarded() {
        use super::AudioCommand;
        use crate::sink::OutputShared;
        use crate::source::TrackMediaInput;
        use ringbuf::traits::{Observer, Split};
        use ringbuf::HeapRb;
        use std::io::Write;
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        use std::sync::{mpsc, Arc};
        use std::time::Duration;

        let sr = OUTPUT_SAMPLE_RATE;
        let total_frames = sr as usize / 2;
        let data_bytes = (total_frames * 4) as u32;
        let wav_path = std::env::temp_dir().join(format!(
            "noctune-stale-load-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let mut f = std::fs::File::create(&wav_path).unwrap();
            f.write_all(b"RIFF").unwrap();
            f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
            f.write_all(b"WAVEfmt ").unwrap();
            f.write_all(&16u32.to_le_bytes()).unwrap();
            f.write_all(&1u16.to_le_bytes()).unwrap();
            f.write_all(&2u16.to_le_bytes()).unwrap();
            f.write_all(&sr.to_le_bytes()).unwrap();
            f.write_all(&(sr * 4).to_le_bytes()).unwrap();
            f.write_all(&4u16.to_le_bytes()).unwrap();
            f.write_all(&16u16.to_le_bytes()).unwrap();
            f.write_all(b"data").unwrap();
            f.write_all(&data_bytes.to_le_bytes()).unwrap();
            f.write_all(&vec![0u8; data_bytes as usize]).unwrap();
        }

        let make_req = || super::PlayTrackRequest {
            track_id: "track-b".into(),
            media: TrackMediaInput::LocalFile {
                path: wav_path.clone(),
                codec_hint: Some("wav".into()),
            },
            duration_ms: 500,
            r128_lufs: None,
            r128_peak: None,
            start_playing: true,
            start_position_secs: 0.0,
            dj_analysis: None,
        };

        // 1. Pre-open discard in decoder_loop: Stop bumped latest_load_gen from 1 to 2 before LoadTrack(gen=1) ran.
        let rb = HeapRb::<f32>::new(super::RINGBUF_SAMPLES);
        let (prod, cons) = rb.split();
        let shared = Arc::new(OutputShared::new(1.0));
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let telemetry = Arc::new(parking_lot::Mutex::new(AudioTelemetry::default()));
        let base_pos_frames = Arc::new(AtomicU64::new(0));
        let pos_seq = Arc::new(AtomicU64::new(0));
        let pending_seek_frames = Arc::new(AtomicU64::new(super::NO_PENDING_SEEK));
        let pending_seek_seq = Arc::new(AtomicU64::new(0));
        let has_active_track = Arc::new(AtomicBool::new(false));
        let latest_load_gen = Arc::new(AtomicU64::new(2));

        let dec_handle = {
            let s = shared.clone();
            let t = telemetry.clone();
            let dec_clock = super::DecoderClock {
                base_pos_frames: base_pos_frames.clone(),
                pos_seq: pos_seq.clone(),
                pending_seek_frames: pending_seek_frames.clone(),
                pending_seek_seq: pending_seek_seq.clone(),
                has_active_track: has_active_track.clone(),
                latest_load_gen: latest_load_gen.clone(),
                active_stream_stalled: Arc::new(AtomicBool::new(false)),
            };
            std::thread::spawn(move || {
                super::decoder_loop(cmd_rx, prod, s, t, dec_clock);
            })
        };

        cmd_tx
            .send(super::DecoderCommand {
                cmd: AudioCommand::LoadTrack(make_req()),
                load_gen: 1,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(60));
        assert!(!has_active_track.load(Ordering::Acquire));
        assert_eq!(telemetry.lock().track_id, None);
        assert!(!telemetry.lock().is_buffering);
        assert!(!shared.playing.load(Ordering::Acquire));
        assert_eq!(cons.occupied_len(), 0);

        let _ = cmd_tx.send(super::DecoderCommand {
            cmd: AudioCommand::Shutdown,
            load_gen: 0,
        });
        let _ = dec_handle.join();

        // 2. Post-open discard: ActiveDecoder::open succeeded for gen=1, then Stop bumped latest_load_gen -> 2.
        let req = make_req();
        let opened = super::ActiveDecoder::open(req.clone());
        assert!(opened.is_ok());
        let rb2 = HeapRb::<f32>::new(super::RINGBUF_SAMPLES);
        let (prod2, _cons2) = rb2.split();
        let shared2 = OutputShared::new(1.0);
        let telemetry2 = parking_lot::Mutex::new(AudioTelemetry::default());
        let has_active2 = AtomicBool::new(false);
        let latest_gen2 = AtomicU64::new(2);
        let pos_seq2 = AtomicU64::new(0);
        let base_frames2 = AtomicU64::new(0);
        let mut flush_ring = false;
        let mut pushed = 0u64;
        let mut active = None;

        let committed = super::commit_opened_load_track(
            1,
            &req,
            opened,
            &latest_gen2,
            &has_active2,
            &pos_seq2,
            &base_frames2,
            &prod2,
            &shared2,
            &telemetry2,
            &mut flush_ring,
            &mut pushed,
            &mut active,
        );
        assert!(!committed, "stale post-open decoder must be discarded");
        assert!(active.is_none());
        assert!(!has_active2.load(Ordering::Acquire));
        assert_eq!(telemetry2.lock().track_id, None);
        assert!(!telemetry2.lock().is_buffering);
        assert!(!shared2.playing.load(Ordering::Acquire));

        let _ = std::fs::remove_file(&wav_path);
    }

    fn write_test_sine_wav(tag: &str, secs: f32) -> std::path::PathBuf {
        use std::io::Write;
        let sr = OUTPUT_SAMPLE_RATE;
        let total_frames = (sr as f32 * secs).round() as usize;
        let data_bytes = (total_frames * 4) as u32;
        let wav_path = std::env::temp_dir().join(format!(
            "noctune-m2-{tag}-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut f = std::fs::File::create(&wav_path).unwrap();
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&2u16.to_le_bytes()).unwrap();
        f.write_all(&sr.to_le_bytes()).unwrap();
        f.write_all(&(sr * 4).to_le_bytes()).unwrap();
        f.write_all(&4u16.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_bytes.to_le_bytes()).unwrap();
        let mut buf = Vec::with_capacity(data_bytes as usize);
        for n in 0..total_frames {
            let s = (0.35 * (2.0 * std::f32::consts::PI * 440.0 * n as f32 / sr as f32).sin()
                * 32767.0)
                .round() as i16;
            let bytes = s.to_le_bytes();
            buf.extend_from_slice(&bytes);
            buf.extend_from_slice(&bytes);
        }
        f.write_all(&buf).unwrap();
        wav_path
    }

    fn make_wav_request(wav_path: &std::path::Path, track_id: &str, start_playing: bool) -> super::PlayTrackRequest {
        super::PlayTrackRequest {
            track_id: track_id.into(),
            media: crate::source::TrackMediaInput::LocalFile {
                path: wav_path.to_path_buf(),
                codec_hint: Some("wav".into()),
            },
            duration_ms: 2000,
            r128_lufs: None,
            r128_peak: None,
            start_playing,
            start_position_secs: 0.0,
            dj_analysis: None,
        }
    }

    #[test]
    fn headless_engine_advances_frames_and_telemetry() {
        use super::{AudioCommand, AudioEngine, AudioEngineOptions};
        use std::time::{Duration, Instant};

        let wav = write_test_sine_wav("headless-play", 2.0);
        let engine = AudioEngine::new_with_options(AudioEngineOptions {
            initial_volume: 0.8,
            output_device: Some("nonexistent-ignored-when-headless".into()),
            headless: true,
        })
        .expect("headless AudioEngine should start without hardware");
        assert!(engine.is_output_open());

        engine.send(AudioCommand::LoadTrack(make_wav_request(&wav, "t1", true)));

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if engine.position_secs().is_some_and(|p| p >= 0.08) && engine.signal_level() > 0.01 {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }

        let snap = engine.snapshot();
        assert!(snap.is_playing);
        assert_eq!(snap.track_id.as_deref(), Some("t1"));
        assert!(
            snap.position_secs >= 0.08,
            "headless playback should advance position_secs, got {}",
            snap.position_secs
        );
        assert!(engine.signal_level() > 0.01);

        engine.send(AudioCommand::SetPlaying(false));
        std::thread::sleep(Duration::from_millis(40));
        let paused_snap = engine.snapshot();
        assert!(!paused_snap.is_playing);

        drop(engine);
        let _ = std::fs::remove_file(&wav);
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn windows_busy_default_output_preserves_consumer_and_retries_only_exact_error() {
        use super::{defer_busy_windows_default_output, AudioEngineOptions, SinkState};
        use ringbuf::traits::{Consumer, Producer, Split};
        use ringbuf::HeapRb;

        let backend_error = |description: &str| {
            anyhow::Error::new(cpal::Error::with_message(
                cpal::ErrorKind::BackendError,
                description.to_owned(),
            ))
        };
        let options = |selector: Option<&str>, headless| AudioEngineOptions {
            output_device: selector.map(str::to_owned),
            headless,
            ..AudioEngineOptions::default()
        };
        for selector in [None, Some("  DeFaUlT  ")] {
            let (mut prod, cons) = HeapRb::<f32>::new(4).split();
            prod.try_push(0.25).unwrap();
            let (state, error) = defer_busy_windows_default_output(
                backend_error("0x8889000A"),
                cons,
                &options(selector, false),
            )
            .expect("busy default output must defer startup");
            let SinkState::Released(mut returned_cons) = state else {
                panic!("expected a released sink, not a null sink");
            };
            assert_eq!(returned_cons.try_pop(), Some(0.25));
            assert!(error.is_some_and(|e| e.contains("0x8889000A")));
        }
        let (_, cons) = HeapRb::<f32>::new(4).split();
        assert!(defer_busy_windows_default_output(
            cpal::Error::with_message(cpal::ErrorKind::BackendError, "(0x8889000a)").into(),
            cons,
            &options(None, false),
        ).is_ok());
        let (_, cons) = HeapRb::<f32>::new(4).split();
        assert!(defer_busy_windows_default_output(
            cpal::Error::new(cpal::ErrorKind::DeviceBusy).into(),
            cons,
            &options(None, false),
        ).is_ok());
        for (description, selector, headless) in [
            ("0x8889000A", Some("USB DAC"), false),
            ("0x8889000A", Some(""), false),
            ("0x8889000A", None, true),
            ("0x88890004", None, false),
            ("0x8889000AB", None, false),
        ] {
            let (_, cons) = HeapRb::<f32>::new(4).split();
            assert!(defer_busy_windows_default_output(
                backend_error(description), cons, &options(selector, headless),
            ).is_err());
        }
        let (_, cons) = HeapRb::<f32>::new(4).split();
        assert!(defer_busy_windows_default_output(
            anyhow::anyhow!("No default output device (0x8889000A)"),
            cons,
            &options(None, false),
        ).is_err());
    }

    #[test]
    fn missing_output_device_fails_fast_on_new_with_options() {
        use super::{AudioEngine, AudioEngineOptions};

        let res = AudioEngine::new_with_options(AudioEngineOptions {
            initial_volume: 0.5,
            output_device: Some("noctune-nonexistent-output-device-9999".into()),
            headless: false,
        });
        assert!(res.is_err(), "expected missing output device to fail fast");
    }

    #[test]
    fn release_output_and_idle_release_lifecycle() {
        use super::{AudioCommand, AudioEngine, AudioEngineOptions};
        use std::time::{Duration, Instant};

        let wav = write_test_sine_wav("idle-release", 2.0);
        let engine = AudioEngine::new_with_options(AudioEngineOptions {
            initial_volume: 0.7,
            output_device: None,
            headless: true,
        })
        .unwrap();
        assert!(engine.is_output_open());

        // Idle initially -> release_output_if_idle releases and is idempotent
        assert!(engine.release_output_if_idle());
        assert!(!engine.is_output_open());
        assert!(!engine.release_output_if_idle());
        assert!(!engine.release_output());

        // ensure_output_open restores and is idempotent
        engine.ensure_output_open().unwrap();
        assert!(engine.is_output_open());
        engine.ensure_output_open().unwrap();
        assert!(engine.is_output_open());

        // While playing, release_output_if_idle must NOT close the sink
        engine.send(AudioCommand::LoadTrack(make_wav_request(&wav, "t-idle", true)));
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if engine.position_secs().is_some_and(|p| p > 0.03) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(engine.snapshot().is_playing);
        assert!(!engine.release_output_if_idle());
        assert!(engine.is_output_open());

        // Force release_output pauses playback and closes sink
        assert!(engine.release_output());
        assert!(!engine.is_output_open());
        assert!(!engine.snapshot().is_playing);

        drop(engine);
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn auto_reopen_on_set_playing_load_track_and_switch() {
        use super::{AudioCommand, AudioEngine, AudioEngineOptions};
        use std::time::{Duration, Instant};

        let wav = write_test_sine_wav("auto-reopen", 2.0);
        let engine = AudioEngine::new_with_options(AudioEngineOptions {
            initial_volume: 0.75,
            output_device: None,
            headless: true,
        })
        .unwrap();

        // 1. Load paused, release output, then SetPlaying(true) reopens and plays
        engine.send(AudioCommand::LoadTrack(make_wav_request(&wav, "t1", false)));
        let load_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < load_deadline {
            if engine.position_secs().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(engine.release_output());
        assert!(!engine.is_output_open());

        engine.send(AudioCommand::SetPlaying(true));
        assert!(engine.is_output_open());
        assert!(engine.snapshot().is_playing);
        let play_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < play_deadline {
            if engine.position_secs().is_some_and(|p| p >= 0.05) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(engine.position_secs().unwrap_or(0.0) >= 0.05);

        // 2. Release output, then LoadTrack(start_playing: true) reopens
        assert!(engine.release_output());
        assert!(!engine.is_output_open());
        engine.send(AudioCommand::LoadTrack(make_wav_request(&wav, "t2", true)));
        assert!(engine.is_output_open());

        let t2_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < t2_deadline {
            if engine.snapshot().track_id.as_deref() == Some("t2") && engine.snapshot().is_playing {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(engine.snapshot().track_id.as_deref(), Some("t2"));
        assert!(engine.snapshot().is_playing);

        // 3. Release output, then load_track_for_switch(start_playing: true) reopens
        assert!(engine.release_output());
        assert!(!engine.is_output_open());
        let expected_gen = engine.prepare_track_switch();
        assert!(engine.load_track_for_switch(make_wav_request(&wav, "t3", true), expected_gen));
        assert!(engine.is_output_open());

        let t3_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < t3_deadline {
            if engine.snapshot().track_id.as_deref() == Some("t3") && engine.snapshot().is_playing {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(engine.snapshot().track_id.as_deref(), Some("t3"));
        assert!(engine.snapshot().is_playing);

        drop(engine);
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn reopen_failure_preserves_released_consumer_and_records_clean_error() {
        use super::{AudioCommand, AudioEngine, AudioEngineOptions};
        use std::sync::atomic::Ordering;

        let wav = write_test_sine_wav("reopen-fail", 1.0);
        let engine = AudioEngine::new_with_options(AudioEngineOptions {
            initial_volume: 0.75,
            output_device: None,
            headless: true,
        })
        .unwrap();

        assert!(engine.release_output());
        assert!(!engine.is_output_open());

        // Inject an unavailable device selector for subsequent reopen attempts
        *engine.test_sink_override.lock() =
            Some((Some("noctune-unplugged-device-xyz".into()), false));

        // 1. ensure_output_open returns Err and keeps Released state
        assert!(engine.ensure_output_open().is_err());
        assert!(!engine.is_output_open());

        // 2. SetPlaying(true) fails cleanly without flipping playing flags
        engine.send(AudioCommand::SetPlaying(true));
        assert!(!engine.is_output_open());
        assert!(!engine.shared.playing.load(Ordering::Acquire));
        let snap1 = engine.snapshot();
        assert!(!snap1.is_playing);
        assert!(snap1.last_error.is_some());

        // 3. LoadTrack(start_playing: true) fails cleanly without leaving is_buffering = true
        engine.telemetry.lock().last_error = None;
        engine.send(AudioCommand::LoadTrack(make_wav_request(&wav, "t-fail", true)));
        assert!(!engine.is_output_open());
        assert!(!engine.shared.playing.load(Ordering::Acquire));
        let snap2 = engine.snapshot();
        assert!(!snap2.is_playing);
        assert!(!snap2.is_buffering);
        assert!(snap2.last_error.is_some());

        // 4. load_track_for_switch(start_playing: true) returns false cleanly without stale is_buffering
        engine.telemetry.lock().last_error = None;
        let expected_gen = engine.prepare_track_switch();
        assert!(!engine.load_track_for_switch(
            make_wav_request(&wav, "t-switch-fail", true),
            expected_gen
        ));
        assert!(!engine.is_output_open());
        assert!(!engine.shared.playing.load(Ordering::Acquire));
        let snap3 = engine.snapshot();
        assert!(!snap3.is_playing);
        assert!(!snap3.is_buffering);
        assert!(snap3.last_error.is_some());

        // 5. Restoring headless mode succeeds because HeapCons<f32> was preserved across all failures
        *engine.test_sink_override.lock() = None;
        engine.ensure_output_open().unwrap();
        assert!(engine.is_output_open());

        drop(engine);
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn track_norm_gain_normalizes_youtube_lufs_without_peak_and_32band_eq_applies() {
        use crate::dsp::{DspProcessor, EqSettings, OUTPUT_SAMPLE_RATE};
        use crate::source::TrackMediaInput;

        let make_yt_req = |lufs: Option<f32>| super::PlayTrackRequest {
            track_id: "yt:dQw4w9WgXcQ".into(),
            media: TrackMediaInput::YtStreamUrl {
                url: "https://rr1.googlevideo.com/videoplayback".into(),
                head_url: None,
                codec_hint: Some("m4a".into()),
                proxy_url: None,
                headers: Vec::new(),
                content_length: None,
            },
            duration_ms: 180_000,
            r128_lufs: lufs,
            r128_peak: None,
            start_playing: true,
            start_position_secs: 0.0,
            dj_analysis: None,
        };

        // Quiet YT track (-20 LUFS, no true peak): ~ +6 dB (~2.0x)
        let quiet_gain = super::track_norm_gain(&make_yt_req(Some(-20.0)), true);
        assert!((quiet_gain - 10f32.powf(6.0 / 20.0)).abs() < 0.01);

        // Loud YT track (-8 LUFS, no true peak): ~ -6 dB (~0.5x)
        let loud_gain = super::track_norm_gain(&make_yt_req(Some(-8.0)), true);
        assert!((loud_gain - 10f32.powf(-6.0 / 20.0)).abs() < 0.01);

        // Disabled normalization returns unity gain
        assert_eq!(super::track_norm_gain(&make_yt_req(Some(-8.0)), false), 1.0);

        // 32-band EQ processes normalized PCM cleanly without NaN or clipping
        let mut dsp = DspProcessor::new(OUTPUT_SAMPLE_RATE, 1.0);
        let mut eq = EqSettings::flat();
        eq.enabled = true;
        eq.set_gain(3, 6.0);
        eq.set_gain(18, -3.0);
        dsp.apply_eq(&eq);
        dsp.set_playing(true);
        let mut pcm: Vec<f32> = (0..512)
            .map(|i| 0.4 * loud_gain * (i as f32 * 0.05).sin())
            .collect();
        dsp.process_interleaved(&mut pcm);
        assert!(pcm.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }

    #[test]
    fn keep_session_alive_tracks_switch_pause_and_stop() {
        use super::{AudioCommand, AudioEngine, AudioEngineOptions};
        use std::sync::atomic::Ordering;

        let engine = AudioEngine::new_with_options(AudioEngineOptions {
            headless: true,
            ..AudioEngineOptions::default()
        })
        .expect("headless AudioEngine");

        assert!(!engine.shared.should_keep_audio_session_active());

        let _gen = engine.prepare_track_switch();
        assert!(engine.shared.keep_session_alive.load(Ordering::Acquire));
        assert!(engine.shared.should_keep_audio_session_active());

        engine.send(AudioCommand::SetPlaying(false));
        assert!(!engine.shared.keep_session_alive.load(Ordering::Acquire));
        assert!(!engine.shared.should_keep_audio_session_active());

        engine.send(AudioCommand::SetPlaying(true));
        assert!(engine.shared.keep_session_alive.load(Ordering::Acquire));

        engine.send(AudioCommand::Stop);
        assert!(!engine.shared.keep_session_alive.load(Ordering::Acquire));
        assert!(!engine.shared.should_keep_audio_session_active());
    }
}
