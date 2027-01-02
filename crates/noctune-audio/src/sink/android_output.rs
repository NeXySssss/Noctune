#[cfg(target_os = "android")]
use super::{
    cpal_output::CpalOutput, render_audio_block_blocking, AudioSinkHandle, ConsReturnGuard,
    OutputShared,
};
use crate::dsp::OUTPUT_SAMPLE_RATE;
#[cfg(target_os = "android")]
use anyhow::{Context, Result};
#[cfg(target_os = "android")]
use jni::objects::{GlobalRef, JFloatArray, JMethodID, JObject, JShortArray, JValue};
#[cfg(target_os = "android")]
use jni::signature::{Primitive, ReturnType};
#[cfg(target_os = "android")]
use jni::sys::jint;
#[cfg(target_os = "android")]
use jni::JNIEnv;
#[cfg(target_os = "android")]
use ringbuf::traits::{Observer, Split};
#[cfg(target_os = "android")]
use ringbuf::HeapCons;
#[cfg(target_os = "android")]
use parking_lot::Mutex;
#[cfg(target_os = "android")]
use std::sync::atomic::Ordering;
#[cfg(target_os = "android")]
use std::sync::mpsc::{channel, sync_channel, TryRecvError};
#[cfg(target_os = "android")]
use std::sync::Arc;
#[cfg(target_os = "android")]
use std::time::{Duration, Instant};

/// Stereo frames rendered per `AudioTrack.write` call (~10.67 ms at 48 kHz).
/// Keeps pause/seek/EQ response crisp while the deep ~160 ms AudioTrack buffer absorbs OS jitter.
#[cfg(target_os = "android")]
const CHUNK_FRAMES: usize = 512;
#[cfg(target_os = "android")]
const CHUNK_SAMPLES: usize = CHUNK_FRAMES * 2;
/// Minimum decoded samples in ringbuf before starting `AudioTrack.play()` after cold start / flush.
#[cfg(target_os = "android")]
const PREFILL_SAMPLES: usize = CHUNK_SAMPLES * 2;
/// Number of chunks pre-written into `AudioTrack`'s FIFO before calling `play()` so `AudioFlinger`
/// never pulls from an empty buffer (`FrmRdy = 0`) on the first hardware period.
#[cfg(target_os = "android")]
const PREWRITE_CHUNKS: usize = 2;
/// Target AudioTrack buffer duration (ms) for jitter-free music playback & deep-buffer routing.
const TARGET_BUFFER_MS: usize = 160;

#[cfg(target_os = "android")]
const STREAM_MUSIC: jint = 3;
#[cfg(target_os = "android")]
const USAGE_MEDIA: jint = 1;
#[cfg(target_os = "android")]
const CONTENT_TYPE_MUSIC: jint = 2;
#[cfg(target_os = "android")]
const ENCODING_PCM_16BIT: jint = 2;
#[cfg(target_os = "android")]
const ENCODING_PCM_FLOAT: jint = 4;
#[cfg(target_os = "android")]
const CHANNEL_OUT_STEREO: jint = 12;
#[cfg(target_os = "android")]
const MODE_STREAM: jint = 1;
#[cfg(target_os = "android")]
const PERFORMANCE_MODE_NONE: jint = 0;
#[cfg(target_os = "android")]
const PERFORMANCE_MODE_POWER_SAVING: jint = 2;
#[cfg(target_os = "android")]
const WRITE_BLOCKING: jint = 0;
#[cfg(target_os = "android")]
const STATE_INITIALIZED: jint = 1;
#[cfg(target_os = "android")]
const THREAD_PRIORITY_AUDIO: jint = -16;
#[cfg(target_os = "android")]
const AUDIO_EFFECT_CONTENT_TYPE_MUSIC: jint = 0;
#[cfg(target_os = "android")]
const ACTION_OPEN_EFFECT_SESSION: &str = "android.media.action.OPEN_AUDIO_EFFECT_CONTROL_SESSION";
#[cfg(target_os = "android")]
const ACTION_CLOSE_EFFECT_SESSION: &str = "android.media.action.CLOSE_AUDIO_EFFECT_CONTROL_SESSION";
#[cfg(target_os = "android")]
const EXTRA_AUDIO_SESSION: &str = "android.media.extra.AUDIO_SESSION";
#[cfg(target_os = "android")]
const EXTRA_PACKAGE_NAME: &str = "android.media.extra.PACKAGE_NAME";
#[cfg(target_os = "android")]
const EXTRA_CONTENT_TYPE: &str = "android.media.extra.CONTENT_TYPE";

/// Choose the Android `AudioTrack` sample rate from `AudioTrack.getNativeOutputSampleRate`.
/// Matches 44.1 kHz mixers (e.g. 44.1 kHz HAL / Bluetooth A2DP) directly with our high-precision
/// sinc rate adapter, and defaults to 48 kHz for standard 48 kHz and non-standard/unknown HAL rates.
pub(super) fn select_android_output_rate(native_rate: i32) -> u32 {
    match native_rate {
        44_100 => 44_100,
        48_000 => 48_000,
        _ => OUTPUT_SAMPLE_RATE,
    }
}

/// Compute frame-aligned AudioTrack buffer size (>= 2x min buffer and >= 160 ms).
pub(super) fn compute_audio_track_buffer_bytes(
    sample_rate: u32,
    min_buffer_bytes: i32,
    frame_bytes: usize,
) -> Option<usize> {
    if sample_rate == 0 || min_buffer_bytes <= 0 || frame_bytes == 0 {
        return None;
    }
    let target_frames = (sample_rate as usize).saturating_mul(TARGET_BUFFER_MS) / 1000;
    let target_bytes = target_frames.saturating_mul(frame_bytes);
    let min_bytes = (min_buffer_bytes as usize).saturating_mul(2);
    let raw = target_bytes.max(min_bytes).max(frame_bytes);
    Some(raw.div_ceil(frame_bytes).saturating_mul(frame_bytes))
}

#[inline]
fn xorshift32(state: &mut u32) -> u32 {
    let mut x = if *state == 0 { 0x9E37_79B9 } else { *state };
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    x
}

#[inline]
fn uniform_unit(state: &mut u32) -> f32 {
    // 24-bit mantissa precision uniform value in [0.0, 1.0)
    (xorshift32(state) >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// Convert interleaved float PCM to 16-bit signed PCM with 1-LSB triangular PDF (TPDF) dithering
/// for rare OEM devices that reject `ENCODING_PCM_FLOAT`.
pub(super) fn dither_f32_to_i16(src: &[f32], dst: &mut [i16], rng_state: &mut u32) {
    for (&s, out) in src.iter().zip(dst.iter_mut()) {
        if !s.is_finite() {
            *out = 0;
            continue;
        }
        let dither = uniform_unit(rng_state) - uniform_unit(rng_state);
        let scaled = s.clamp(-1.0, 1.0) * 32767.0 + dither;
        *out = scaled.round().clamp(-32768.0, 32767.0) as i16;
    }
}

#[cfg(target_os = "android")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrackEncoding {
    Float,
    I16,
}

#[cfg(target_os = "android")]
impl TrackEncoding {
    fn android_const(self) -> jint {
        match self {
            Self::Float => ENCODING_PCM_FLOAT,
            Self::I16 => ENCODING_PCM_16BIT,
        }
    }

    fn frame_bytes(self) -> usize {
        match self {
            Self::Float => 8, // 2 ch * 4 bytes
            Self::I16 => 4,   // 2 ch * 2 bytes
        }
    }

    fn write_signature(self) -> &'static str {
        match self {
            Self::Float => "([FIII)I",
            Self::I16 => "([SIII)I",
        }
    }
}

#[cfg(target_os = "android")]
fn clear_exception(env: &mut JNIEnv) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

#[cfg(target_os = "android")]
fn set_audio_thread_priority(env: &mut JNIEnv) {
    let res = env.call_static_method(
        "android/os/Process",
        "setThreadPriority",
        "(I)V",
        &[JValue::Int(THREAD_PRIORITY_AUDIO)],
    );
    if res.is_err() {
        clear_exception(env);
    }
}

#[cfg(target_os = "android")]
fn query_native_output_sample_rate(env: &mut JNIEnv) -> u32 {
    let rate = env
        .call_static_method(
            "android/media/AudioTrack",
            "getNativeOutputSampleRate",
            "(I)I",
            &[JValue::Int(STREAM_MUSIC)],
        )
        .and_then(|v| v.i());
    match rate {
        Ok(hz) => select_android_output_rate(hz),
        Err(_) => {
            clear_exception(env);
            OUTPUT_SAMPLE_RATE
        }
    }
}

#[cfg(target_os = "android")]
fn probe_audio_track_available(env: &mut JNIEnv) -> Result<()> {
    let min_bytes = env
        .call_static_method(
            "android/media/AudioTrack",
            "getMinBufferSize",
            "(III)I",
            &[
                JValue::Int(OUTPUT_SAMPLE_RATE as jint),
                JValue::Int(CHANNEL_OUT_STEREO),
                JValue::Int(ENCODING_PCM_16BIT),
            ],
        )
        .inspect_err(|_| clear_exception(env))?
        .i()?;
    anyhow::ensure!(
        min_bytes > 0,
        "Android AudioTrack.getMinBufferSize probe failed ({min_bytes})"
    );
    Ok(())
}

#[cfg(target_os = "android")]
fn broadcast_effect_session(
    env: &mut JNIEnv,
    app_ctx: &JObject,
    action: &str,
    session_id: i32,
) {
    if session_id <= 0 {
        return;
    }
    let res = env.with_local_frame(16, |env| -> jni::errors::Result<()> {
        let pkg = env
            .call_method(app_ctx, "getPackageName", "()Ljava/lang/String;", &[])?
            .l()?;
        let action_str = env.new_string(action)?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action_str)],
        )?;
        let k_sess = env.new_string(EXTRA_AUDIO_SESSION)?;
        env.call_method(
            &intent,
            "putExtra",
            "(Ljava/lang/String;I)Landroid/content/Intent;",
            &[JValue::Object(&k_sess), JValue::Int(session_id)],
        )?;
        let k_pkg = env.new_string(EXTRA_PACKAGE_NAME)?;
        env.call_method(
            &intent,
            "putExtra",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&k_pkg), JValue::Object(&pkg)],
        )?;
        let k_ct = env.new_string(EXTRA_CONTENT_TYPE)?;
        env.call_method(
            &intent,
            "putExtra",
            "(Ljava/lang/String;I)Landroid/content/Intent;",
            &[
                JValue::Object(&k_ct),
                JValue::Int(AUDIO_EFFECT_CONTENT_TYPE_MUSIC),
            ],
        )?;
        env.call_method(
            app_ctx,
            "sendBroadcast",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    });
    if let Err(err) = res {
        clear_exception(env);
        tracing::debug!("AudioEffect session broadcast ({action}) skipped: {err}");
    }
}

#[cfg(target_os = "android")]
struct NativeAudioTrack {
    track: GlobalRef,
    pcm_array: GlobalRef,
    write_mid: JMethodID,
    encoding: TrackEncoding,
    session_id: i32,
    effect_session_open: bool,
    dither_rng: u32,
    i16_scratch: Vec<i16>,
    rate_adapter: Option<CpalOutput>,
}

#[cfg(target_os = "android")]
impl NativeAudioTrack {
    fn open(env: &mut JNIEnv) -> Result<Self> {
        // Prefer the active HAL mixer's native sample rate (44.1 or 48 kHz) with 32-bit float
        // + Android deep-buffer music path, falling back to 48 kHz / PCM_16BIT if needed.
        const CONFIGS: [(TrackEncoding, jint); 4] = [
            (TrackEncoding::Float, PERFORMANCE_MODE_POWER_SAVING),
            (TrackEncoding::Float, PERFORMANCE_MODE_NONE),
            (TrackEncoding::I16, PERFORMANCE_MODE_POWER_SAVING),
            (TrackEncoding::I16, PERFORMANCE_MODE_NONE),
        ];

        let preferred_rate = query_native_output_sample_rate(env);
        let rates: [u32; 2] = if preferred_rate != OUTPUT_SAMPLE_RATE {
            [preferred_rate, OUTPUT_SAMPLE_RATE]
        } else {
            [OUTPUT_SAMPLE_RATE, 0]
        };

        let mut last_err = anyhow::anyhow!("No supported Android AudioTrack configuration");
        for rate in rates {
            if rate == 0 {
                continue;
            }
            for (encoding, perf_mode) in CONFIGS {
                match Self::try_open_candidate(env, rate, encoding, perf_mode) {
                    Ok(track) => return Ok(track),
                    Err(err) => {
                        clear_exception(env);
                        tracing::debug!(
                            "AudioTrack candidate (rate={rate}, {encoding:?}, perf={perf_mode}) rejected: {err:#}"
                        );
                        last_err = err;
                    }
                }
            }
        }
        Err(last_err)
    }

    fn release_raw_track(env: &mut JNIEnv, track: &JObject) {
        clear_exception(env);
        if env.call_method(track, "release", "()V", &[]).is_err() {
            clear_exception(env);
        }
    }

    fn try_open_candidate(
        env: &mut JNIEnv,
        target_rate: u32,
        encoding: TrackEncoding,
        perf_mode: jint,
    ) -> Result<Self> {
        let android_enc = encoding.android_const();
        let min_bytes = env
            .call_static_method(
                "android/media/AudioTrack",
                "getMinBufferSize",
                "(III)I",
                &[
                    JValue::Int(target_rate as jint),
                    JValue::Int(CHANNEL_OUT_STEREO),
                    JValue::Int(android_enc),
                ],
            )?
            .i()?;
        let buf_bytes = compute_audio_track_buffer_bytes(
            target_rate,
            min_bytes,
            encoding.frame_bytes(),
        )
        .ok_or_else(|| anyhow::anyhow!("AudioTrack.getMinBufferSize returned {min_bytes}"))?;

        let (track_ref, array_ref, write_mid, session_id, actual_rate) = env.with_local_frame(
            32,
            |env| -> Result<(GlobalRef, GlobalRef, JMethodID, i32, u32)> {
                // AudioAttributes: USAGE_MEDIA + CONTENT_TYPE_MUSIC (defaults to SPATIALIZATION_BEHAVIOR_AUTO)
                let attr_b = env.new_object("android/media/AudioAttributes$Builder", "()V", &[])?;
                let _ = env.call_method(
                    &attr_b,
                    "setUsage",
                    "(I)Landroid/media/AudioAttributes$Builder;",
                    &[JValue::Int(USAGE_MEDIA)],
                )?;
                let _ = env.call_method(
                    &attr_b,
                    "setContentType",
                    "(I)Landroid/media/AudioAttributes$Builder;",
                    &[JValue::Int(CONTENT_TYPE_MUSIC)],
                )?;
                let attrs = env
                    .call_method(&attr_b, "build", "()Landroid/media/AudioAttributes;", &[])?
                    .l()?;

                // AudioFormat: stereo PCM_FLOAT (or PCM_16BIT fallback) at native mixer sample rate
                let fmt_b = env.new_object("android/media/AudioFormat$Builder", "()V", &[])?;
                let _ = env.call_method(
                    &fmt_b,
                    "setEncoding",
                    "(I)Landroid/media/AudioFormat$Builder;",
                    &[JValue::Int(android_enc)],
                )?;
                let _ = env.call_method(
                    &fmt_b,
                    "setSampleRate",
                    "(I)Landroid/media/AudioFormat$Builder;",
                    &[JValue::Int(target_rate as jint)],
                )?;
                let _ = env.call_method(
                    &fmt_b,
                    "setChannelMask",
                    "(I)Landroid/media/AudioFormat$Builder;",
                    &[JValue::Int(CHANNEL_OUT_STEREO)],
                )?;
                let fmt = env
                    .call_method(&fmt_b, "build", "()Landroid/media/AudioFormat;", &[])?
                    .l()?;

                // AudioTrack.Builder: MODE_STREAM + deep-buffer music path + auto-allocated AudioSessionId
                let track_b = env.new_object("android/media/AudioTrack$Builder", "()V", &[])?;
                let _ = env.call_method(
                    &track_b,
                    "setAudioAttributes",
                    "(Landroid/media/AudioAttributes;)Landroid/media/AudioTrack$Builder;",
                    &[JValue::Object(&attrs)],
                )?;
                let _ = env.call_method(
                    &track_b,
                    "setAudioFormat",
                    "(Landroid/media/AudioFormat;)Landroid/media/AudioTrack$Builder;",
                    &[JValue::Object(&fmt)],
                )?;
                let _ = env.call_method(
                    &track_b,
                    "setBufferSizeInBytes",
                    "(I)Landroid/media/AudioTrack$Builder;",
                    &[JValue::Int(buf_bytes as jint)],
                )?;
                let _ = env.call_method(
                    &track_b,
                    "setTransferMode",
                    "(I)Landroid/media/AudioTrack$Builder;",
                    &[JValue::Int(MODE_STREAM)],
                )?;
                let _ = env.call_method(
                    &track_b,
                    "setPerformanceMode",
                    "(I)Landroid/media/AudioTrack$Builder;",
                    &[JValue::Int(perf_mode)],
                )?;
                let track = env
                    .call_method(&track_b, "build", "()Landroid/media/AudioTrack;", &[])?
                    .l()?;

                let state = match env
                    .call_method(&track, "getState", "()I", &[])
                    .and_then(|v| v.i())
                {
                    Ok(s) => s,
                    Err(err) => {
                        Self::release_raw_track(env, &track);
                        return Err(err.into());
                    }
                };
                if state != STATE_INITIALIZED {
                    Self::release_raw_track(env, &track);
                    anyhow::bail!("AudioTrack failed to initialize (state={state})");
                }

                let setup: Result<(GlobalRef, GlobalRef, JMethodID, i32, u32)> = (|| {
                    let session_id = env
                        .call_method(&track, "getAudioSessionId", "()I", &[])?
                        .i()?;
                    let actual_rate = env
                        .call_method(&track, "getSampleRate", "()I", &[])?
                        .i()?
                        .max(1) as u32;

                    // Cache `AudioTrack.write` JMethodID once so hot-path writes do zero JNI reflection
                    // and zero heap allocations on the audio writer thread.
                    let track_cls = env.get_object_class(&track)?;
                    let write_mid = env.get_method_id(
                        &track_cls,
                        "write",
                        encoding.write_signature(),
                    )?;

                    let array_ref = match encoding {
                        TrackEncoding::Float => {
                            let arr = env.new_float_array(CHUNK_SAMPLES as jint)?;
                            env.new_global_ref(arr)?
                        }
                        TrackEncoding::I16 => {
                            let arr = env.new_short_array(CHUNK_SAMPLES as jint)?;
                            env.new_global_ref(arr)?
                        }
                    };
                    let track_ref = env.new_global_ref(&track)?;
                    Ok((track_ref, array_ref, write_mid, session_id, actual_rate))
                })();
                if setup.is_err() {
                    Self::release_raw_track(env, &track);
                }
                setup
            },
        )?;

        let rate_adapter = if actual_rate != OUTPUT_SAMPLE_RATE {
            tracing::info!(
                "Android AudioTrack opened at native {actual_rate} Hz (engine {OUTPUT_SAMPLE_RATE} Hz); engaging blocking sinc rate adapter"
            );
            match CpalOutput::new(actual_rate, 2) {
                Ok(adapter) => Some(adapter),
                Err(err) => {
                    Self::release_raw_track(env, track_ref.as_obj());
                    return Err(err);
                }
            }
        } else {
            None
        };

        tracing::info!(
            "Started native Android AudioTrack sink (rate={actual_rate} Hz, encoding={encoding:?}, perf_mode={perf_mode}, buf_bytes={buf_bytes}, session_id={session_id})"
        );

        Ok(Self {
            track: track_ref,
            pcm_array: array_ref,
            write_mid,
            encoding,
            session_id,
            effect_session_open: false,
            dither_rng: 0x51A7_D17B,
            i16_scratch: if encoding == TrackEncoding::I16 {
                vec![0i16; CHUNK_SAMPLES]
            } else {
                Vec::new()
            },
            rate_adapter,
        })
    }

    fn play(&mut self, env: &mut JNIEnv, app_ctx: &JObject) -> Result<()> {
        if !self.effect_session_open {
            broadcast_effect_session(env, app_ctx, ACTION_OPEN_EFFECT_SESSION, self.session_id);
            self.effect_session_open = true;
        }
        env.call_method(self.track.as_obj(), "play", "()V", &[])
            .inspect_err(|_| clear_exception(env))?;
        Ok(())
    }

    fn pause(&self, env: &mut JNIEnv) {
        if env
            .call_method(self.track.as_obj(), "pause", "()V", &[])
            .is_err()
        {
            clear_exception(env);
        }
    }

    fn flush(&mut self, env: &mut JNIEnv) {
        if env
            .call_method(self.track.as_obj(), "flush", "()V", &[])
            .is_err()
        {
            clear_exception(env);
        }
        if let Some(ref mut adapter) = self.rate_adapter {
            adapter.reset();
        }
    }

    fn render_and_write(
        &mut self,
        env: &mut JNIEnv,
        cons: &mut HeapCons<f32>,
        shared: &OutputShared,
        pcm_buf: &mut [f32; CHUNK_SAMPLES],
    ) -> std::result::Result<(), i32> {
        if let Some(ref mut adapter) = self.rate_adapter {
            adapter.render_blocking(cons, shared, pcm_buf);
        } else {
            render_audio_block_blocking(cons, shared, pcm_buf);
        }
        self.write_pcm(env, pcm_buf, shared)
    }

    fn write_pcm(
        &mut self,
        env: &mut JNIEnv,
        pcm: &[f32],
        shared: &OutputShared,
    ) -> std::result::Result<(), i32> {
        match self.encoding {
            TrackEncoding::Float => {
                let arr: &JFloatArray = self.pcm_array.as_obj().into();
                if env.set_float_array_region(arr, 0, pcm).is_err() {
                    clear_exception(env);
                    return Err(-1);
                }
            }
            TrackEncoding::I16 => {
                dither_f32_to_i16(pcm, &mut self.i16_scratch[..pcm.len()], &mut self.dither_rng);
                let arr: &JShortArray = self.pcm_array.as_obj().into();
                if env
                    .set_short_array_region(arr, 0, &self.i16_scratch[..pcm.len()])
                    .is_err()
                {
                    clear_exception(env);
                    return Err(-1);
                }
            }
        }

        let mut offset = 0usize;
        let mut zero_writes = 0u8;
        while offset < pcm.len() {
            let remaining = (pcm.len() - offset) as jint;
            let args = [
                JValue::Object(self.pcm_array.as_obj()).as_jni(),
                JValue::Int(offset as jint).as_jni(),
                JValue::Int(remaining).as_jni(),
                JValue::Int(WRITE_BLOCKING).as_jni(),
            ];
            // SAFETY: `self.write_mid` was resolved from `self.track`'s `AudioTrack` class with
            // the exact signature (`([FIII)I` or `([SIII)I`) matching `self.pcm_array` and `args`.
            let res = unsafe {
                env.call_method_unchecked(
                    self.track.as_obj(),
                    self.write_mid,
                    ReturnType::Primitive(Primitive::Int),
                    &args,
                )
            };
            let written = match res.and_then(|v| v.i()) {
                Ok(n) => n,
                Err(_) => {
                    clear_exception(env);
                    return Err(-1);
                }
            };
            if written < 0 {
                return Err(written);
            }
            if written == 0 {
                if !shared.playing.load(Ordering::Acquire) {
                    return Ok(());
                }
                zero_writes = zero_writes.saturating_add(1);
                if zero_writes >= 16 {
                    return Err(-1);
                }
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            zero_writes = 0;
            offset += written as usize;
        }
        Ok(())
    }

    fn release(mut self, env: &mut JNIEnv, app_ctx: &JObject) {
        self.pause(env);
        self.flush(env);
        if self.effect_session_open {
            broadcast_effect_session(env, app_ctx, ACTION_CLOSE_EFFECT_SESSION, self.session_id);
            self.effect_session_open = false;
        }
        if env
            .call_method(self.track.as_obj(), "release", "()V", &[])
            .is_err()
        {
            clear_exception(env);
        }
    }
}

#[cfg(target_os = "android")]
fn has_pending_flush(shared: &OutputShared, last_flush_gen: u64) -> bool {
    shared.flush_generation.load(Ordering::Acquire) != last_flush_gen
        || shared.flush_requested.load(Ordering::Acquire)
        || shared.skip_stale_samples.load(Ordering::Acquire) > 0
}

/// Start native Android `AudioTrack` sink (`USAGE_MEDIA`, `CONTENT_TYPE_MUSIC`, 32-bit float PCM,
/// deep-buffer music path, real `AudioSessionId` + `AudioEffect` session broadcasts, and default
/// `SPATIALIZATION_BEHAVIOR_AUTO` so Dolby Atmos / Dirac / SoundAlive / Wavelet work identically
/// to official Yandex Music).
#[cfg(target_os = "android")]
pub(super) fn start_android_sink(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> std::result::Result<AudioSinkHandle, (anyhow::Error, HeapCons<f32>)> {
    const REOPEN_BACKOFF_MS: [u64; 4] = [40, 100, 250, 500];

    let (ready_tx, ready_rx) = sync_channel::<Result<()>>(1);
    let (stop_tx, stop_rx) = channel();
    let shared_handle = shared.clone();
    let cons_slot = Arc::new(Mutex::new(Some(cons)));
    let cons_thread = cons_slot.clone();

    let take_fallback = |slot: &Arc<Mutex<Option<HeapCons<f32>>>>| -> HeapCons<f32> {
        slot.lock()
            .take()
            .unwrap_or_else(|| ringbuf::HeapRb::<f32>::new(4).split().1)
    };

    let thread = match std::thread::Builder::new()
        .name("ym-media-route".into())
        .spawn(move || {
            let Some(raw_cons) = cons_thread.lock().take() else {
                let _ = ready_tx.send(Err(anyhow::anyhow!(
                    "Android audio consumer missing at thread start"
                )));
                return;
            };
            let mut cons_guard = ConsReturnGuard::new(raw_cons, cons_thread.clone());
            let Some(cons) = cons_guard.get_mut() else {
                let _ = ready_tx.send(Err(anyhow::anyhow!(
                    "Android audio consumer unavailable"
                )));
                return;
            };
            let ctx = ndk_context::android_context();
            let vm_ptr = ctx.vm();
            let ctx_ptr = ctx.context();
            if vm_ptr.is_null() || ctx_ptr.is_null() {
                let _ = ready_tx.send(Err(anyhow::anyhow!(
                    "Android context not initialized before starting AudioTrack"
                )));
                return;
            }
            // SAFETY: `ensure_ndk_context` registered process-wide JVM and ApplicationContext GlobalRef.
            let vm = match unsafe { jni::JavaVM::from_raw(vm_ptr.cast()) } {
                Ok(vm) => vm,
                Err(err) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("JavaVM::from_raw failed: {err}")));
                    return;
                }
            };
            let mut env = match vm.attach_current_thread() {
                Ok(env) => env,
                Err(err) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!(
                        "Failed to attach Android audio thread to JVM: {err}"
                    )));
                    return;
                }
            };
            // SAFETY: `ctx_ptr` is a process-wide GlobalRef owned by `NDK_CTX_INIT`; `JObject` does not free it.
            let app_ctx = unsafe { JObject::from_raw(ctx_ptr.cast()) };
            set_audio_thread_priority(&mut env);

            // Fail fast at startup if Android AudioTrack JNI is unavailable, without holding
            // an AudioFlinger deep-buffer track open before playback actually begins.
            if let Err(err) = probe_audio_track_available(&mut env) {
                let _ = ready_tx.send(Err(err));
                return;
            }
            let _ = ready_tx.send(Ok(()));

            let mut backoff_idx = 0usize;
            let mut last_flush_gen = shared.flush_generation.load(Ordering::Acquire);
            let mut pcm_buf = [0.0f32; CHUNK_SAMPLES];

            loop {
                if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                    return;
                }

                // Never hold an AudioFlinger track while idle/stopped before playback begins
                // or after Stop; still drain any paused-seek ringbuf flushes immediately.
                if !shared.playing.load(Ordering::Acquire) {
                    if has_pending_flush(&shared, last_flush_gen) {
                        last_flush_gen = shared.flush_generation.load(Ordering::Acquire);
                        render_audio_block_blocking(cons, &shared, &mut []);
                    }
                    shared.prepare_sink_wait();
                    if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                        return;
                    }
                    if !shared.playing.load(Ordering::Acquire)
                        && !has_pending_flush(&shared, last_flush_gen)
                    {
                        shared.wait_sink_if_not_signaled(None);
                    }
                    continue;
                }

                let mut track = match NativeAudioTrack::open(&mut env) {
                    Ok(t) => {
                        backoff_idx = 0;
                        t
                    }
                    Err(err) => {
                        tracing::warn!("Android AudioTrack open failed: {err:#}");
                        let delay = Duration::from_millis(REOPEN_BACKOFF_MS[backoff_idx]);
                        backoff_idx = (backoff_idx + 1).min(REOPEN_BACKOFF_MS.len() - 1);
                        shared.prepare_sink_wait();
                        if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                            return;
                        }
                        shared.wait_sink_if_not_signaled(Some(delay));
                        continue;
                    }
                };

                let mut track_playing = false;
                let mut has_buffered_audio = false;
                let mut release_for_stop = false;
                shared.stream_playing.store(false, Ordering::Release);

                loop {
                    if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                        shared.stream_playing.store(false, Ordering::Release);
                        track.release(&mut env, &app_ctx);
                        return;
                    }

                    let want_playing = shared.playing.load(Ordering::Acquire);
                    if !want_playing {
                        if track_playing {
                            track.pause(&mut env);
                            track_playing = false;
                            shared.stream_playing.store(false, Ordering::Release);
                            shared.dsp.lock().reset_play_env();
                            shared.decay_spectrum();
                        }
                        if has_pending_flush(&shared, last_flush_gen) {
                            track.flush(&mut env);
                            has_buffered_audio = false;
                            last_flush_gen = shared.flush_generation.load(Ordering::Acquire);
                            render_audio_block_blocking(cons, &shared, &mut []);
                        }
                        if shared.stopped.load(Ordering::Acquire) {
                            // Release AudioTrack & close AudioEffect session cleanly on Stop / queue end.
                            release_for_stop = true;
                            break;
                        }
                        shared.prepare_sink_wait();
                        if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                            track.release(&mut env, &app_ctx);
                            return;
                        }
                        if !shared.playing.load(Ordering::Acquire)
                            && !shared.stopped.load(Ordering::Acquire)
                            && !has_pending_flush(&shared, last_flush_gen)
                        {
                            shared.wait_sink_if_not_signaled(None);
                        }
                        continue;
                    }

                    // Flush stale AudioFlinger buffer & ringbuf on any seek/track-switch boundary.
                    if has_pending_flush(&shared, last_flush_gen) {
                        if track_playing {
                            track.pause(&mut env);
                            track_playing = false;
                            shared.stream_playing.store(false, Ordering::Release);
                        }
                        track.flush(&mut env);
                        has_buffered_audio = false;
                        last_flush_gen = shared.flush_generation.load(Ordering::Acquire);
                        shared.dsp.lock().reset_play_env();
                        render_audio_block_blocking(cons, &shared, &mut []);
                    }

                    if !track_playing {
                        if !has_buffered_audio {
                            // Wait cleanly for decoded PCM instead of flooding AudioTrack with
                            // 160 ms of silence on slow network seeks/loads.
                            let wait_start = Instant::now();
                            let mut aborted = false;
                            let mut recheck = false;
                            loop {
                                if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                                    aborted = true;
                                    break;
                                }
                                if !shared.playing.load(Ordering::Acquire)
                                    || has_pending_flush(&shared, last_flush_gen)
                                {
                                    recheck = true;
                                    break;
                                }
                                let avail = cons.occupied_len();
                                if avail >= PREFILL_SAMPLES
                                    || (avail > 0 && wait_start.elapsed() >= Duration::from_millis(16))
                                {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(2));
                            }
                            if aborted {
                                shared.stream_playing.store(false, Ordering::Release);
                                track.release(&mut env, &app_ctx);
                                return;
                            }
                            if recheck {
                                continue;
                            }

                            // Pre-fill AudioTrack's FIFO before `play()` so AudioFlinger starts
                            // with `FrmRdy > 0` and fade-in begins on the first real audio frame.
                            shared.dsp.lock().reset_play_env();
                            let mut write_failed = false;
                            for idx in 0..PREWRITE_CHUNKS {
                                if idx > 0 && cons.occupied_len() < CHUNK_SAMPLES {
                                    break;
                                }
                                if has_pending_flush(&shared, last_flush_gen)
                                    || !shared.playing.load(Ordering::Acquire)
                                {
                                    recheck = true;
                                    break;
                                }
                                if let Err(code) = track.render_and_write(
                                    &mut env,
                                    cons,
                                    &shared,
                                    &mut pcm_buf,
                                ) {
                                    tracing::warn!(
                                        "Android AudioTrack pre-write failed (code={code}); recreating AudioTrack"
                                    );
                                    write_failed = true;
                                    break;
                                }
                            }
                            if write_failed {
                                break;
                            }
                            if recheck {
                                continue;
                            }
                        } else {
                            // Quick Pause -> Resume: AudioFlinger still holds buffered frames.
                            shared.dsp.lock().reset_play_env();
                        }

                        if !shared.playing.load(Ordering::Acquire)
                            || has_pending_flush(&shared, last_flush_gen)
                        {
                            continue;
                        }
                        if let Err(err) = track.play(&mut env, &app_ctx) {
                            tracing::warn!("Android AudioTrack.play() failed: {err:#}");
                            break;
                        }
                        track_playing = true;
                        has_buffered_audio = true;
                        shared.stream_playing.store(true, Ordering::Release);
                    }

                    if has_pending_flush(&shared, last_flush_gen) {
                        continue;
                    }

                    if let Err(code) =
                        track.render_and_write(&mut env, cons, &shared, &mut pcm_buf)
                    {
                        tracing::warn!(
                            "Android AudioTrack.write() failed (code={code}); recreating AudioTrack"
                        );
                        break;
                    }
                }

                shared.stream_playing.store(false, Ordering::Release);
                track.release(&mut env, &app_ctx);

                if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                    return;
                }
                if release_for_stop {
                    backoff_idx = 0;
                    continue;
                }
                let delay = Duration::from_millis(REOPEN_BACKOFF_MS[backoff_idx]);
                backoff_idx = (backoff_idx + 1).min(REOPEN_BACKOFF_MS.len() - 1);
                shared.prepare_sink_wait();
                if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                    return;
                }
                shared.wait_sink_if_not_signaled(Some(delay));
            }
        }) {
        Ok(thread) => thread,
        Err(err) => return Err((err.into(), take_fallback(&cons_slot))),
    };

    match ready_rx
        .recv()
        .context("Android AudioTrack thread exited before signaling readiness")
        .and_then(|r| r)
    {
        Ok(()) => Ok(AudioSinkHandle::Android {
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

#[cfg(test)]
mod tests {
    use super::{
        compute_audio_track_buffer_bytes, dither_f32_to_i16, select_android_output_rate,
    };
    use crate::dsp::OUTPUT_SAMPLE_RATE;

    #[test]
    fn select_android_output_rate_picks_valid_hardware_mixer_rate() {
        assert_eq!(select_android_output_rate(44_100), 44_100);
        assert_eq!(select_android_output_rate(48_000), 48_000);
        assert_eq!(select_android_output_rate(0), OUTPUT_SAMPLE_RATE);
        assert_eq!(select_android_output_rate(-1), OUTPUT_SAMPLE_RATE);
        assert_eq!(select_android_output_rate(96_000), OUTPUT_SAMPLE_RATE);
    }

    #[test]
    fn buffer_sizing_enforces_deep_buffer_and_frame_alignment() {
        // Reject invalid parameters
        assert_eq!(compute_audio_track_buffer_bytes(0, 4096, 8), None);
        assert_eq!(compute_audio_track_buffer_bytes(48_000, -2, 8), None);
        assert_eq!(compute_audio_track_buffer_bytes(48_000, 4096, 0), None);

        // 48 kHz float stereo (8 B/frame): 160 ms = 7680 frames = 61440 bytes
        let b = compute_audio_track_buffer_bytes(48_000, 8192, 8).unwrap();
        assert_eq!(b, 61_440);
        assert_eq!(b % 8, 0);

        // Large min buffer (e.g. Bluetooth / high-latency HAL) scales to >= 2x min and stays aligned
        let b_large = compute_audio_track_buffer_bytes(48_000, 40_003, 8).unwrap();
        assert!(b_large >= 80_006);
        assert_eq!(b_large % 8, 0);
    }

    #[test]
    fn tpdf_dither_keeps_bounds_and_handles_non_finite_samples() {
        let input = [0.0f32, 1.0, -1.0, 2.5, -2.5, f32::NAN, f32::INFINITY, 0.5];
        let mut out = [0i16; 8];
        let mut rng = 12345u32;
        dither_f32_to_i16(&input, &mut out, &mut rng);

        assert!(out[0].abs() <= 1, "zero input dithered within +-1 LSB: {}", out[0]);
        assert!(out[1] >= 32765);
        assert!(out[2] <= -32765);
        assert!(out[3] >= 32765);
        assert!(out[4] <= -32765);
        assert_eq!(out[5], 0);
        assert_eq!(out[6], 0);
        assert!((out[7] - 16384).abs() <= 2);
    }
}
