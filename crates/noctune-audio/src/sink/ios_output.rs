#![cfg(target_os = "ios")]

use super::{cpal_output, AudioSinkHandle, OutputShared};
use crate::dsp::OUTPUT_SAMPLE_RATE;
use anyhow::Result;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use ringbuf::traits::Split;
use ringbuf::HeapCons;
use std::sync::atomic::{AtomicBool, Ordering};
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
static INTERRUPT_BEGAN: AtomicBool = AtomicBool::new(false);
static SESSION_INTERRUPTED: AtomicBool = AtomicBool::new(false);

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

fn clear_active_shared(target: &Arc<OutputShared>) {
    if let Some(slot) = ACTIVE_SHARED.get() {
        let mut guard = slot.lock();
        if guard
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, target))
        {
            *guard = None;
        }
    }
}

extern "C" fn on_ios_audio_session_event(kind: i32, _sample_rate: u32) {
    match kind {
        // Interruption began (call, Siri, alarm)
        1 => {
            SESSION_INTERRUPTED.store(true, Ordering::Release);
            INTERRUPT_BEGAN.store(true, Ordering::Release);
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
            SESSION_INTERRUPTED.store(false, Ordering::Release);
            REBUILD_REQUESTED.store(true, Ordering::Release);
            wake_active_sink();
            emit_interrupt_hook(IosAudioEvent::InterruptResume);
        }
        // Interruption ended without ShouldResume
        3 => {
            SESSION_INTERRUPTED.store(false, Ordering::Release);
            REBUILD_REQUESTED.store(true, Ordering::Release);
            wake_active_sink();
        }
        // Headphones / AirPods unplugged
        4 => {
            REBUILD_REQUESTED.store(true, Ordering::Release);
            if let Some(shared) = ACTIVE_SHARED
                .get_or_init(|| Mutex::new(None))
                .lock()
                .clone()
            {
                shared.playing.store(false, Ordering::Release);
                shared.wake_sink();
            }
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
            .map(|c| c.sample_rate())
            .unwrap_or(OUTPUT_SAMPLE_RATE)
    };
    let config = cpal::StreamConfig {
        channels: out_channels as u16,
        sample_rate: hw_rate,
        buffer_size: cpal::BufferSize::Default,
    };

    let mut output = cpal_output::CpalOutput::new(hw_rate, out_channels)?;
    let stream = device.build_output_stream(
        config,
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
) -> std::result::Result<AudioSinkHandle, (anyhow::Error, HeapCons<f32>)> {
    unsafe {
        noctune_ios_audio_session_init(on_ios_audio_session_event);
    }

    *ACTIVE_SHARED
        .get_or_init(|| Mutex::new(None))
        .lock() = Some(shared.clone());

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let shared_handle = shared.clone();
    let cons_slot = Arc::new(Mutex::new(Some(cons)));
    let cons_thread = cons_slot.clone();

    let take_fallback = |slot: &Arc<Mutex<Option<HeapCons<f32>>>>| -> HeapCons<f32> {
        slot.lock()
            .take()
            .unwrap_or_else(|| ringbuf::HeapRb::<f32>::new(4).split().1)
    };

    let Some(raw_cons) = cons_thread.lock().take() else {
        clear_active_shared(&shared_handle);
        return Err((
            anyhow::anyhow!("iOS audio consumer missing at sink start"),
            take_fallback(&cons_slot),
        ));
    };
    let cons_holder = Arc::new(Mutex::new(raw_cons));
    let cons_holder_thread = cons_holder.clone();

    let thread = match std::thread::Builder::new()
        .name("noctune-ios-audio".into())
        .spawn(move || {
            let cons_holder = cons_holder_thread;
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

                let interrupted = INTERRUPT_BEGAN.swap(false, Ordering::AcqRel);
                let rebuild = REBUILD_REQUESTED.swap(false, Ordering::AcqRel);
                if interrupted || rebuild {
                    // Drop the old stream before rebuilding so the AudioUnit releases `cons_holder`,
                    // and invalidate session state so interruption recovery, route changes, and
                    // media services resets always re-activate and rebuild even at the same rate.
                    stream_slot.take();
                    shared.stream_playing.store(false, Ordering::Release);
                    session_active = false;
                    active_rate = 0;
                    if interrupted {
                        paused_since = Some(Instant::now());
                    }
                }

                if shared.playing.load(Ordering::Acquire)
                    && SESSION_INTERRUPTED.load(Ordering::Acquire)
                {
                    // User explicitly started/resumed playback — do not stay suppressed if iOS
                    // missed delivering AVAudioSessionInterruptionTypeEnded.
                    SESSION_INTERRUPTED.store(false, Ordering::Release);
                }
                let keep_active = shared.should_keep_audio_session_active()
                    && !SESSION_INTERRUPTED.load(Ordering::Acquire);

                if keep_active {
                    paused_since = None;
                    let hw_rate = if !session_active {
                        let activated_rate = unsafe { noctune_ios_audio_session_activate() };
                        if activated_rate == 0 {
                            tracing::warn!(
                                "iOS AVAudioSession activation failed; will retry"
                            );
                            active_rate = 0;
                            0
                        } else {
                            session_active = true;
                            activated_rate
                        }
                    } else {
                        active_rate
                    };
                    if session_active
                        && ((hw_rate != active_rate && hw_rate > 0) || stream_slot.is_none())
                    {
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
                    if session_active
                        && !shared.stream_playing.load(Ordering::Acquire)
                        && let Some(ref stream) = stream_slot
                    {
                        match stream.play() {
                            Ok(()) => shared.stream_playing.store(true, Ordering::Release),
                            Err(e) => tracing::warn!("iOS CoreAudio stream play failed: {e:#}"),
                        }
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
                        let wait_keep_active = shared.should_keep_audio_session_active()
                            && !SESSION_INTERRUPTED.load(Ordering::Acquire);
                        if !wait_keep_active
                            && !REBUILD_REQUESTED.load(Ordering::Acquire)
                            && !INTERRUPT_BEGAN.load(Ordering::Acquire)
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
            if let Ok(recovered) = Arc::try_unwrap(cons_holder) {
                *cons_thread.lock() = Some(recovered.into_inner());
            }
            clear_active_shared(&shared);
        }) {
        Ok(thread) => thread,
        Err(err) => {
            clear_active_shared(&shared_handle);
            let recovered = Arc::try_unwrap(cons_holder)
                .ok()
                .map(|m| m.into_inner())
                .unwrap_or_else(|| take_fallback(&cons_slot));
            return Err((err.into(), recovered));
        }
    };

    match ready_rx.recv().map_err(anyhow::Error::from).and_then(|r| r) {
        Ok(()) => Ok(AudioSinkHandle::Cpal {
            stop_tx,
            shared: shared_handle,
            cons_slot,
            thread: Some(thread),
        }),
        Err(err) => {
            let _ = stop_tx.send(());
            shared_handle.wake_sink();
            let _ = thread.join();
            Err((err, take_fallback(&cons_slot)))
        }
    }
}
