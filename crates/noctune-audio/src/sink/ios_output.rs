#![cfg(target_os = "ios")]

use super::{cpal_output, AudioSinkHandle, OutputShared};
use crate::dsp::OUTPUT_SAMPLE_RATE;
use anyhow::Result;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use ringbuf::HeapCons;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IosAudioEvent {
    /// Call / Siri / Alarm interrupted playback — pause core state immediately.
    InterruptPause,
    /// Interruption ended with `AVAudioSessionInterruptionOptionShouldResume`.
    InterruptResume,
    /// AirPods or wired headphones unplugged — pause core state per iOS HIG.
    RouteUnpluggedPause,
}

type IosInterruptHook = Arc<dyn Fn(IosAudioEvent) + Send + Sync>;

static INTERRUPT_HOOK: OnceLock<Mutex<Option<IosInterruptHook>>> = OnceLock::new();
static ACTIVE_SHARED: OnceLock<Mutex<Option<Arc<OutputShared>>>> = OnceLock::new();
static REBUILD_REQUESTED: AtomicBool = AtomicBool::new(false);
static PENDING_RATE_HZ: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" {
    fn noctune_ios_audio_session_init(cb: extern "C" fn(i32, u32));
    fn noctune_ios_audio_session_activate() -> u32;
    fn noctune_ios_audio_session_deactivate();
    fn noctune_ios_audio_session_sample_rate() -> u32;
}

/// Register a callback (wired by `noctune-os-media` / `PlayerCore`) to sync UI and Lock Screen
/// state when iOS audio interruptions or headphone disconnects happen.
pub fn set_ios_audio_interrupt_hook(hook: impl Fn(IosAudioEvent) + Send + Sync + 'static) {
    *INTERRUPT_HOOK
        .get_or_init(|| Mutex::new(None))
        .lock() = Some(Arc::new(hook));
}

fn emit_interrupt_hook(ev: IosAudioEvent) {
    if let Some(cb) = INTERRUPT_HOOK
        .get_or_init(|| Mutex::new(None))
        .lock()
        .clone()
    {
        cb(ev);
    }
}

fn wake_active_sink() {
    if let Some(shared) = ACTIVE_SHARED
        .get_or_init(|| Mutex::new(None))
        .lock()
        .clone()
    {
        shared.wake_sink();
    }
}

extern "C" fn on_ios_audio_session_event(kind: i32, sample_rate: u32) {
    if sample_rate > 0 {
        PENDING_RATE_HZ.store(sample_rate, Ordering::Release);
    }
    match kind {
        // Interruption began (call, Siri, alarm)
        1 => {
            if let Some(shared) = ACTIVE_SHARED
                .get_or_init(|| Mutex::new(None))
                .lock()
                .clone()
            {
                shared.playing.store(false, Ordering::Release);
                shared.wake_sink();
            }
            emit_interrupt_hook(IosAudioEvent::InterruptPause);
        }
        // Interruption ended with ShouldResume
        2 => {
            REBUILD_REQUESTED.store(true, Ordering::Release);
            wake_active_sink();
            emit_interrupt_hook(IosAudioEvent::InterruptResume);
        }
        // Interruption ended without ShouldResume
        3 => {
            REBUILD_REQUESTED.store(true, Ordering::Release);
            wake_active_sink();
        }
        // Headphones / AirPods unplugged
        4 => {
            if let Some(shared) = ACTIVE_SHARED
                .get_or_init(|| Mutex::new(None))
                .lock()
                .clone()
            {
                shared.playing.store(false, Ordering::Release);
                shared.wake_sink();
            }
            REBUILD_REQUESTED.store(true, Ordering::Release);
            emit_interrupt_hook(IosAudioEvent::RouteUnpluggedPause);
        }
        // Route changed (e.g. speaker <-> Bluetooth 44.1/48 kHz) or media services reset
        5 | 6 => {
            REBUILD_REQUESTED.store(true, Ordering::Release);
            wake_active_sink();
        }
        _ => {}
    }
}

fn build_ios_cpal_stream(
    cons_holder: Arc<Mutex<HeapCons<f32>>>,
    shared: Arc<OutputShared>,
    session_rate: u32,
) -> Result<(cpal::Stream, u32)> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| anyhow::anyhow!("No iOS default audio output device found"))?;

    let def_cfg = device.default_output_config().ok();
    let out_channels = def_cfg
        .as_ref()
        .map(|c| c.channels().clamp(1, 2) as usize)
        .unwrap_or(2);
    let hw_rate = if (8_000..=384_000).contains(&session_rate) {
        session_rate
    } else {
        def_cfg
            .as_ref()
            .map(|c| c.sample_rate().0)
            .unwrap_or(OUTPUT_SAMPLE_RATE)
    };
    let config = cpal::StreamConfig {
        channels: out_channels as u16,
        sample_rate: cpal::SampleRate(hw_rate),
        buffer_size: cpal::BufferSize::Default,
    };

    let mut output = cpal_output::CpalOutput::new(hw_rate, out_channels)?;
    let stream = device.build_output_stream(
        &config,
        move |data: &mut [f32], _| {
            if let Some(mut cons) = cons_holder.try_lock() {
                output.render(&mut cons, &shared, data);
            } else {
                data.fill(0.0);
            }
        },
        |err| tracing::error!("iOS CoreAudio output error: {err}"),
        None,
    )?;
    Ok((stream, hw_rate))
}

pub(super) fn start_ios_sink(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> Result<AudioSinkHandle> {
    unsafe {
        noctune_ios_audio_session_init(on_ios_audio_session_event);
    }

    *ACTIVE_SHARED
        .get_or_init(|| Mutex::new(None))
        .lock() = Some(shared.clone());

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let shared_handle = shared.clone();
    let cons_holder = Arc::new(Mutex::new(cons));

    let thread = std::thread::Builder::new()
        .name("noctune-ios-audio".into())
        .spawn(move || {
            // Do NOT activate AVAudioSession on app launch while idle: activating Playback
            // category would interrupt audio from other apps (podcasts, voice notes) even
            // when the user only opened Noctune to browse. Activate lazily on first Play.
            let mut active_rate: u32 = 0;
            let mut stream_slot: Option<cpal::Stream> = None;
            let mut session_active = false;
            shared.stream_playing.store(false, Ordering::Release);
            let _ = ready_tx.send(Ok(()));

            const IDLE_DEACTIVATE_DELAY: Duration = Duration::from_secs(15);
            let mut paused_since: Option<Instant> = Some(Instant::now() - IDLE_DEACTIVATE_DELAY);

            loop {
                if stop_rx.try_recv().is_ok() {
                    break;
                }

                let keep_active = shared.should_keep_audio_session_active();
                let rebuild = REBUILD_REQUESTED.swap(false, Ordering::AcqRel);

                if rebuild {
                    let latest_rate = {
                        let r = PENDING_RATE_HZ.load(Ordering::Acquire);
                        if r > 0 {
                            r
                        } else {
                            unsafe { noctune_ios_audio_session_sample_rate() }
                        }
                    };
                    if !keep_active {
                        // Drop stale stream while paused without calling AudioOutputUnitStart
                        // against an inactive AVAudioSession; next Play will rebuild cleanly.
                        if stream_slot.is_some() {
                            stream_slot.take();
                            shared.stream_playing.store(false, Ordering::Release);
                            active_rate = 0;
                        }
                    } else if latest_rate != active_rate || stream_slot.is_none() {
                        // Drop old stream BEFORE rebuilding so AudioUnit callback releases cons_holder.
                        stream_slot.take();
                        shared.stream_playing.store(false, Ordering::Release);
                        active_rate = unsafe { noctune_ios_audio_session_activate() };
                        session_active = true;
                        match build_ios_cpal_stream(
                            cons_holder.clone(),
                            shared.clone(),
                            active_rate,
                        ) {
                            Ok((s, rate)) => {
                                active_rate = rate;
                                let _ = s.play();
                                shared.stream_playing.store(true, Ordering::Release);
                                paused_since = None;
                                stream_slot = Some(s);
                            }
                            Err(e) => {
                                tracing::warn!("iOS CoreAudio stream rebuild failed: {e:#}");
                                active_rate = 0;
                            }
                        }
                    }
                }

                if keep_active {
                    paused_since = None;
                    let hw_rate = if !session_active {
                        session_active = true;
                        unsafe { noctune_ios_audio_session_activate() }
                    } else {
                        active_rate
                    };
                    if (hw_rate != active_rate && hw_rate > 0) || stream_slot.is_none() {
                        let target_rate = if hw_rate > 0 {
                            hw_rate
                        } else {
                            unsafe { noctune_ios_audio_session_sample_rate() }
                        };
                        stream_slot.take();
                        shared.stream_playing.store(false, Ordering::Release);
                        match build_ios_cpal_stream(
                            cons_holder.clone(),
                            shared.clone(),
                            target_rate,
                        ) {
                            Ok((s, rate)) => {
                                active_rate = rate;
                                stream_slot = Some(s);
                            }
                            Err(e) => {
                                tracing::warn!("iOS CoreAudio stream start failed: {e:#}");
                                active_rate = 0;
                            }
                        }
                    }
                    if let Some(ref stream) = stream_slot
                        && !shared.stream_playing.load(Ordering::Acquire)
                        && stream.play().is_ok()
                    {
                        shared.stream_playing.store(true, Ordering::Release);
                    }
                    shared.prepare_sink_wait();
                    shared.wait_sink_if_not_signaled(Some(Duration::from_millis(250)));
                } else {
                    let since = *paused_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= IDLE_DEACTIVATE_DELAY {
                        if let Some(ref stream) = stream_slot
                            && shared.stream_playing.load(Ordering::Acquire)
                        {
                            let _ = stream.pause();
                            shared.stream_playing.store(false, Ordering::Release);
                        }
                        if session_active {
                            unsafe { noctune_ios_audio_session_deactivate() };
                            session_active = false;
                        }
                        // Sleep indefinitely with 0% CPU until Play, Stop, or AVAudioSession event.
                        shared.prepare_sink_wait();
                        if stop_rx.try_recv().is_ok() {
                            break;
                        }
                        if !shared.should_keep_audio_session_active()
                            && !REBUILD_REQUESTED.load(Ordering::Acquire)
                        {
                            shared.wait_sink_if_not_signaled(None);
                        }
                    } else {
                        shared.prepare_sink_wait();
                        shared.wait_sink_if_not_signaled(Some(Duration::from_millis(250)));
                    }
                }
            }

            shared.stream_playing.store(false, Ordering::Release);
            drop(stream_slot);
            if session_active {
                unsafe { noctune_ios_audio_session_deactivate() };
            }
        })?;

    ready_rx.recv()??;
    Ok(AudioSinkHandle::Cpal {
        stop_tx,
        shared: shared_handle,
        _thread: thread,
    })
}
