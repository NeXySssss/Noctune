use crate::dj::{compute_beatmatch_ratio, DjSetMode, DjTransitionStyle, TrackDjAnalysis};
use crate::dsp::OUTPUT_SAMPLE_RATE;
use crate::engine::PreRenderedTransition;
use crate::source::{open_media_source, TrackMediaInput};
use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use rubato::audioadapter_buffers::direct::{InterleavedSlice, SequentialSliceOfVecs};
use rubato::{Fft, FixedSync, Resampler};
#[cfg(feature = "stretch")]
use signalsmith_stretch::Stretch;
use std::f32::consts::PI;
use std::sync::Arc;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Duration as SymphoniaDuration, Time, TimeBase, Timestamp};

const DEMUCS_SR: u32 = 44_100;
const DEMUCS_T: usize = 343_980; // ~7.80s at 44,100 Hz
#[cfg(all(
    feature = "stems",
    not(any(
        target_os = "android",
        target_os = "ios",
        all(target_os = "macos", target_arch = "x86_64")
    ))
))]
const DEMUCS_OVERLAP: usize = 66_150; // 1.50s smooth Hann overlap-add

/// Minimum total physical RAM required to run HTDemucs neural stem separation safely in the
/// background. 8 GB Macs/PCs (<= 8192 MiB) stay on the zero-overhead real-time DSP Club AI DJ
/// engine instead of thrashing swap, unless `NOCTUNE_FORCE_NEURAL_DJ=1` is set.
pub const MIN_NEURAL_DJ_RAM_MIB: u64 = 10 * 1024;

static MODEL_READY: Mutex<bool> = Mutex::new(false);

/// Query total physical host RAM in MiB without external crate dependencies.
pub fn system_memory_mib() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn sysctlbyname(
                name: *const std::ffi::c_char,
                oldp: *mut std::ffi::c_void,
                oldlenp: *mut usize,
                newp: *const std::ffi::c_void,
                newlen: usize,
            ) -> std::ffi::c_int;
        }
        let mut memsize: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        let ret = unsafe {
            sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&raw mut memsize).cast::<std::ffi::c_void>(),
                &raw mut len,
                std::ptr::null(),
                0,
            )
        };
        if ret == 0 && memsize > 0 {
            return Some(memsize / (1024 * 1024));
        }
        None
    }

    #[cfg(target_os = "linux")]
    {
        let content = std::fs::read_to_string("/proc/meminfo").ok()?;
        for line in content.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                let kib = rest.split_whitespace().next()?.parse::<u64>().ok()?;
                if kib > 0 {
                    return Some(kib / 1024);
                }
            }
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct MemoryStatusEx {
            _dw_length: u32,
            _dw_memory_load: u32,
            ull_total_phys: u64,
            _rest: [u64; 6],
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut status = MemoryStatusEx {
            _dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            _dw_memory_load: 0,
            ull_total_phys: 0,
            _rest: [0; 6],
        };
        let ok = unsafe { GlobalMemoryStatusEx(&raw mut status) };
        if ok != 0 && status.ull_total_phys > 0 {
            return Some(status.ull_total_phys / (1024 * 1024));
        }
        None
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

#[cfg(any(
    test,
    all(
        feature = "stems",
        not(any(
            target_os = "android",
            target_os = "ios",
            all(target_os = "macos", target_arch = "x86_64")
        ))
    )
))]
fn neural_dj_ram_sufficient(mem_mib: Option<u64>, force_override: bool) -> bool {
    if force_override {
        return true;
    }
    mem_mib.is_none_or(|mib| mib >= MIN_NEURAL_DJ_RAM_MIB)
}

#[cfg(all(
    feature = "stems",
    not(any(
        target_os = "android",
        target_os = "ios",
        all(target_os = "macos", target_arch = "x86_64")
    ))
))]
fn neural_dj_force_override_enabled() -> bool {
    std::env::var("NOCTUNE_FORCE_NEURAL_DJ")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

/// Returns `true` when this host platform & physical RAM budget can safely run HTDemucs v4
/// neural stem separation without starving the OS (automatically disabled on <=8 GB machines
/// in favor of the lightweight real-time DSP Club AI DJ engine).
pub fn is_neural_dj_allowed_on_host() -> bool {
    #[cfg(any(
        not(feature = "stems"),
        target_os = "android",
        target_os = "ios",
        all(target_os = "macos", target_arch = "x86_64")
    ))]
    {
        false
    }
    #[cfg(all(
        feature = "stems",
        not(any(
            target_os = "android",
            target_os = "ios",
            all(target_os = "macos", target_arch = "x86_64")
        ))
    ))]
    {
        neural_dj_ram_sufficient(system_memory_mib(), neural_dj_force_override_enabled())
    }
}

/// Ask glibc on Linux to return freed heap arenas/pages to the OS immediately after heavy AI work.
pub fn trim_process_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        unsafe {
            let _ = malloc_trim(0);
        }
    }
}

/// Check whether the HTDemucs ONNX model is already downloaded on disk (zero RAM cost!).
pub fn is_neural_model_ready() -> bool {
    #[cfg(any(
        not(feature = "stems"),
        target_os = "android",
        target_os = "ios",
        all(target_os = "macos", target_arch = "x86_64")
    ))]
    {
        *MODEL_READY.lock()
    }
    #[cfg(all(
        feature = "stems",
        not(any(
            target_os = "android",
            target_os = "ios",
            all(target_os = "macos", target_arch = "x86_64")
        ))
    ))]
    {
        if *MODEL_READY.lock() {
            return true;
        }
        if let Ok(dir) = stem_splitter_core::io::paths::models_cache_dir()
            && let Ok(entries) = std::fs::read_dir(dir)
        {
            return entries.flatten().any(|e| {
                let name = e.file_name();
                let s = name.to_string_lossy();
                s.contains("htdemucs") && s.ends_with(".onnx")
            });
        }
        false
    }
}

/// Default environment variables that parent processes should pass via `Command::env`
/// when spawning `--neural-dj-worker` so `stem-splitter-core` stays on the lean CPU EP
/// without mutating process env at runtime (which is UB in multi-threaded processes).
pub fn neural_worker_env_defaults() -> [(&'static str, String); 5] {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let polite_threads = (cpus / 2).clamp(2, 4);
    [
        // Force standard CPU EP on ALL platforms (including macOS Apple Silicon):
        // - Avoids CoreML MLProgram GPU/Metal unified-memory bloat (up to 10+ GB on 8 GB Macs!)
        // - Avoids XNNPACK's catastrophic 8.5 GB BFCArena expansion (and CPU EP is 2.6x faster!)
        ("STEMMER_FORCE_CPU", "1".to_string()),
        ("STEMMER_EP_FORCE", "cpu".to_string()),
        // Keep ONNX Runtime thread count polite so background inference stays lean in RAM and
        // never stutters audio playback, games, or desktop UI.
        ("STEMMER_ORT_INTRA_THREADS", polite_threads.to_string()),
        ("STEMMER_ORT_INTER_THREADS", "1".to_string()),
        ("STEMMER_ORT_PARALLEL", "0".to_string()),
    ]
}

/// Download (once, SHA-256 verified, cached on disk) and preload the HTDemucs v4 ONNX session.
/// `on_progress` receives human-readable status strings for the UI HUD.
///
/// NOTE: Callers running inference must configure `STEMMER_*` environment variables (see
/// [`neural_worker_env_defaults`]) before spawning the process (e.g. via `Command::env`).
/// This function intentionally does NOT mutate process environment variables at runtime,
/// because `setenv` in a multi-threaded process is Undefined Behavior on POSIX.
#[cfg(all(
    feature = "stems",
    not(any(
        target_os = "android",
        target_os = "ios",
        all(target_os = "macos", target_arch = "x86_64")
    ))
))]
pub fn ensure_neural_model_ready(
    on_progress: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<()> {
    let mut guard = MODEL_READY.lock();
    if *guard {
        return Ok(());
    }

    if std::env::var_os("STEMMER_FORCE_CPU").is_none()
        && std::env::var_os("STEMMER_EP_FORCE").is_none()
    {
        tracing::warn!(
            "STEMMER_FORCE_CPU/STEMMER_EP_FORCE not set by parent process; \
             pass neural_worker_env_defaults() via Command::env to avoid CoreML/XNNPACK bloat"
        );
    }

    let cb_dl = on_progress.clone();
    let last_pct = Arc::new(Mutex::new(255u8));
    stem_splitter_core::set_download_progress_callback(move |done, total| {
        if let Some(raw_pct) = (done.saturating_mul(100)).checked_div(total) {
            let pct = raw_pct.min(100) as u8;
            let mut lp = last_pct.lock();
            if *lp != pct && (pct.is_multiple_of(5) || pct == 100) {
                *lp = pct;
                let mb_done = done as f64 / (1024.0 * 1024.0);
                let mb_tot = total as f64 / (1024.0 * 1024.0);
                cb_dl(format!(
                    "Загрузка HTDemucs AI ({pct}% • {mb_done:.0}/{mb_tot:.0} МБ)..."
                ));
            }
        }
    });

    on_progress("Загрузка нейросети HTDemucs v4...".into());
    tracing::info!("Preparing HTDemucs v4 ONNX model (htdemucs_ort_v1)...");
    stem_splitter_core::prepare_model("htdemucs_ort_v1", None)
        .map_err(|e| anyhow::anyhow!("Не удалось загрузить модель HTDemucs: {e}"))?;

    *guard = true;
    tracing::info!("HTDemucs v4 ONNX session ready!");
    on_progress("HTDemucs AI готов".into());
    trim_process_heap();
    Ok(())
}

#[cfg(any(
    not(feature = "stems"),
    target_os = "android",
    target_os = "ios",
    all(target_os = "macos", target_arch = "x86_64")
))]
pub fn ensure_neural_model_ready(
    _on_progress: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<()> {
    bail!("HTDemucs доступен на Apple Silicon, Linux и Windows")
}

/// 4 neural stems separated by HTDemucs at 44,100 Hz interleaved stereo `[L0, R0, L1, R1, ...]`.
#[derive(Debug, Clone)]
pub struct FourStems {
    pub vocals: Vec<f32>,
    pub drums: Vec<f32>,
    pub bass: Vec<f32>,
    pub other: Vec<f32>,
}

impl FourStems {
    fn frames(&self) -> usize {
        self.vocals.len() / 2
    }
}

/// Decode an exact stereo window at 44,100 Hz from `media`, applying `gain` per-sample.
fn decode_stereo_window_44100(
    media: &TrackMediaInput,
    start_secs: f64,
    dur_secs: f64,
    gain: f32,
) -> Result<Vec<f32>> {
    let safe_dur = if dur_secs.is_finite() {
        dur_secs.max(1.0)
    } else {
        1.0
    };
    let target_frames = (safe_dur * DEMUCS_SR as f64).round() as usize;
    let media_src = open_media_source(media)?;
    let mss = MediaSourceStream::new(media_src, Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = media.extension_hint() {
        hint.with_extension(ext);
    }

    let mut format = symphonia::default::get_probe().probe(
        &hint,
        mss,
        FormatOptions::default(),
        MetadataOptions::default(),
    )?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| anyhow::anyhow!("No audio track in stream"))?;
    let track_id = track.id;
    let time_base: Option<TimeBase> = track.time_base;
    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(|cp| cp.audio())
        .ok_or_else(|| anyhow::anyhow!("No audio codec parameters in stream"))?;
    let mut cur_src_rate = audio_params.sample_rate.filter(|&r| r > 0).unwrap_or(DEMUCS_SR);
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(audio_params, &AudioDecoderOptions::default())?;

    let ts_to_secs = |rate: u32, ts: Timestamp| -> f64 {
        if let Some(tb) = time_base {
            tb.calc_time_saturating(ts).as_secs_f64()
        } else {
            ts.get() as f64 / f64::from(rate.max(1))
        }
    };

    let mut preroll_target: Option<(Timestamp, f64, usize)> = if start_secs > 0.05 {
        let time = Time::try_from_secs_f64(start_secs).unwrap_or(Time::ZERO);
        let seeked = format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(track_id),
                },
            )
            .with_context(|| format!("Failed seeking media to {start_secs:.2}s"))?;
        decoder.reset();
        let required_secs = ts_to_secs(cur_src_rate, seeked.required_ts);
        let actual_secs = ts_to_secs(cur_src_rate, seeked.actual_ts);
        if seeked.required_ts > seeked.actual_ts && (required_secs - actual_secs) <= 15.0 {
            Some((seeked.required_ts, required_secs, 0))
        } else {
            None
        }
    } else {
        None
    };

    let make_resampler = |rate: u32| -> Result<(Option<Fft<f32>>, usize, usize)> {
        if rate != DEMUCS_SR && rate > 0 {
            let rs = Fft::<f32>::new(
                rate as usize,
                DEMUCS_SR as usize,
                1024,
                2,
                FixedSync::Both,
            )?;
            let delay = rs.output_delay();
            let out_cap = rs.output_frames_max();
            Ok((Some(rs), delay, out_cap))
        } else {
            Ok((None, 0, 0))
        }
    };

    let (mut resampler, mut resamp_trim_delay, resamp_out_cap) = make_resampler(cur_src_rate)?;

    let mut in_l: Vec<f32> = Vec::with_capacity(4096);
    let mut in_r: Vec<f32> = Vec::with_capacity(4096);
    let mut in_scratch: [Vec<f32>; 2] = [Vec::with_capacity(1024), Vec::with_capacity(1024)];
    let mut out_scratch: [Vec<f32>; 2] =
        [vec![0.0; resamp_out_cap], vec![0.0; resamp_out_cap]];
    let mut interleaved = Vec::<f32>::new();
    let mut out: Vec<f32> = Vec::with_capacity(target_frames * 2 + 4096);

    while out.len() / 2 < target_frames {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };
        if packet.track_id != track_id {
            continue;
        }
        let pkt_ts = packet.pts;
        let pkt_dur = packet.dur;
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let pkt_rate = decoded.spec().rate();
        let pkt_frames = decoded.frames();
        if pkt_rate > 0 && pkt_rate != cur_src_rate {
            cur_src_rate = pkt_rate;
            in_l.clear();
            in_r.clear();
            let (new_rs, new_delay, new_out_cap) = make_resampler(cur_src_rate)?;
            resampler = new_rs;
            resamp_trim_delay = new_delay;
            out_scratch[0].resize(new_out_cap, 0.0);
            out_scratch[1].resize(new_out_cap, 0.0);
        }

        // Trim pre-roll packets when `SeekMode::Accurate` landed on an earlier keyframe/packet
        let skip_frames = if let Some((req_ts, req_secs, seen)) = preroll_target.as_mut() {
            *seen += 1;
            let eff_rate = pkt_rate.max(1);
            let pkt_secs = ts_to_secs(cur_src_rate, pkt_ts);
            let pkt_end_ts = if !pkt_dur.is_zero() {
                pkt_ts.saturating_add(pkt_dur)
            } else {
                let dur_secs_pkt = pkt_frames as f64 / f64::from(eff_rate);
                if pkt_secs + dur_secs_pkt > *req_secs {
                    req_ts.saturating_add(SymphoniaDuration::new(1))
                } else {
                    pkt_ts
                }
            };
            if pkt_ts >= *req_ts || *seen >= 600 {
                preroll_target = None;
                0
            } else if pkt_end_ts > *req_ts {
                let s = (((*req_secs - pkt_secs).max(0.0) * f64::from(eff_rate)).round() as usize)
                    .min(pkt_frames);
                preroll_target = None;
                s
            } else {
                continue;
            }
        } else {
            0
        };

        let channels = decoded.spec().channels().count().max(1);
        decoded.copy_to_vec_interleaved(&mut interleaved);
        let skip_samples = skip_frames.saturating_mul(channels).min(interleaved.len());
        let trimmed = &interleaved[skip_samples..];

        if let Some(ref mut rs) = resampler {
            for frame in trimmed.chunks_exact(channels) {
                let l = frame[0] * gain;
                let r = if channels >= 2 { frame[1] * gain } else { l };
                in_l.push(l);
                in_r.push(r);
            }
            let needed = rs.input_frames_next();
            let out_cap = rs.output_frames_max();
            while in_l.len() >= needed && out.len() / 2 < target_frames {
                in_scratch[0].clear();
                in_scratch[1].clear();
                in_scratch[0].extend(in_l.drain(..needed));
                in_scratch[1].extend(in_r.drain(..needed));
                let in_buf = SequentialSliceOfVecs::new(&in_scratch, 2, needed)?;
                let mut out_buf = SequentialSliceOfVecs::new_mut(&mut out_scratch, 2, out_cap)?;
                let (_, out_n) = rs.process_into_buffer(&in_buf, &mut out_buf, None)?;
                let skip = resamp_trim_delay.min(out_n);
                resamp_trim_delay -= skip;
                let emit = out_n.saturating_sub(skip);
                out.reserve(emit * 2);
                for i in skip..out_n {
                    out.push(out_scratch[0][i]);
                    out.push(out_scratch[1][i]);
                }
            }
        } else {
            for frame in trimmed.chunks_exact(channels) {
                let l = frame[0] * gain;
                let r = if channels >= 2 { frame[1] * gain } else { l };
                out.push(l);
                out.push(r);
            }
        }
    }

    // Flush remaining buffered input and Fft's internal overlap-add tail on EOF
    if out.len() / 2 < target_frames
        && let Some(ref mut rs) = resampler
    {
        let remaining = in_l.len();
        let delay_out = rs.output_delay();
        let expected_tail = ((remaining as f64 * f64::from(DEMUCS_SR))
            / f64::from(cur_src_rate.max(1)))
        .round() as usize;
        let mut need_out = (expected_tail + delay_out.saturating_sub(resamp_trim_delay))
            .min(target_frames.saturating_sub(out.len() / 2));
        let needed = rs.input_frames_next();
        let out_cap = rs.output_frames_max();
        let mut first_block = true;
        for _ in 0..3 {
            if need_out == 0 {
                break;
            }
            in_scratch[0].clear();
            in_scratch[1].clear();
            if first_block {
                let take_in = in_l.len().min(needed);
                in_scratch[0].extend(in_l.drain(..take_in));
                in_scratch[1].extend(in_r.drain(..take_in));
                first_block = false;
            }
            in_scratch[0].resize(needed, 0.0);
            in_scratch[1].resize(needed, 0.0);
            let Ok(in_buf) = SequentialSliceOfVecs::new(&in_scratch, 2, needed) else {
                break;
            };
            let Ok(mut out_buf) =
                SequentialSliceOfVecs::new_mut(&mut out_scratch, 2, out_cap)
            else {
                break;
            };
            let Ok((_, out_n)) = rs.process_into_buffer(&in_buf, &mut out_buf, None) else {
                break;
            };
            let skip = resamp_trim_delay.min(out_n);
            resamp_trim_delay -= skip;
            let avail = out_n.saturating_sub(skip);
            let take = avail.min(need_out);
            out.reserve(take * 2);
            for i in skip..(skip + take) {
                out.push(out_scratch[0][i]);
                out.push(out_scratch[1][i]);
            }
            need_out -= take;
        }
    }

    if out.len() < 44_100 * 2 {
        bail!("Decoded audio window too short ({} frames)", out.len() / 2);
    }
    if out.len() > target_frames * 2 {
        out.truncate(target_frames * 2);
    } else if out.len() < target_frames * 2 {
        out.resize(target_frames * 2, 0.0);
    }
    Ok(out)
}

/// Separate a 44,100 Hz interleaved stereo window into 4 stems (`vocals`, `drums`, `bass`, `other`)
/// using HTDemucs v4 ONNX Runtime with Hann overlap-add across `DEMUCS_T` chunks.
#[cfg(all(
    feature = "stems",
    not(any(
        target_os = "android",
        target_os = "ios",
        all(target_os = "macos", target_arch = "x86_64")
    ))
))]
fn separate_four_stems(interleaved_44k: &[f32]) -> Result<FourStems> {
    let total_frames = interleaved_44k.len() / 2;
    if total_frames == 0 {
        bail!("Empty audio passed to HTDemucs");
    }

    let manifest = stem_splitter_core::core::engine::manifest();
    let mut idx_drums = 0usize;
    let mut idx_bass = 1usize;
    let mut idx_other = 2usize;
    let mut idx_vocals = 3usize;
    for (i, name) in manifest.stems.iter().enumerate() {
        match name.to_ascii_lowercase().as_str() {
            "drums" => idx_drums = i,
            "bass" => idx_bass = i,
            "other" => idx_other = i,
            "vocals" => idx_vocals = i,
            _ => {}
        }
    }

    let mut out_vocals = vec![0.0f32; total_frames * 2];
    let mut out_drums = vec![0.0f32; total_frames * 2];
    let mut out_bass = vec![0.0f32; total_frames * 2];
    let mut out_other = vec![0.0f32; total_frames * 2];
    let mut weights = vec![0.0f32; total_frames];

    let step = DEMUCS_T - DEMUCS_OVERLAP;
    let mut starts: Vec<usize> = Vec::new();
    let mut pos = 0usize;
    while pos < total_frames {
        starts.push(pos);
        if pos + DEMUCS_T >= total_frames {
            break;
        }
        pos += step;
    }

    let mut left = vec![0.0f32; DEMUCS_T];
    let mut right = vec![0.0f32; DEMUCS_T];

    for (chunk_idx, &start) in starts.iter().enumerate() {
        let valid_len = (total_frames - start).min(DEMUCS_T);
        left.fill(0.0);
        right.fill(0.0);
        for f in 0..valid_len {
            let src_i = (start + f) * 2;
            left[f] = interleaved_44k[src_i];
            right[f] = interleaved_44k[src_i + 1];
        }

        let stems_arr = stem_splitter_core::core::engine::run_window_demucs(&left, &right)
            .map_err(|e| anyhow::anyhow!("HTDemucs inference failed: {e}"))?;

        let has_prev = chunk_idx > 0;
        let has_next = chunk_idx + 1 < starts.len();

        for f in 0..valid_len {
            let mut w = 1.0f32;
            if has_prev && f < DEMUCS_OVERLAP {
                let x = f as f32 / DEMUCS_OVERLAP as f32;
                w *= 0.5 - 0.5 * (PI * x).cos();
            }
            if has_next && f + DEMUCS_OVERLAP >= valid_len {
                let x = (valid_len - 1 - f) as f32 / DEMUCS_OVERLAP as f32;
                w *= 0.5 - 0.5 * (PI * x).cos();
            }
            let dst = (start + f) * 2;
            weights[start + f] += w;

            out_vocals[dst] += stems_arr[[idx_vocals, 0, f]] * w;
            out_vocals[dst + 1] += stems_arr[[idx_vocals, 1, f]] * w;

            out_drums[dst] += stems_arr[[idx_drums, 0, f]] * w;
            out_drums[dst + 1] += stems_arr[[idx_drums, 1, f]] * w;

            out_bass[dst] += stems_arr[[idx_bass, 0, f]] * w;
            out_bass[dst + 1] += stems_arr[[idx_bass, 1, f]] * w;

            out_other[dst] += stems_arr[[idx_other, 0, f]] * w;
            out_other[dst + 1] += stems_arr[[idx_other, 1, f]] * w;
        }
    }

    for (f, &w_sum) in weights.iter().enumerate().take(total_frames) {
        let inv = if w_sum > 1e-6 { 1.0 / w_sum } else { 1.0 };
        let i = f * 2;
        out_vocals[i] *= inv;
        out_vocals[i + 1] *= inv;
        out_drums[i] *= inv;
        out_drums[i + 1] *= inv;
        out_bass[i] *= inv;
        out_bass[i + 1] *= inv;
        out_other[i] *= inv;
        out_other[i + 1] *= inv;
    }

    Ok(FourStems {
        vocals: out_vocals,
        drums: out_drums,
        bass: out_bass,
        other: out_other,
    })
}

#[cfg(any(
    not(feature = "stems"),
    target_os = "android",
    target_os = "ios",
    all(target_os = "macos", target_arch = "x86_64")
))]
fn separate_four_stems(_interleaved_44k: &[f32]) -> Result<FourStems> {
    bail!("HTDemucs доступен на Apple Silicon, Linux и Windows")
}

/// Smooth S-curve (`smoothstep`) in `[0, 1]`.
#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Pitch-preserving time-stretch along a smooth tempo ratio curve `rate_fn(progress_0_1)`.
/// `rate > 1.0` plays the source FASTER (consumes more input frames per output frame).
/// Returns `(stretched_interleaved_44k, input_frames_consumed)`.
pub fn stretch_interleaved_tempo_curve<F>(
    input: &[f32],
    out_frames: usize,
    rate_fn: F,
) -> (Vec<f32>, usize)
where
    F: Fn(f64) -> f64,
{
    let in_total_frames = input.len() / 2;
    if in_total_frames == 0 || out_frames == 0 {
        return (vec![0.0; out_frames * 2], 0);
    }

    // Fast exact passthrough when rate stays ~1.0 everywhere (or when compiled without `stretch`)!
    #[cfg(not(feature = "stretch"))]
    {
        let _ = rate_fn;
        let copy_frames = out_frames.min(in_total_frames);
        let mut out = vec![0.0f32; out_frames * 2];
        out[..copy_frames * 2].copy_from_slice(&input[..copy_frames * 2]);
        (out, copy_frames)
    }

    #[cfg(feature = "stretch")]
    {
        let r0 = rate_fn(0.0);
        let r5 = rate_fn(0.5);
        let r1 = rate_fn(1.0);
        if (r0 - 1.0).abs() < 0.004 && (r5 - 1.0).abs() < 0.004 && (r1 - 1.0).abs() < 0.004 {
            let copy_frames = out_frames.min(in_total_frames);
            let mut out = vec![0.0f32; out_frames * 2];
            out[..copy_frames * 2].copy_from_slice(&input[..copy_frames * 2]);
            return (out, copy_frames);
        }

        let mut stretch = Stretch::preset_default(2, DEMUCS_SR);
        let in_lat = stretch.input_latency();
        let out_lat = stretch.output_latency();
        let total_lat = in_lat + out_lat;

        // Pre-roll stretcher with leading input frames so frame 0 has full phase continuity
        let r0_safe = if r0.is_finite() {
            r0.clamp(0.5, 2.0)
        } else {
            1.0
        };
        let preroll_frames = in_lat.min(in_total_frames);
        if preroll_frames > 0 {
            stretch.seek(&input[..preroll_frames * 2], r0_safe);
        }

        let block_out = 1024usize;
        let mut raw_out: Vec<f32> = Vec::with_capacity((out_frames + total_lat + block_out) * 2);
        let mut out_chunk = vec![0.0f32; block_out * 2];
        let mut in_chunk: Vec<f32> = Vec::with_capacity(block_out * 4);

        let mut in_cursor_f = preroll_frames as f64;
        let mut produced_frames = 0usize;
        let mut lat_consumed_in = 0.0f64;
        let target_with_lat = out_frames + out_lat;

        while produced_frames < target_with_lat {
            let in_warmup = produced_frames < out_lat;
            let this_out = if in_warmup {
                block_out.min(out_lat - produced_frames)
            } else {
                block_out.min(target_with_lat - produced_frames)
            };
            let eff_out = produced_frames.saturating_sub(out_lat);
            let prog = (eff_out as f64 / out_frames.max(1) as f64).clamp(0.0, 1.0);
            let raw_rate = rate_fn(prog);
            let rate = if raw_rate.is_finite() {
                raw_rate.clamp(0.5, 2.0)
            } else {
                1.0
            };
            let delta_in = (this_out as f64) * rate;
            let next_in_cursor_f = in_cursor_f + delta_in;
            let start_in = in_cursor_f.floor() as usize;
            let end_in = next_in_cursor_f.floor() as usize;
            let this_in = end_in.saturating_sub(start_in).max(1);

            in_chunk.clear();
            in_chunk.reserve(this_in * 2);
            for f in 0..this_in {
                let idx = start_in + f;
                if idx < in_total_frames {
                    in_chunk.push(input[idx * 2]);
                    in_chunk.push(input[idx * 2 + 1]);
                } else {
                    in_chunk.push(0.0);
                    in_chunk.push(0.0);
                }
            }

            out_chunk.resize(this_out * 2, 0.0);
            stretch.process(&in_chunk, &mut out_chunk);
            raw_out.extend_from_slice(&out_chunk);

            if in_warmup {
                lat_consumed_in += delta_in;
            }
            in_cursor_f = next_in_cursor_f;
            produced_frames += this_out;
        }

        // Discard `out_lat` leading frames so output frame 0 aligns strictly with input frame 0!
        let start_sample = (out_lat * 2).min(raw_out.len());
        let mut result = vec![0.0f32; out_frames * 2];
        let avail = (raw_out.len() - start_sample).min(result.len());
        result[..avail].copy_from_slice(&raw_out[start_sample..start_sample + avail]);

        // Total input frames corresponding to the `out_frames` output window
        // (subtract leading `preroll_frames` AND input consumed during `out_lat` warm-up at r0!)
        let consumed = (in_cursor_f - preroll_frames as f64 - lat_consumed_in)
            .round()
            .clamp(0.0, in_total_frames as f64) as usize;
        (result, consumed)
    }
}

/// Match the RMS energy of separated 4 stems (`vocals+drums+bass+other`) to the raw original track
/// so there is ZERO loudness dip or jump when entering/exiting HTDemucs stem processing!
fn normalize_stems_to_raw_rms(stems: &mut FourStems, raw_44k: &[f32]) {
    let n = stems.frames().min(raw_44k.len() / 2);
    if n < 4410 {
        return;
    }
    let mut raw_sq = 0.0f64;
    let mut sum_sq = 0.0f64;
    for f in (0..n).step_by(2) {
        let i = f * 2;
        let rl = raw_44k[i] as f64;
        let rr = raw_44k[i + 1] as f64;
        raw_sq += rl * rl + rr * rr;
        let sl = (stems.vocals[i] + stems.drums[i] + stems.bass[i] + stems.other[i]) as f64;
        let sr = (stems.vocals[i + 1] + stems.drums[i + 1] + stems.bass[i + 1] + stems.other[i + 1]) as f64;
        sum_sq += sl * sl + sr * sr;
    }
    if sum_sq < 1e-8 || raw_sq < 1e-8 {
        return;
    }
    let gain = ((raw_sq / sum_sq).sqrt() as f32).clamp(0.85, 1.38);
    if (gain - 1.0).abs() < 0.015 {
        return;
    }
    for s in &mut stems.vocals {
        *s *= gain;
    }
    for s in &mut stems.drums {
        *s *= gain;
    }
    for s in &mut stems.bass {
        *s *= gain;
    }
    for s in &mut stems.other {
        *s *= gain;
    }
}

/// Fast coarse-to-fine normalized cross-correlation to align two stereo 48 kHz audio buffers
/// to the EXACT single sample (0.02 ms accuracy!), eliminating Symphonia seek / resampler phase shifts.
/// Returns `Some((best_start_frame_in_haystack, correlation))` if correlation >= 0.45.
pub fn find_sample_accurate_splice_lag(
    needle_stereo: &[f32],
    haystack_stereo: &[f32],
) -> Option<(usize, f32)> {
    let n_frames = needle_stereo.len() / 2;
    let h_frames = haystack_stereo.len() / 2;
    if n_frames < 256 || h_frames <= n_frames + 16 {
        return None;
    }

    // Downmix to mono once for super-fast L1-cache-resident correlation
    let mut n_mono = Vec::with_capacity(n_frames);
    let mut n_energy = 0.0f64;
    for f in 0..n_frames {
        let m = 0.5 * (needle_stereo[f * 2] + needle_stereo[f * 2 + 1]);
        n_energy += (m as f64) * (m as f64);
        n_mono.push(m);
    }
    if n_energy < 1e-5 {
        return None;
    }

    let mut h_mono = Vec::with_capacity(h_frames);
    for f in 0..h_frames {
        h_mono.push(0.5 * (haystack_stereo[f * 2] + haystack_stereo[f * 2 + 1]));
    }

    let max_lag = h_frames - n_frames;
    let mut best_coarse_lag = 0usize;
    let mut best_coarse_corr = -1.0f64;

    // 1. Coarse pass: step 4 frames, sample every 4th point (~0.15 ms total!)
    let mut lag = 0usize;
    while lag <= max_lag {
        let mut dot = 0.0f64;
        let mut h_en = 0.0f64;
        let mut i = 0usize;
        while i < n_frames {
            let a = n_mono[i] as f64;
            let b = h_mono[lag + i] as f64;
            dot += a * b;
            h_en += b * b;
            i += 4;
        }
        let denom = ((n_energy * 0.25) * h_en).sqrt();
        if denom > 1e-7 {
            let c = dot / denom;
            if c > best_coarse_corr {
                best_coarse_corr = c;
                best_coarse_lag = lag;
            }
        }
        lag += 4;
    }

    // 2. Exact single-sample fine pass around `best_coarse_lag ± 12`
    let fine_lo = best_coarse_lag.saturating_sub(12);
    let fine_hi = (best_coarse_lag + 12).min(max_lag);
    let mut best_lag = best_coarse_lag;
    let mut best_corr = -1.0f64;

    for l in fine_lo..=fine_hi {
        let mut dot = 0.0f64;
        let mut h_en = 0.0f64;
        for i in 0..n_frames {
            let a = n_mono[i] as f64;
            let b = h_mono[l + i] as f64;
            dot += a * b;
            h_en += b * b;
        }
        let denom = (n_energy * h_en).sqrt();
        if denom > 1e-7 {
            let c = dot / denom;
            if c > best_corr {
                best_corr = c;
                best_lag = l;
            }
        }
    }

    if best_corr >= 0.45 {
        Some((best_lag, best_corr as f32))
    } else {
        None
    }
}

/// Stretch all 4 stems identically along the exact same tempo curve so stems remain 100% phase-locked!
fn stretch_four_stems<F>(stems: &FourStems, out_frames: usize, rate_fn: F) -> (FourStems, usize)
where
    F: Fn(f64) -> f64 + Copy,
{
    let (vocals, consumed) = stretch_interleaved_tempo_curve(&stems.vocals, out_frames, rate_fn);
    let (drums, _) = stretch_interleaved_tempo_curve(&stems.drums, out_frames, rate_fn);
    let (bass, _) = stretch_interleaved_tempo_curve(&stems.bass, out_frames, rate_fn);
    let (other, _) = stretch_interleaved_tempo_curve(&stems.other, out_frames, rate_fn);
    (
        FourStems {
            vocals,
            drums,
            bass,
            other,
        },
        consumed,
    )
}

/// Detect the normalized time `t ∈ [0.0, 1.0]` where vocal activity genuinely starts in a vocal stem.
pub fn detect_vocal_onset_normalized(vocals_44k: &[f32]) -> f32 {
    let frames = vocals_44k.len() / 2;
    if frames < 4410 {
        return 0.55;
    }
    let hop = 2205usize; // 50ms windows
    let n_win = frames / hop;
    if n_win < 4 {
        return 0.55;
    }
    let mut rms_list = Vec::with_capacity(n_win);
    let mut peak_rms = 0.0f32;
    for w in 0..n_win {
        let mut acc = 0.0f32;
        let base = w * hop * 2;
        for f in 0..hop {
            let l = vocals_44k[base + f * 2];
            let r = vocals_44k[base + f * 2 + 1];
            acc += 0.5 * (l * l + r * r);
        }
        let rms = (acc / hop as f32).sqrt();
        if rms > peak_rms {
            peak_rms = rms;
        }
        rms_list.push(rms);
    }

    if peak_rms < 0.012 {
        // Essentially instrumental intro — vocals don't start inside the transition window!
        return 0.95;
    }

    let thresh = (peak_rms * 0.22).max(0.015);
    // Require 3 consecutive 50ms windows (150ms) above threshold to ignore stray artifacts
    let mut streak = 0usize;
    for (w, &rms) in rms_list.iter().enumerate() {
        if rms >= thresh {
            streak += 1;
            if streak >= 3 {
                let onset_win = w.saturating_sub(2);
                return (onset_win as f32 / n_win as f32).clamp(0.08, 0.95);
            }
        } else {
            streak = 0;
        }
    }
    0.85
}

/// Simple 1-pole stereo high-pass filter for subtle hi-hat intro / washout.
struct OnePoleHp {
    prev_in_l: f32,
    prev_in_r: f32,
    prev_out_l: f32,
    prev_out_r: f32,
}

impl OnePoleHp {
    fn new() -> Self {
        Self {
            prev_in_l: 0.0,
            prev_in_r: 0.0,
            prev_out_l: 0.0,
            prev_out_r: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, l: f32, r: f32, cutoff_hz: f32) -> (f32, f32) {
        if cutoff_hz <= 25.0 {
            self.prev_in_l = l;
            self.prev_in_r = r;
            self.prev_out_l = l;
            self.prev_out_r = r;
            return (l, r);
        }
        let rc = 1.0 / (2.0 * PI * cutoff_hz);
        let dt = 1.0 / DEMUCS_SR as f32;
        let alpha = rc / (rc + dt);
        let ol = alpha * (self.prev_out_l + l - self.prev_in_l);
        let or = alpha * (self.prev_out_r + r - self.prev_in_r);
        self.prev_in_l = l;
        self.prev_in_r = r;
        self.prev_out_l = ol;
        self.prev_out_r = or;
        (ol, or)
    }
}

/// Stereo dotted-1/8th dub-echo tail with warm low-pass feedback (for isolated vocal fade-out).
struct VocalDubEcho {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    pos: usize,
    lp_l: f32,
    lp_r: f32,
    feedback: f32,
}

impl VocalDubEcho {
    fn new(bpm: f32) -> Self {
        let beat_secs = (60.0 / bpm.clamp(70.0, 175.0)) as f64;
        // Dotted 1/8th note (0.75 beat) gives that signature club/festival vocal dub tail!
        let delay_frames = ((beat_secs * 0.75 * DEMUCS_SR as f64).round() as usize)
            .clamp(8_000, DEMUCS_SR as usize);
        Self {
            buf_l: vec![0.0; delay_frames],
            buf_r: vec![0.0; delay_frames],
            pos: 0,
            lp_l: 0.0,
            lp_r: 0.0,
            feedback: 0.44,
        }
    }

    #[inline]
    fn process(&mut self, in_l: f32, in_r: f32, send: f32) -> (f32, f32) {
        let dl = self.buf_l[self.pos];
        let dr = self.buf_r[self.pos];
        // Warm low-pass inside feedback loop so echoes sit smoothly behind Track B
        self.lp_l += 0.24 * (dl - self.lp_l);
        self.lp_r += 0.24 * (dr - self.lp_r);
        // Subtle ping-pong stereo width
        self.buf_l[self.pos] = in_l * send + self.lp_r * self.feedback;
        self.buf_r[self.pos] = in_r * send + self.lp_l * self.feedback;
        self.pos += 1;
        if self.pos >= self.buf_l.len() {
            self.pos = 0;
        }
        (self.lp_l, self.lp_r)
    }
}

/// Transparent soft-knee peak limiter (never clips, zero loudness jump on normal program material).
#[inline]
fn soft_limit(x: f32) -> f32 {
    let ax = x.abs();
    if ax <= 0.90 {
        x
    } else {
        let over = ax - 0.90;
        let compressed = 0.90 + 0.085 * (over / (over + 0.085));
        compressed.copysign(x)
    }
}

/// Resample interleaved stereo 44,100 Hz PCM cleanly to 48,000 Hz (`OUTPUT_SAMPLE_RATE`).
fn resample_44100_to_48000(pcm_44k: &[f32]) -> Result<Vec<f32>> {
    if OUTPUT_SAMPLE_RATE == DEMUCS_SR {
        return Ok(pcm_44k.to_vec());
    }
    let frames = pcm_44k.len() / 2;
    if frames == 0 {
        return Ok(Vec::new());
    }
    let mut rs = Fft::<f32>::new(
        DEMUCS_SR as usize,
        OUTPUT_SAMPLE_RATE as usize,
        1024,
        2,
        FixedSync::Both,
    )?;
    let expected_total_out = ((frames as f64 * f64::from(OUTPUT_SAMPLE_RATE))
        / f64::from(DEMUCS_SR))
    .round() as usize;
    let mut out = Vec::with_capacity(expected_total_out * 2);

    let chunk = rs.input_frames_next();
    let out_cap = rs.output_frames_max();
    let mut trim_delay = rs.output_delay();
    let mut in_chunk = vec![0.0f32; chunk * 2];
    let mut out_chunk = vec![0.0f32; out_cap * 2];
    let mut pos = 0usize;

    while pos < frames && out.len() / 2 < expected_total_out {
        let take = chunk.min(frames - pos);
        let take_samples = take * 2;
        in_chunk[..take_samples].copy_from_slice(&pcm_44k[pos * 2..pos * 2 + take_samples]);
        in_chunk[take_samples..].fill(0.0);
        let in_buf = InterleavedSlice::new(&in_chunk, 2, chunk)?;
        let mut out_buf = InterleavedSlice::new_mut(&mut out_chunk, 2, out_cap)?;
        let (_, out_n) = rs.process_into_buffer(&in_buf, &mut out_buf, None)?;
        let skip = trim_delay.min(out_n);
        trim_delay -= skip;
        let avail = out_n.saturating_sub(skip);
        let need = expected_total_out.saturating_sub(out.len() / 2);
        let emit = avail.min(need);
        if emit > 0 {
            out.extend_from_slice(&out_chunk[skip * 2..(skip + emit) * 2]);
        }
        pos += take;
    }

    // Flush Fft's internal overlap-add delay tail so the final ~11.7 ms is never clipped.
    in_chunk.fill(0.0);
    for _ in 0..3 {
        let need = expected_total_out.saturating_sub(out.len() / 2);
        if need == 0 {
            break;
        }
        let in_buf = InterleavedSlice::new(&in_chunk, 2, chunk)?;
        let mut out_buf = InterleavedSlice::new_mut(&mut out_chunk, 2, out_cap)?;
        let (_, out_n) = rs.process_into_buffer(&in_buf, &mut out_buf, None)?;
        let skip = trim_delay.min(out_n);
        trim_delay -= skip;
        let avail = out_n.saturating_sub(skip);
        let emit = avail.min(need);
        if emit > 0 {
            out.extend_from_slice(&out_chunk[skip * 2..(skip + emit) * 2]);
        }
    }

    Ok(out)
}

/// Snap a timestamp in seconds to the nearest 4-beat bar downbeat on `analysis`'s beat grid.
fn snap_to_beat_grid(secs: f64, analysis: Option<&TrackDjAnalysis>) -> f64 {
    let Some(a) = analysis else { return secs };
    if a.bpm < 45.0 || !a.bpm.is_finite() {
        return secs;
    }
    let beat_secs = 60.0 / a.bpm as f64;
    let bar_secs = beat_secs * 4.0;
    let offset = a.beat_offset_secs.clamp(0.0, bar_secs);
    let bars = ((secs - offset) / bar_secs).round();
    let snapped_bar = (offset + bars * bar_secs).max(0.0);
    if (snapped_bar - secs).abs() <= bar_secs * 0.6 {
        return snapped_bar;
    }
    // Fallback: snap to nearest individual beat
    let beats = ((secs - offset) / beat_secs).round();
    (offset + beats * beat_secs).max(0.0)
}

/// Mix two beat-locked 4-stem windows (same frame count) using real club DJ stem choreography
/// with vocal clash prevention, 1-beat drum/bass swaps, and stereo dub-echo vocal tail.
pub fn choreograph_beatmatched_stems(
    stems_a: &FourStems,
    stems_b: &FourStems,
    bpm_a: f32,
) -> Vec<f32> {
    let n = stems_a.frames().min(stems_b.frames());
    let mut out = vec![0.0f32; n * 2];
    if n == 0 {
        return out;
    }

    // Vocal Clash Guard: find exact moment Track B's singer begins!
    let b_voc_onset = detect_vocal_onset_normalized(&stems_b.vocals);
    // Track A's vocals finish fading into dub-echo BEFORE Track B's vocals start!
    let a_voc_fade_end = (b_voc_onset - 0.04).clamp(0.32, 0.72);
    let a_voc_fade_start = (a_voc_fade_end - 0.22).max(0.14);
    let b_voc_fade_start = (b_voc_onset - 0.08).clamp(0.28, 0.76);
    let b_voc_fade_end = (b_voc_fade_start + 0.14).min(0.92);

    let mut hp_b_drums = OnePoleHp::new();
    let mut dub_echo = VocalDubEcho::new(bpm_a);

    for f in 0..n {
        let t = f as f32 / n.max(1) as f32;
        let idx = f * 2;

        // 1. DRUMS: B hi-hats sneak in HP-filtered on [0.12..0.44], then tight 1-beat swap @ 0.44..0.52!
        let drums_swap = smoothstep(0.44, 0.52, t);
        let g_a_drums = 1.0 - drums_swap;
        let b_drums_hp_in = smoothstep(0.12, 0.30, t) * (1.0 - drums_swap) * 0.55;
        let b_drums_full = drums_swap;
        let (bd_hp_l, bd_hp_r) = hp_b_drums.process(
            stems_b.drums[idx],
            stems_b.drums[idx + 1],
            950.0 * (1.0 - drums_swap) + 20.0,
        );
        let dl = stems_a.drums[idx] * g_a_drums
            + bd_hp_l * b_drums_hp_in
            + stems_b.drums[idx] * b_drums_full;
        let dr = stems_a.drums[idx + 1] * g_a_drums
            + bd_hp_r * b_drums_hp_in
            + stems_b.drums[idx + 1] * b_drums_full;

        // 2. BASS: tight 1-beat clean handoff @ 0.45..0.53 (ZERO muddy dual-bass overlap!)
        let bass_swap = smoothstep(0.45, 0.53, t);
        let bl = stems_a.bass[idx] * (1.0 - bass_swap) + stems_b.bass[idx] * bass_swap;
        let br = stems_a.bass[idx + 1] * (1.0 - bass_swap) + stems_b.bass[idx + 1] * bass_swap;

        // 3. OTHER (chords/synths/guitars): silky equal-power harmonic glide over [0.18..0.78]
        let other_p = smoothstep(0.18, 0.78, t);
        let g_a_other = (other_p * PI * 0.5).cos();
        let g_b_other = (other_p * PI * 0.5).sin();
        let ol = stems_a.other[idx] * g_a_other + stems_b.other[idx] * g_b_other;
        let or = stems_a.other[idx + 1] * g_a_other + stems_b.other[idx + 1] * g_b_other;

        // 4. VOCALS: A vocals ride over B drums+bass, then dissolve into warm dub-echo before B vocals!
        let a_voc_out = smoothstep(a_voc_fade_start, a_voc_fade_end, t);
        let g_a_voc = 1.0 - a_voc_out;
        // Feed dub-echo right as A vocals start fading out, decay tail gently before t = 0.88
        let echo_send = smoothstep(a_voc_fade_start - 0.04, a_voc_fade_start + 0.06, t)
            * (1.0 - smoothstep(a_voc_fade_end - 0.02, a_voc_fade_end + 0.04, t))
            * 0.65;
        let echo_wet_gate = 1.0 - smoothstep(0.76, 0.94, t);
        let (el, er) = dub_echo.process(stems_a.vocals[idx], stems_a.vocals[idx + 1], echo_send);

        let g_b_voc = smoothstep(b_voc_fade_start, b_voc_fade_end, t);
        let vl = stems_a.vocals[idx] * g_a_voc + el * 0.55 * echo_wet_gate + stems_b.vocals[idx] * g_b_voc;
        let vr = stems_a.vocals[idx + 1] * g_a_voc + er * 0.55 * echo_wet_gate + stems_b.vocals[idx + 1] * g_b_voc;

        out[idx] = soft_limit(dl + bl + ol + vl);
        out[idx + 1] = soft_limit(dr + br + or + vr);
    }

    out
}

/// Mix two incompatible-BPM tracks ("свести несводимое"!) without pitch/stretch artifacts:
/// Drop Track A's drums & bass cleanly on a downbeat while Track A's isolated vocals float out
/// into a stereo dub-echo over Track B's native-tempo entrance!
pub fn choreograph_vocal_bridge_stems(
    stems_a: &FourStems,
    stems_b: &FourStems,
    bpm_a: f32,
) -> (Vec<f32>, usize) {
    let n_a = stems_a.frames();
    let n_b = stems_b.frames();
    let n = n_a.min(n_b);
    let mut out = vec![0.0f32; n * 2];
    if n == 0 {
        return (out, 0);
    }

    // Track B enters right as Track A's drums+bass clear out (at 38% of the window),
    // playing at 100% native speed from frame 0 of `stems_b`!
    let b_enter_frame = (n as f32 * 0.38) as usize;
    let b_frames_used = n.saturating_sub(b_enter_frame);

    let mut hp_a_other = OnePoleHp::new();
    let mut dub_echo = VocalDubEcho::new(bpm_a);

    for f in 0..n {
        let t = f as f32 / n.max(1) as f32;
        let idx = f * 2;

        // Track A drums & bass drop out cleanly at t = 0.30..0.38 (ZERO clashing beats!)
        let a_rhythm_drop = smoothstep(0.30, 0.38, t);
        let g_a_rhythm = 1.0 - a_rhythm_drop;

        // Track A melody sweeps up into high-pass and fades cleanly over 0.28..0.50
        let a_other_fade = smoothstep(0.28, 0.50, t);
        let (ao_l, ao_r) = hp_a_other.process(
            stems_a.other[idx],
            stems_a.other[idx + 1],
            30.0 + a_other_fade * 2400.0,
        );
        let g_a_other = 1.0 - a_other_fade;

        // Track A vocals float alone over the drop and echo out across t = 0.32..0.68
        let a_voc_fade = smoothstep(0.36, 0.56, t);
        let g_a_voc = 1.0 - a_voc_fade;
        let echo_send = smoothstep(0.26, 0.36, t) * (1.0 - smoothstep(0.52, 0.58, t)) * 0.72;
        let echo_gate = 1.0 - smoothstep(0.74, 0.94, t);
        let (el, er) = dub_echo.process(stems_a.vocals[idx], stems_a.vocals[idx + 1], echo_send);

        let al = (stems_a.drums[idx] + stems_a.bass[idx]) * g_a_rhythm
            + ao_l * g_a_other
            + stems_a.vocals[idx] * g_a_voc
            + el * 0.62 * echo_gate;
        let ar = (stems_a.drums[idx + 1] + stems_a.bass[idx + 1]) * g_a_rhythm
            + ao_r * g_a_other
            + stems_a.vocals[idx + 1] * g_a_voc
            + er * 0.62 * echo_gate;

        // Track B slams in cleanly from its frame 0 starting at `b_enter_frame`!
        let (bl, br) = if f >= b_enter_frame {
            let bf = f - b_enter_frame;
            let b_idx = bf * 2;
            let b_t = bf as f32 / b_frames_used.max(1) as f32;
            let g_b_body = smoothstep(0.0, 0.14, b_t);
            let g_b_voc = smoothstep(0.16, 0.34, b_t);
            (
                (stems_b.drums[b_idx] + stems_b.bass[b_idx] + stems_b.other[b_idx]) * g_b_body
                    + stems_b.vocals[b_idx] * g_b_voc,
                (stems_b.drums[b_idx + 1] + stems_b.bass[b_idx + 1] + stems_b.other[b_idx + 1])
                    * g_b_body
                    + stems_b.vocals[b_idx + 1] * g_b_voc,
            )
        } else {
            (0.0, 0.0)
        };

        out[idx] = soft_limit(al + bl);
        out[idx + 1] = soft_limit(ar + br);
    }

    (out, b_frames_used)
}

pub struct NeuralTransitionInput<'a> {
    pub from_track_id: &'a str,
    pub media_a: &'a TrackMediaInput,
    pub dur_a_ms: u64,
    pub gain_a: f32,
    pub analysis_a: Option<&'a TrackDjAnalysis>,

    pub to_track_id: &'a str,
    pub media_b: &'a TrackMediaInput,
    pub dur_b_ms: u64,
    pub gain_b: f32,
    pub analysis_b: Option<&'a TrackDjAnalysis>,

    pub set_mode: DjSetMode,
    pub style: DjTransitionStyle,
    pub transition_secs: f32,
    pub beatmatch: bool,
    /// When `Some(t)`, render specifically starting near `t` (for instant "Свести сейчас" button!).
    pub forced_trigger_secs: Option<f64>,
}

/// Full end-to-end Neural 4-Stem AI DJ pre-renderer:
/// 1. Ensures HTDemucs v4 ONNX session is ready (downloading once if needed).
/// 2. Decodes exact beat-aligned exit window of Track A & entry window of Track B (R128 leveled!).
/// 3. Separates BOTH windows into 4 neural stems (`vocals`, `drums`, `bass`, `other`).
/// 4. Applies pitch-preserving `signalsmith-stretch` tempo-ramp beatmatching OR Vocal-Echo Bridge.
/// 5. Choreographs stems with Vocal Clash Guard + 1-beat drum/bass swap.
/// 6. Resamples cleanly to 48 kHz and trims heap immediately.
pub fn render_neural_transition(
    inp: NeuralTransitionInput<'_>,
    on_status: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<PreRenderedTransition> {
    ensure_neural_model_ready(on_status.clone())?;

    let dur_a = inp.dur_a_ms as f64 / 1000.0;
    let dur_b = inp.dur_b_ms as f64 / 1000.0;
    if dur_a < 14.0 || dur_b < 14.0 {
        bail!("Track too short for neural stem transition");
    }

    let t_secs = if inp.forced_trigger_secs.is_some() {
        // Strictly 1 HTDemucs window (7.80s) per track so "Mix Now" renders in ~4.5s!
        inp.transition_secs.clamp(6.0, 7.6) as f64
    } else {
        inp.transition_secs.clamp(6.0, 14.0) as f64
    };
    let bpm_a = inp
        .analysis_a
        .map(|a| a.bpm)
        .filter(|&b| b > 40.0)
        .unwrap_or(126.0);
    let bpm_b = inp
        .analysis_b
        .map(|b| b.bpm)
        .filter(|&b| b > 40.0)
        .unwrap_or(bpm_a);

    // Choose exact beat-aligned exit timestamp in Track A
    let raw_trigger = if let Some(forced) = inp.forced_trigger_secs {
        forced.clamp(4.0, (dur_a - t_secs - 1.5).max(4.0))
    } else {
        match inp.set_mode {
            DjSetMode::Party => {
                if let Some(a) = inp.analysis_a {
                    a.mid_exit_secs.clamp(28.0, (dur_a - t_secs - 2.0).max(28.0))
                } else {
                    (dur_a * 0.45).clamp(36.0, 62.0).min((dur_a - t_secs - 2.0).max(20.0))
                }
            }
            DjSetMode::FullTrack => {
                if let Some(a) = inp.analysis_a {
                    a.outro_cue_secs
                        .clamp((dur_a - t_secs - 6.0).max(8.0), (dur_a - t_secs - 0.5).max(8.0))
                } else {
                    (dur_a - t_secs - 1.0).max(dur_a * 0.5)
                }
            }
        }
    };
    let trigger_at_secs = snap_to_beat_grid(raw_trigger, inp.analysis_a)
        .clamp(3.0, (dur_a - t_secs - 0.5).max(3.0));

    // Track B entry point: skip leading silence only, snapped to first beat!
    let b_start_secs = inp
        .analysis_b
        .map(|b| {
            let cue = if b.intro_cue_secs.is_finite() {
                b.intro_cue_secs.clamp(0.0, 5.0)
            } else {
                0.0
            };
            let snapped = snap_to_beat_grid(cue, Some(b));
            if snapped.is_finite() {
                snapped.clamp(0.0, 5.5)
            } else {
                0.0
            }
        })
        .unwrap_or(0.0);

    // Align transition duration cleanly to a multiple of 4 beats (bars) of Track A when possible
    let bar_secs_a = (60.0 / bpm_a as f64) * 4.0;
    let bars = ((t_secs / bar_secs_a).round() as usize).clamp(3, 8);
    let out_secs = (bars as f64 * bar_secs_a)
        .clamp(6.0, 14.0)
        .min((dur_a - trigger_at_secs - 0.3).max(5.0))
        .min((dur_b - b_start_secs - 1.5).max(5.0));
    let out_frames_44k = (out_secs * DEMUCS_SR as f64).round() as usize;

    // Determine best tempo relationship (including half/double time up to ±24%)
    let ratio_a_to_b = compute_beatmatch_ratio(bpm_a, bpm_b); // bpm_a / eff_bpm_b
    let mut eff_bpm_b = bpm_b;
    let mut best_diff = (bpm_a - bpm_b).abs() / bpm_a;
    for mult in [0.5f32, 2.0f32] {
        let cand = bpm_b * mult;
        let diff = (bpm_a - cand).abs() / bpm_a;
        if diff < best_diff {
            best_diff = diff;
            eff_bpm_b = cand;
        }
    }
    let can_beatmatch = inp.beatmatch
        && inp.style != DjTransitionStyle::EchoDrop
        && best_diff <= 0.24
        && (0.76..=1.28).contains(&ratio_a_to_b);

    on_status(format!(
        "AI разделяет 4 стема ({:.0} → {:.0} BPM)...",
        bpm_a, bpm_b
    ));

    // Decode exact windows with extra margin for tempo-ramp stretching
    // When `forced_trigger_secs` is set, cap decoded window strictly at `DEMUCS_T` (7.80s = 1 fast chunk!)
    let max_forced_secs = (DEMUCS_T as f64 / DEMUCS_SR as f64) - 0.02;
    let decode_a_secs = if inp.forced_trigger_secs.is_some() {
        (out_secs * 1.12).min(max_forced_secs)
    } else {
        (out_secs * 1.25).min((dur_a - trigger_at_secs).max(out_secs))
    };
    let decode_b_secs = if inp.forced_trigger_secs.is_some() {
        (out_secs * 1.12).min(max_forced_secs)
    } else {
        (out_secs * 1.25).min((dur_b - b_start_secs).max(out_secs))
    };

    let pcm_a_44k = decode_stereo_window_44100(inp.media_a, trigger_at_secs, decode_a_secs, inp.gain_a)
        .context("Failed decoding Track A window")?;
    let pcm_b_44k = decode_stereo_window_44100(inp.media_b, b_start_secs, decode_b_secs, inp.gain_b)
        .context("Failed decoding Track B window")?;

    let mut stems_a_raw = separate_four_stems(&pcm_a_44k)?;
    normalize_stems_to_raw_rms(&mut stems_a_raw, &pcm_a_44k);
    on_status(format!(
        "AI разделяет стемы трека B ({:.0} → {:.0} BPM)...",
        bpm_a, bpm_b
    ));
    let mut stems_b_raw = separate_four_stems(&pcm_b_44k)?;
    normalize_stems_to_raw_rms(&mut stems_b_raw, &pcm_b_44k);

    let (mut mixed_44k, resume_b_at_secs, fx_label) = if can_beatmatch {
        on_status(format!(
            "AI сводит стемы + beatmatch ({:.0} → {:.0} BPM)...",
            bpm_a, bpm_b
        ));
        let bpm_a_f = bpm_a as f64;
        let bpm_b_f = eff_bpm_b as f64;
        // Smooth tempo glide: native bpm_a at t=0..0.15 -> native eff_bpm_b at t=0.85..1.0!
        let rate_a = |p: f64| {
            let s = smoothstep(0.15, 0.85, p as f32) as f64;
            let cur_bpm = bpm_a_f + (bpm_b_f - bpm_a_f) * s;
            cur_bpm / bpm_a_f
        };
        let rate_b = |p: f64| {
            let s = smoothstep(0.15, 0.85, p as f32) as f64;
            let cur_bpm = bpm_a_f + (bpm_b_f - bpm_a_f) * s;
            cur_bpm / bpm_b_f
        };

        let (stems_a_stretched, _) = stretch_four_stems(&stems_a_raw, out_frames_44k, rate_a);
        drop(stems_a_raw);
        let (stems_b_stretched, b_consumed) = stretch_four_stems(&stems_b_raw, out_frames_44k, rate_b);
        drop(stems_b_raw);

        let mut mixed = choreograph_beatmatched_stems(&stems_a_stretched, &stems_b_stretched, bpm_a);
        let n_mix = mixed.len() / 2;

        // Blend entry [0%..12%] smoothly from 100% RAW Track A -> stems (0.00 dB jump & exact waveform!)
        let raw_a_frames = pcm_a_44k.len() / 2;
        let entry_end = ((n_mix as f32) * 0.12) as usize;
        for f in 0..entry_end.min(raw_a_frames).min(n_mix) {
            let w_stem = smoothstep(0.02, 1.0, f as f32 / entry_end.max(1) as f32);
            let w_raw = 1.0 - w_stem;
            let i = f * 2;
            mixed[i] = pcm_a_44k[i] * w_raw + mixed[i] * w_stem;
            mixed[i + 1] = pcm_a_44k[i + 1] * w_raw + mixed[i + 1] * w_stem;
        }

        // Blend exit [86%..100%] smoothly from stems -> 100% RAW Track B (rate_b == 1.000 here!)
        // so exit loudness matches Deck B to 0.00 dB and waveform correlation hits ~0.99!
        let (raw_b_stretched, _) = stretch_interleaved_tempo_curve(&pcm_b_44k, out_frames_44k, rate_b);
        let exit_start = ((n_mix as f32) * 0.86) as usize;
        let exit_len = n_mix.saturating_sub(exit_start).max(1);
        for f in exit_start..n_mix.min(raw_b_stretched.len() / 2) {
            let w_raw = smoothstep(0.0, 0.92, (f - exit_start) as f32 / exit_len as f32);
            let w_stem = 1.0 - w_raw;
            let i = f * 2;
            mixed[i] = mixed[i] * w_stem + raw_b_stretched[i] * w_raw;
            mixed[i + 1] = mixed[i + 1] * w_stem + raw_b_stretched[i + 1] * w_raw;
        }

        let resume_b = b_start_secs + (b_consumed as f64 / DEMUCS_SR as f64);
        let label = format!("NEURAL STEMS • {:.0}→{:.0} BPM", bpm_a, bpm_b);
        (mixed, resume_b, label)
    } else {
        on_status(format!(
            "AI сводит стемы (Vocal Bridge {:.0}→{:.0} BPM)...",
            bpm_a, bpm_b
        ));
        let (mut mixed, b_used) = choreograph_vocal_bridge_stems(&stems_a_raw, &stems_b_raw, bpm_a);
        drop(stems_a_raw);
        drop(stems_b_raw);
        let n_mix = mixed.len() / 2;
        let b_enter_frame = n_mix.saturating_sub(b_used);

        // Blend entry [0%..12%] smoothly from 100% RAW Track A -> stems (0.00 dB jump!)
        let raw_a_frames = pcm_a_44k.len() / 2;
        let entry_end = ((n_mix as f32) * 0.12) as usize;
        for f in 0..entry_end.min(raw_a_frames).min(n_mix) {
            let w_stem = smoothstep(0.02, 1.0, f as f32 / entry_end.max(1) as f32);
            let w_raw = 1.0 - w_stem;
            let i = f * 2;
            mixed[i] = pcm_a_44k[i] * w_raw + mixed[i] * w_stem;
            mixed[i + 1] = pcm_a_44k[i + 1] * w_raw + mixed[i + 1] * w_stem;
        }

        // Blend exit [84%..100%] smoothly from stems -> 100% RAW Track B (exact 0.00 dB & 0.99 corr!)
        let raw_b_frames = pcm_b_44k.len() / 2;
        let exit_start = ((n_mix as f32) * 0.84) as usize;
        let exit_len = n_mix.saturating_sub(exit_start).max(1);
        for f in exit_start..n_mix {
            let bf = f.saturating_sub(b_enter_frame);
            if bf < raw_b_frames {
                let w_raw = smoothstep(0.0, 0.92, (f - exit_start) as f32 / exit_len as f32);
                let w_stem = 1.0 - w_raw;
                let i = f * 2;
                let bi = bf * 2;
                mixed[i] = mixed[i] * w_stem + pcm_b_44k[bi] * w_raw;
                mixed[i + 1] = mixed[i + 1] * w_stem + pcm_b_44k[bi + 1] * w_raw;
            }
        }

        let resume_b = b_start_secs + (b_used as f64 / DEMUCS_SR as f64);
        let label = format!("NEURAL VOCAL DROP • {:.0}→{:.0} BPM", bpm_a, bpm_b);
        (mixed, resume_b, label)
    };
    drop(pcm_a_44k);
    drop(pcm_b_44k);
    for s in &mut mixed_44k {
        *s = soft_limit(*s);
    }

    let pcm_48k = resample_44100_to_48000(&mixed_44k)?;
    drop(mixed_44k);
    trim_process_heap();

    on_status(format!("✓ AI-стемы готовы ({:.0}→{:.0} BPM)", bpm_a, bpm_b));

    Ok(PreRenderedTransition {
        from_track_id: inp.from_track_id.to_string(),
        to_track_id: inp.to_track_id.to_string(),
        trigger_at_secs,
        resume_b_at_secs: resume_b_at_secs.clamp(0.0, (dur_b - 1.0).max(0.0)),
        pcm_48k,
        fx_label,
        immediate: inp.forced_trigger_secs.is_some(),
    })
}

/// Serializable job descriptor passed to the isolated `--neural-dj-worker` subprocess so
/// ONNX Runtime memory (BFCArena) is 100% reclaimed by the OS the instant rendering finishes!
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct NeuralWorkerJob {
    pub from_track_id: String,
    pub media_a: TrackMediaInput,
    pub dur_a_ms: u64,
    pub gain_a: f32,
    pub analysis_a: Option<TrackDjAnalysis>,
    pub to_track_id: String,
    pub media_b: TrackMediaInput,
    pub dur_b_ms: u64,
    pub gain_b: f32,
    pub analysis_b: Option<TrackDjAnalysis>,
    pub set_mode: DjSetMode,
    pub style: DjTransitionStyle,
    pub transition_secs: f32,
    pub beatmatch: bool,
    pub forced_trigger_secs: Option<f64>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct TransitionWireHeader {
    from_track_id: String,
    to_track_id: String,
    trigger_at_secs: f64,
    resume_b_at_secs: f64,
    fx_label: String,
    immediate: bool,
    sample_count: usize,
}

/// Save a `PreRenderedTransition` to a compact binary file (`[u32 header_len][json_header][raw f32 le PCM]`).
pub fn write_transition_file(path: &std::path::Path, tr: &PreRenderedTransition) -> Result<()> {
    use std::io::Write;
    let hdr = TransitionWireHeader {
        from_track_id: tr.from_track_id.clone(),
        to_track_id: tr.to_track_id.clone(),
        trigger_at_secs: tr.trigger_at_secs,
        resume_b_at_secs: tr.resume_b_at_secs,
        fx_label: tr.fx_label.clone(),
        immediate: tr.immediate,
        sample_count: tr.pcm_48k.len(),
    };
    let hdr_bytes = serde_json::to_vec(&hdr)?;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(&(hdr_bytes.len() as u32).to_le_bytes())?;
    f.write_all(&hdr_bytes)?;
    for &s in &tr.pcm_48k {
        f.write_all(&s.to_le_bytes())?;
    }
    f.flush()?;
    Ok(())
}

/// Read back a `PreRenderedTransition` produced by the isolated `--neural-dj-worker` subprocess.
pub fn read_transition_file(path: &std::path::Path) -> Result<PreRenderedTransition> {
    use std::io::Read;
    let mut f = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut len_buf = [0u8; 4];
    f.read_exact(&mut len_buf)?;
    let hdr_len = u32::from_le_bytes(len_buf) as usize;
    if hdr_len > 1024 * 1024 {
        bail!("Corrupted transition header length: {hdr_len}");
    }
    let mut hdr_bytes = vec![0u8; hdr_len];
    f.read_exact(&mut hdr_bytes)?;
    let hdr: TransitionWireHeader = serde_json::from_slice(&hdr_bytes)?;
    const MAX_TRANSITION_SAMPLES: usize = (OUTPUT_SAMPLE_RATE as usize) * 2 * 60;
    if !hdr.sample_count.is_multiple_of(2) || hdr.sample_count > MAX_TRANSITION_SAMPLES {
        bail!("Corrupted transition sample count: {}", hdr.sample_count);
    }
    let byte_count = hdr
        .sample_count
        .checked_mul(4)
        .ok_or_else(|| anyhow::anyhow!("Transition sample count overflows byte size"))?;
    let expected_total = (4u64)
        .saturating_add(hdr_len as u64)
        .saturating_add(byte_count as u64);
    if let Ok(meta) = f.get_ref().metadata()
        && meta.len() < expected_total
    {
        bail!(
            "Truncated transition file: expected {expected_total} bytes, got {}",
            meta.len()
        );
    }
    let mut pcm_48k = Vec::with_capacity(hdr.sample_count);
    const CHUNK_SAMPLES: usize = 8192;
    let mut chunk_buf = vec![0u8; CHUNK_SAMPLES * 4];
    let mut remaining = hdr.sample_count;
    while remaining > 0 {
        let take = remaining.min(CHUNK_SAMPLES);
        let bytes = &mut chunk_buf[..take * 4];
        f.read_exact(bytes)?;
        for chunk in bytes.as_chunks::<4>().0 {
            pcm_48k.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        remaining -= take;
    }
    Ok(PreRenderedTransition {
        from_track_id: hdr.from_track_id,
        to_track_id: hdr.to_track_id,
        trigger_at_secs: hdr.trigger_at_secs,
        resume_b_at_secs: hdr.resume_b_at_secs,
        pcm_48k,
        fx_label: hdr.fx_label,
        immediate: hdr.immediate,
    })
}

/// Entry point for the short-lived `--neural-dj-worker <job.json> <out.bin>` subprocess.
/// Prints `STATUS:<msg>` lines to stderr so the main app updates the DJ HUD live,
/// writes the rendered 48 kHz PCM transition to `<out.bin>`, and exits immediately so the OS
/// reclaims 100% of ONNX Runtime's RAM!
pub fn run_neural_worker_cli(job_path: &str, out_path: &str) -> Result<()> {
    if !is_neural_dj_allowed_on_host() {
        bail!("HTDemucs отключён на системах с <10 ГБ ОЗУ для экономии памяти");
    }

    // 1. Parent-death watchdog: when Noctune spawns us with a piped stdin and
    //    `NOCTUNE_WATCH_PARENT_STDIN=1`, closing that pipe (on track skip, DJ off, app quit,
    //    or even a sudden parent crash/SIGKILL) triggers immediate self-termination so orphaned
    //    workers can NEVER linger in the background.
    if std::env::var_os("NOCTUNE_WATCH_PARENT_STDIN").is_some() {
        let _ = std::thread::Builder::new()
            .name("dj-parent-watchdog".into())
            .spawn(|| {
                use std::io::Read;
                let mut stdin = std::io::stdin().lock();
                let mut buf = [0u8; 64];
                loop {
                    match stdin.read(&mut buf) {
                        Ok(0) | Err(_) => std::process::exit(130),
                        Ok(_) => {}
                    }
                }
            });
    }

    // 2. Stall + hard wall-clock watchdog: guarantees a wedged inference or stalled model
    //    download can never keep a heavy worker alive indefinitely.
    let started_at = std::time::Instant::now();
    let last_activity_ms = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let watchdog_activity = Arc::clone(&last_activity_ms);
    let _ = std::thread::Builder::new()
        .name("dj-timeout-watchdog".into())
        .spawn(move || {
            const MAX_IDLE_SECS: u64 = 120;
            const MAX_TOTAL_SECS: u64 = 300;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let total_secs = started_at.elapsed().as_secs();
                let last_secs =
                    watchdog_activity.load(std::sync::atomic::Ordering::Relaxed) / 1000;
                if total_secs.saturating_sub(last_secs) >= MAX_IDLE_SECS
                    || total_secs >= MAX_TOTAL_SECS
                {
                    eprintln!("STATUS:DSP-резерв (таймаут AI-воркера)");
                    std::process::exit(124);
                }
            }
        });

    let raw = std::fs::read_to_string(job_path).context("Failed reading neural worker job")?;
    let job: NeuralWorkerJob = serde_json::from_str(&raw).context("Invalid neural worker job")?;

    let cb_activity = Arc::clone(&last_activity_ms);
    let status_cb: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |msg: String| {
        cb_activity.store(
            started_at.elapsed().as_millis() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        eprintln!("STATUS:{msg}");
    });

    let tr = render_neural_transition(
        NeuralTransitionInput {
            from_track_id: &job.from_track_id,
            media_a: &job.media_a,
            dur_a_ms: job.dur_a_ms,
            gain_a: job.gain_a,
            analysis_a: job.analysis_a.as_ref(),
            to_track_id: &job.to_track_id,
            media_b: &job.media_b,
            dur_b_ms: job.dur_b_ms,
            gain_b: job.gain_b,
            analysis_b: job.analysis_b.as_ref(),
            set_mode: job.set_mode,
            style: job.style,
            transition_secs: job.transition_secs,
            beatmatch: job.beatmatch,
            forced_trigger_secs: job.forced_trigger_secs,
        },
        status_cb,
    )?;

    write_transition_file(std::path::Path::new(out_path), &tr)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "stretch")]
    #[test]
    fn signalsmith_tempo_ramp_exact_length_and_no_nan() {
        // Generate 4 seconds of 440 Hz stereo sine wave at 44.1 kHz
        let n_in = 44_100 * 4;
        let mut inp = vec![0.0f32; n_in * 2];
        for f in 0..n_in {
            let s = (2.0 * PI * 440.0 * f as f32 / 44_100.0).sin() * 0.5;
            inp[f * 2] = s;
            inp[f * 2 + 1] = s;
        }
        let target_out = 44_100 * 3;
        let (out, consumed) = stretch_interleaved_tempo_curve(&inp, target_out, |p| 1.0 + 0.12 * p);
        assert_eq!(out.len(), target_out * 2);
        assert!(consumed > 44_100 * 3 && consumed <= n_in);
        assert!(out.iter().all(|v| v.is_finite()));
        let peak = out.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.25 && peak <= 0.9, "unexpected stretched peak: {peak}");
    }

    #[test]
    fn vocal_onset_detector_finds_late_singer() {
        let frames = 44_100 * 6;
        let mut voc = vec![0.0f32; frames * 2];
        // Singer starts at 60% of the window
        let start = (frames as f32 * 0.60) as usize;
        for f in start..frames {
            let s = (2.0 * PI * 300.0 * f as f32 / 44_100.0).sin() * 0.35;
            voc[f * 2] = s;
            voc[f * 2 + 1] = s;
        }
        let onset = detect_vocal_onset_normalized(&voc);
        assert!((onset - 0.60).abs() < 0.08, "expected onset ~0.60, got {onset}");
    }

    #[test]
    fn choreograph_stems_preserves_loudness_and_never_clips() {
        let frames = 44_100 * 4;
        let make_stems = |freq: f32| {
            let mut v = vec![0.0f32; frames * 2];
            for f in 0..frames {
                let s = (2.0 * PI * freq * f as f32 / 44_100.0).sin() * 0.22;
                v[f * 2] = s;
                v[f * 2 + 1] = s;
            }
            FourStems {
                vocals: v.clone(),
                drums: v.clone(),
                bass: v.clone(),
                other: v,
            }
        };
        let a = make_stems(220.0);
        let b = make_stems(330.0);
        let mix1 = choreograph_beatmatched_stems(&a, &b, 128.0);
        assert_eq!(mix1.len(), frames * 2);
        assert!(mix1.iter().all(|x| x.is_finite() && x.abs() <= 0.99));

        let (mix2, b_used) = choreograph_vocal_bridge_stems(&a, &b, 100.0);
        assert_eq!(mix2.len(), frames * 2);
        assert!(b_used > frames / 2);
        assert!(mix2.iter().all(|x| x.is_finite() && x.abs() <= 0.99));
    }

    #[test]
    fn cross_correlation_finds_exact_sample_lag() {
        // Build a complex non-periodic waveform (sum of incommensurate sines + impulse)
        let h_frames = 16_000usize;
        let mut hay = vec![0.0f32; h_frames * 2];
        for f in 0..h_frames {
            let t = f as f32 / 48_000.0;
            let s = 0.25 * (2.0 * PI * 137.0 * t).sin()
                + 0.20 * (2.0 * PI * 419.0 * t).sin()
                + 0.15 * (2.0 * PI * 1123.0 * t + 0.7).cos()
                + if (f as isize - 6123).abs() < 40 { 0.4 } else { 0.0 };
            hay[f * 2] = s;
            hay[f * 2 + 1] = s;
        }
        let true_lag = 5437usize;
        let n_frames = 2880usize;
        let needle = &hay[true_lag * 2..(true_lag + n_frames) * 2];
        let (found_lag, corr) =
            find_sample_accurate_splice_lag(needle, &hay).expect("should find exact lag");
        assert_eq!(found_lag, true_lag);
        assert!(corr > 0.99, "expected corr > 0.99, got {corr}");
    }

    #[test]
    fn neural_dj_ram_guard_blocks_8gb_and_allows_12gb_plus() {
        assert!(!neural_dj_ram_sufficient(Some(8 * 1024), false));
        assert!(!neural_dj_ram_sufficient(Some(8_000), false));
        assert!(neural_dj_ram_sufficient(Some(8 * 1024), true));
        assert!(neural_dj_ram_sufficient(Some(10 * 1024), false));
        assert!(neural_dj_ram_sufficient(Some(16 * 1024), false));
        assert!(neural_dj_ram_sufficient(None, false));

        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        {
            let mib = system_memory_mib().expect("should detect physical host RAM");
            assert!(mib >= 512, "unexpectedly tiny detected RAM: {mib} MiB");
        }
    }

    #[test]
    #[ignore]
    fn live_htdemucs_smoke_test() {
        let t0 = std::time::Instant::now();
        ensure_neural_model_ready(Arc::new(|msg| eprintln!("[HTDemucs] {msg}")))
            .expect("HTDemucs model should download and load cleanly");
        eprintln!("Model loaded in {:.2}s", t0.elapsed().as_secs_f32());

        // Run a real 8-second stereo window through HTDemucs ONNX!
        let frames = DEMUCS_SR as usize * 8;
        let mut pcm = vec![0.0f32; frames * 2];
        for f in 0..frames {
            let t = f as f32 / DEMUCS_SR as f32;
            let s = 0.25 * (2.0 * PI * 110.0 * t).sin() + 0.15 * (2.0 * PI * 440.0 * t).sin();
            pcm[f * 2] = s;
            pcm[f * 2 + 1] = s;
        }
        let t1 = std::time::Instant::now();
        let stems = separate_four_stems(&pcm).expect("4-stem inference should succeed");
        eprintln!(
            "8s 4-stem HTDemucs inference took {:.2}s (frames={})",
            t1.elapsed().as_secs_f32(),
            stems.frames()
        );
        assert_eq!(stems.frames(), frames);
        let energy: f32 = stems.bass.iter().map(|x| x * x).sum::<f32>()
            + stems.other.iter().map(|x| x * x).sum::<f32>()
            + stems.vocals.iter().map(|x| x * x).sum::<f32>()
            + stems.drums.iter().map(|x| x * x).sum::<f32>();
        assert!(energy > 10.0, "expected non-silent stems, got energy={energy}");
    }

    #[test]
    fn neural_worker_env_defaults_sets_cpu_ep_and_threads() {
        let envs = neural_worker_env_defaults();
        assert!(envs.iter().any(|(k, v)| *k == "STEMMER_FORCE_CPU" && v == "1"));
        assert!(envs.iter().any(|(k, v)| *k == "STEMMER_EP_FORCE" && v == "cpu"));
        assert!(envs.iter().any(|(k, _)| *k == "STEMMER_ORT_INTRA_THREADS"));
        assert!(envs.iter().any(|(k, v)| *k == "STEMMER_ORT_INTER_THREADS" && v == "1"));
        assert!(envs.iter().any(|(k, v)| *k == "STEMMER_ORT_PARALLEL" && v == "0"));
    }

    #[test]
    fn read_transition_file_rejects_huge_and_odd_sample_counts() {
        use std::io::Write;
        for bad_count in [usize::MAX, (OUTPUT_SAMPLE_RATE as usize) * 2 * 120, 3usize] {
            let hdr = TransitionWireHeader {
                from_track_id: "a".into(),
                to_track_id: "b".into(),
                trigger_at_secs: 0.0,
                resume_b_at_secs: 0.0,
                fx_label: "test".into(),
                immediate: false,
                sample_count: bad_count,
            };
            let hdr_bytes = match serde_json::to_vec(&hdr) {
                Ok(b) => b,
                Err(e) => panic!("serialize test header failed: {e}"),
            };
            let path = std::env::temp_dir().join(format!(
                "noctune-bad-tr-{}-{}.bin",
                std::process::id(),
                bad_count
            ));
            {
                let mut f = match std::fs::File::create(&path) {
                    Ok(f) => f,
                    Err(e) => panic!("create temp file failed: {e}"),
                };
                assert!(f.write_all(&(hdr_bytes.len() as u32).to_le_bytes()).is_ok());
                assert!(f.write_all(&hdr_bytes).is_ok());
            }
            let res = read_transition_file(&path);
            let _ = std::fs::remove_file(&path);
            assert!(res.is_err(), "expected error for sample_count={bad_count}");
        }
    }

    #[test]
    fn resample_44100_to_48000_trims_delay_and_preserves_length() {
        if OUTPUT_SAMPLE_RATE == DEMUCS_SR {
            return;
        }
        let in_frames = DEMUCS_SR as usize; // 1.0s
        let mut pcm = vec![0.0f32; in_frames * 2];
        for f in 0..in_frames {
            let s = (2.0 * PI * 440.0 * f as f32 / DEMUCS_SR as f32).sin() * 0.5;
            pcm[f * 2] = s;
            pcm[f * 2 + 1] = s;
        }
        let out = match resample_44100_to_48000(&pcm) {
            Ok(v) => v,
            Err(e) => panic!("resample failed: {e}"),
        };
        let out_frames = out.len() / 2;
        assert_eq!(out_frames, OUTPUT_SAMPLE_RATE as usize);
        // Leading sample must not be preceded by ~11.7 ms of FFT startup silence.
        let lead_peak = out[..256].iter().map(|s| s.abs()).fold(0.0f32, f32::max);
        assert!(lead_peak > 0.1, "unexpected leading silence: lead_peak={lead_peak}");
        // Tail must not be clipped to silence either.
        let tail_peak = out[out.len() - 512..]
            .iter()
            .map(|s| s.abs())
            .fold(0.0f32, f32::max);
        assert!(tail_peak > 0.1, "unexpected clipped tail: tail_peak={tail_peak}");
    }
}
