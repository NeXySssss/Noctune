use crate::dsp::OUTPUT_SAMPLE_RATE;
use crate::source::{open_media_source, TrackMediaInput};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use stratum_dsp::{analyze_audio, AnalysisConfig, Key};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Club DJ transition techniques — including true "mix the unmixable" FX for different BPMs/genres!
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DjTransitionStyle {
    /// Smart Club DJ: Bass-Swap when BPMs match (±9% or ×2/÷2), Beat-Roll / Dub Echo Drop when BPMs clash!
    #[default]
    Auto,
    /// Beat-Repeat Build-Up (1 -> 1/2 -> 1/4 -> 1/8) + HPF sweep + Vinyl Brake + Slam into Deck B's Drop!
    RollDrop,
    /// BPM-synced Ping-Pong Dub Echo Wash on Deck A + Clean Slam into Deck B's Drop (works on ANY BPM!)
    EchoDrop,
    /// Beatmatched Dual-Deck 250 Hz Bass-Swap + HPF exit + Echo tail
    ClubPhrase,
    /// Resonant High-Pass Filter Sweep + Equal-Power blend
    FilterSweep,
}

impl DjTransitionStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Авто-DJ",
            Self::RollDrop => "Бит-ролл",
            Self::EchoDrop => "Эхо-дроп",
            Self::ClubPhrase => "Bass-Swap",
            Self::FilterSweep => "Фильтр",
        }
    }

    pub fn from_str_id(s: &str) -> Self {
        match s {
            "roll_drop" => Self::RollDrop,
            "echo_drop" => Self::EchoDrop,
            "club_phrase" | "bass_swap" => Self::ClubPhrase,
            "filter_sweep" => Self::FilterSweep,
            _ => Self::Auto,
        }
    }

    pub fn as_str_id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::RollDrop => "roll_drop",
            Self::EchoDrop => "echo_drop",
            Self::ClubPhrase => "club_phrase",
            Self::FilterSweep => "filter_sweep",
        }
    }
}

/// Pacing mode for DJ sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DjSetMode {
    /// Party / Club set: mixes right in the middle of each track (~45–75s) straight into the next drop!
    #[default]
    Party,
    /// Full track: plays through and mixes cleanly at the outro.
    FullTrack,
}

impl DjSetMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Party => "Туса (центр)",
            Self::FullTrack => "Полный трек",
        }
    }

    pub fn from_str_id(s: &str) -> Self {
        match s {
            "full_track" => Self::FullTrack,
            _ => Self::Party,
        }
    }

    pub fn as_str_id(self) -> &'static str {
        match self {
            Self::Party => "party",
            Self::FullTrack => "full_track",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DjConfig {
    pub enabled: bool,
    pub style: DjTransitionStyle,
    pub set_mode: DjSetMode,
    pub transition_secs: f32,
    pub beatmatch: bool,
}

impl Default for DjConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            style: DjTransitionStyle::Auto,
            set_mode: DjSetMode::Party,
            transition_secs: 8.0,
            beatmatch: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackDjAnalysis {
    pub bpm: f32,
    pub camelot: String,
    pub key_name: String,
    /// First musical beat after leading silence
    pub intro_cue_secs: f64,
    /// Detected high-energy drop / chorus entry point for Party slamming!
    pub drop_cue_secs: f64,
    /// Mid-track phrase exit point (~45–75s in, snapped to downbeat) for Party sets!
    pub mid_exit_secs: f64,
    /// End-of-track outro cue point for Full-Track mode
    pub outro_cue_secs: f64,
    pub beat_offset_secs: f64,
    pub energy: f32,
}

impl TrackDjAnalysis {
    pub fn fallback(duration_secs: f64) -> Self {
        let mid = (duration_secs * 0.46).clamp(32.0, 68.0).min((duration_secs - 10.0).max(12.0));
        let drop = (duration_secs * 0.14).clamp(4.0, 22.0).min((duration_secs * 0.35).max(0.0));
        Self {
            bpm: 124.0,
            camelot: String::new(),
            key_name: String::new(),
            intro_cue_secs: 0.0,
            drop_cue_secs: drop,
            mid_exit_secs: mid,
            outro_cue_secs: (duration_secs - 10.0).max(0.0),
            beat_offset_secs: 0.0,
            energy: 0.6,
        }
    }
}

/// Analyze a track's BPM, beat grid, Camelot key, energy drop cue, and mid-track party exit point
/// using open-source `stratum-dsp` + RMS/low-end structural energy profiling!
pub fn analyze_track_media(media: &TrackMediaInput, duration_ms: u64) -> Result<TrackDjAnalysis> {
    let media_src = open_media_source(media)?;
    let mss = MediaSourceStream::new(media_src, Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = media.extension_hint() {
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

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| anyhow::anyhow!("No audio track for DJ analysis"))?;
    let track_id = track.id;
    let sample_rate = track.codec_params.sample_rate.unwrap_or(44_100);
    let mut decoder =
        symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;

    // Decode up to 52 seconds of mono PCM for stratum-dsp BPM + Key + Drop/Energy curve
    let max_samples = (sample_rate as usize).saturating_mul(52);
    let mut mono = Vec::with_capacity(max_samples.min(44_100 * 52));

    while mono.len() < max_samples {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let mut sbuf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        sbuf.copy_interleaved_ref(decoded);
        let samples = sbuf.samples();
        let inv_ch = 1.0 / channels as f32;
        for frame in samples.chunks_exact(channels) {
            let sum: f32 = frame.iter().copied().sum();
            mono.push(sum * inv_ch);
            if mono.len() >= max_samples {
                break;
            }
        }
    }

    let duration_secs = (duration_ms as f64 / 1000.0).max(mono.len() as f64 / sample_rate as f64);
    if mono.len() < sample_rate as usize * 4 {
        return Ok(TrackDjAnalysis::fallback(duration_secs));
    }

    // 1. Compute 100ms RMS energy envelope (for intro skip & drop detection!)
    let block = (sample_rate as usize / 10).max(1);
    let mut rms_env: Vec<f32> = Vec::with_capacity(mono.len() / block + 1);
    let mut intro_secs = 0.0f64;
    let mut found_intro = false;
    let mut energy_sum = 0.0f64;
    for (bi, chunk) in mono.chunks(block).enumerate() {
        let sq: f64 = chunk.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sq / chunk.len().max(1) as f64).sqrt() as f32;
        rms_env.push(rms);
        energy_sum += rms as f64;
        if !found_intro && rms > 0.028 {
            intro_secs = (bi as f64) * 0.1;
            found_intro = true;
        }
    }
    let avg_rms = (energy_sum / rms_env.len().max(1) as f64) as f32;
    let avg_energy = (avg_rms * 3.2).clamp(0.05, 1.0);

    // 2. Run stratum-dsp full BPM + beat grid + Camelot musical key analysis!
    let res = analyze_audio(&mono, sample_rate, &AnalysisConfig::default())
        .map_err(|e| anyhow::anyhow!("stratum-dsp analysis failed: {e}"))?;

    let bpm = if res.bpm.is_finite() && res.bpm > 45.0 && res.bpm < 230.0 {
        res.bpm
    } else {
        0.0
    };

    let (camelot, key_name) = match res.key {
        Some(k) => (k.alphanumeric(), k.name()),
        None => (String::new(), String::new()),
    };

    let beat_offset_secs = res
        .beat_grid
        .downbeats
        .first()
        .or_else(|| res.beat_grid.beats.first())
        .copied()
        .unwrap_or(0.0) as f64;

    // Snap helper: snap any target timestamp cleanly onto the nearest 4-beat bar boundary!
    let snap_to_bar = |target: f64| -> f64 {
        if !res.beat_grid.downbeats.is_empty() && target <= 50.0 {
            if let Some(&db) = res.beat_grid.downbeats.iter().min_by(|a, b| {
                ((**a as f64) - target)
                    .abs()
                    .partial_cmp(&((**b as f64) - target).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            }) {
                return db as f64;
            }
        }
        if bpm > 45.0 {
            let bar_secs = (60.0 / bpm as f64) * 4.0;
            let n_bars = ((target - beat_offset_secs) / bar_secs).round().max(0.0);
            return (beat_offset_secs + n_bars * bar_secs).max(0.0);
        }
        target
    };

    // Intro cue (skip dead silence, cap at 10s)
    if intro_secs < 10.0 {
        let snapped = snap_to_bar(intro_secs);
        if snapped <= 10.0 {
            intro_secs = snapped;
        }
    }
    intro_secs = intro_secs.clamp(0.0, (duration_secs * 0.16).min(10.0));

    // 3. Detect the DROP / main chorus entry in the first 6..42 seconds!
    // Look for the sharpest upward step in 2-second windowed energy (from quiet intro/build into loud drop).
    let mut best_drop_secs = intro_secs;
    let mut best_jump = 0.0f32;
    if rms_env.len() >= 100 {
        let win = 20usize; // 2.0 seconds
        let start_i = 40usize.min(rms_env.len().saturating_sub(win + 1)); // start scanning at 4s
        let end_i = 400usize.min(rms_env.len().saturating_sub(win)); // up to 40s
        for i in start_i..end_i {
            let before_start = i.saturating_sub(win);
            let before_avg = rms_env[before_start..i].iter().sum::<f32>()
                / (i - before_start).max(1) as f32;
            let after_avg = rms_env[i..i + win].iter().sum::<f32>() / win as f32;
            let jump = (after_avg - before_avg) * (after_avg / avg_rms.max(0.01)).clamp(0.5, 2.0);
            if after_avg > avg_rms * 0.85 && jump > best_jump {
                best_jump = jump;
                best_drop_secs = i as f64 * 0.1;
            }
        }
    }
    let drop_cue_secs = if best_jump > avg_rms * 0.14 {
        snap_to_bar(best_drop_secs).clamp(intro_secs, (duration_secs * 0.35).min(38.0))
    } else {
        // Track starts hot right away — enter cleanly at first bar!
        snap_to_bar(intro_secs + 4.0).min((duration_secs * 0.22).max(intro_secs))
    };

    // 4. Mid-Track Party Exit Cue (right in the middle of the track after 1st chorus/drop!)
    // Target ~45–68 seconds after drop/entry (roughly 44%–58% of a 2–3 min track), snapped to a 4-bar phrase!
    let desired_play_secs = (duration_secs * 0.44).clamp(38.0, 62.0);
    let raw_mid = (drop_cue_secs + desired_play_secs).min((duration_secs - 12.0).max(20.0));
    let mid_exit_secs = snap_to_bar(raw_mid)
        .clamp(
            (intro_secs + 26.0).min((duration_secs * 0.55).max(12.0)),
            (duration_secs - 8.0).max(14.0),
        );

    // 5. Full-Track Outro Cue (~10-14s before end, snapped to bar)
    let raw_outro = (duration_secs - 11.0).max(intro_secs + 12.0);
    let outro_cue_secs = snap_to_bar(raw_outro)
        .clamp(
            (duration_secs - 18.0).max(intro_secs + 8.0),
            (duration_secs - 3.5).max(0.0),
        );

    Ok(TrackDjAnalysis {
        bpm,
        camelot,
        key_name,
        intro_cue_secs: intro_secs,
        drop_cue_secs,
        mid_exit_secs,
        outro_cue_secs,
        beat_offset_secs,
        energy: avg_energy,
    })
}

/// Compute Camelot Wheel harmonic distance between two keys (`"8A"`, `"9B"`, etc.).
pub fn camelot_distance(a: &str, b: &str) -> u32 {
    let (Some(ka), Some(kb)) = (Key::from_alphanumeric(a), Key::from_alphanumeric(b)) else {
        return 3;
    };
    let sa = ka.alphanumeric();
    let sb = kb.alphanumeric();
    let parse = |s: &str| -> Option<(i32, char)> {
        let c = s.chars().last()?;
        let n: i32 = s[..s.len() - 1].parse().ok()?;
        Some((n, c))
    };
    let (Some((na, la)), Some((nb, lb))) = (parse(&sa), parse(&sb)) else {
        return 3;
    };
    let raw = (na - nb).abs();
    let wheel = raw.min(12 - raw) as u32;
    if la == lb {
        wheel
    } else {
        wheel + 1
    }
}

/// Effective BPM ratio to beatmatch incoming `bpm_b` onto outgoing `bpm_a` (handles half/double time!).
pub fn compute_beatmatch_ratio(bpm_a: f32, bpm_b: f32) -> f32 {
    if bpm_a <= 45.0 || bpm_b <= 45.0 {
        return 1.0;
    }
    let candidates = [bpm_a / bpm_b, (bpm_a * 2.0) / bpm_b, (bpm_a * 0.5) / bpm_b];
    let best = candidates
        .into_iter()
        .min_by(|x, y| {
            (x - 1.0)
                .abs()
                .partial_cmp(&(y - 1.0).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(1.0);
    if (best - 1.0).abs() <= 0.09 {
        best
    } else {
        1.0
    }
}

/// Check if two tracks can be directly beatmatched (within ±9% or half/double time).
pub fn is_bpm_compatible(bpm_a: f32, bpm_b: f32) -> bool {
    if bpm_a <= 45.0 || bpm_b <= 45.0 {
        return false;
    }
    let candidates = [bpm_a / bpm_b, (bpm_a * 2.0) / bpm_b, (bpm_a * 0.5) / bpm_b];
    candidates.into_iter().any(|r| (r - 1.0).abs() <= 0.09)
}

/// Automatically pick the most exciting club DJ transition for a pair of tracks!
pub fn pick_auto_club_style(
    a: Option<&TrackDjAnalysis>,
    b: Option<&TrackDjAnalysis>,
    transition_counter: u64,
) -> DjTransitionStyle {
    let bpm_a = a.map(|x| x.bpm).unwrap_or(0.0);
    let bpm_b = b.map(|x| x.bpm).unwrap_or(0.0);
    let energy_b = b.map(|x| x.energy).unwrap_or(0.6);

    if is_bpm_compatible(bpm_a, bpm_b) {
        // BPMs match! Mix both decks together in a tight Club Phrase Bass-Swap (or occasional Roll-Drop for hype!)
        if transition_counter % 4 == 3 && energy_b >= 0.55 {
            DjTransitionStyle::RollDrop
        } else {
            DjTransitionStyle::ClubPhrase
        }
    } else {
        // "Mix the unmixable!" — BPMs clash, so use real club FX transitions!
        // Alternate Beat-Roll Build-Up + Drop Slam and Beat-Synced Dub Echo Out + Drop Slam!
        if energy_b >= 0.50 && transition_counter % 2 == 0 {
            DjTransitionStyle::RollDrop
        } else {
            DjTransitionStyle::EchoDrop
        }
    }
}

/// Score transition compatibility between two tracks (lower = smoother DJ transition).
pub fn dj_transition_cost(a: &TrackDjAnalysis, b: &TrackDjAnalysis) -> f32 {
    let bpm_cost = if is_bpm_compatible(a.bpm, b.bpm) {
        let ratio = compute_beatmatch_ratio(a.bpm, b.bpm);
        ((ratio - 1.0).abs() * 100.0) * 1.2
    } else if a.bpm > 45.0 && b.bpm > 45.0 {
        let d1 = (a.bpm - b.bpm).abs();
        let d2 = (a.bpm * 2.0 - b.bpm).abs();
        let d3 = (a.bpm * 0.5 - b.bpm).abs();
        d1.min(d2).min(d3) * 0.45 + 10.0
    } else {
        12.0
    };
    let key_cost = (camelot_distance(&a.camelot, &b.camelot) as f32) * 5.0;
    let energy_cost = (a.energy - b.energy).abs() * 8.0;
    bpm_cost + key_cost + energy_cost
}

/// Reorder upcoming track indices into a smooth harmonic + BPM DJ mix progression.
pub fn plan_dj_mix_order(
    analyses: &[Option<TrackDjAnalysis>],
    anchor: Option<&TrackDjAnalysis>,
) -> Vec<usize> {
    let n = analyses.len();
    if n <= 1 {
        return (0..n).collect();
    }
    let mut used = vec![false; n];
    let mut order = Vec::with_capacity(n);

    let first = if let Some(anc) = anchor {
        (0..n)
            .min_by(|&i, &j| {
                let ca = analyses[i]
                    .as_ref()
                    .map(|a| dj_transition_cost(anc, a))
                    .unwrap_or(50.0);
                let cb = analyses[j]
                    .as_ref()
                    .map(|b| dj_transition_cost(anc, b))
                    .unwrap_or(50.0);
                ca.partial_cmp(&cb).unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(0)
    } else {
        0
    };

    used[first] = true;
    order.push(first);

    while order.len() < n {
        let prev = *order.last().unwrap();
        let prev_a = analyses[prev].as_ref();
        let next = (0..n)
            .filter(|&i| !used[i])
            .min_by(|&i, &j| {
                let ca = match (prev_a, analyses[i].as_ref()) {
                    (Some(pa), Some(a)) => dj_transition_cost(pa, a),
                    _ => 40.0 + i as f32 * 0.01,
                };
                let cb = match (prev_a, analyses[j].as_ref()) {
                    (Some(pa), Some(b)) => dj_transition_cost(pa, b),
                    _ => 40.0 + j as f32 * 0.01,
                };
                ca.partial_cmp(&cb).unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap();
        used[next] = true;
        order.push(next);
    }

    order
}

// ─────────────────────────── Real-Time Club DJ DSP FX ───────────────────────────

/// Stereo 2nd-order Butterworth Biquad (LPF / HPF) for Bass-Swap, Filter Sweeps, & Dub Echo tone.
#[derive(Debug, Clone)]
struct StereoBiquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl StereoBiquad {
    fn lowpass(freq_hz: f32, q: f32, sample_rate: f32) -> Self {
        let mut f = Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        };
        f.set_lowpass(freq_hz, q, sample_rate);
        f
    }

    fn highpass(freq_hz: f32, q: f32, sample_rate: f32) -> Self {
        let mut f = Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        };
        f.set_highpass(freq_hz, q, sample_rate);
        f
    }

    fn set_lowpass(&mut self, freq_hz: f32, q: f32, sample_rate: f32) {
        let w0 = 2.0 * PI * (freq_hz.clamp(20.0, sample_rate * 0.45) / sample_rate);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let a0 = 1.0 + alpha;
        self.b0 = ((1.0 - cos_w0) * 0.5) / a0;
        self.b1 = (1.0 - cos_w0) / a0;
        self.b2 = ((1.0 - cos_w0) * 0.5) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    fn set_highpass(&mut self, freq_hz: f32, q: f32, sample_rate: f32) {
        let w0 = 2.0 * PI * (freq_hz.clamp(20.0, sample_rate * 0.45) / sample_rate);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let a0 = 1.0 + alpha;
        self.b0 = ((1.0 + cos_w0) * 0.5) / a0;
        self.b1 = -(1.0 + cos_w0) / a0;
        self.b2 = ((1.0 + cos_w0) * 0.5) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    #[inline]
    fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let ol = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * ol + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * ol;

        let or = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * or + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * or;

        (ol, or)
    }
}

/// Pioneer DJM-style BPM-synced Ping-Pong Dub Echo with warm band-pass feedback!
struct StereoDubEcho {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_pos: usize,
    delay_frames: usize,
    hp: StereoBiquad,
    lp: StereoBiquad,
}

impl StereoDubEcho {
    fn new(bpm: f32) -> Self {
        let sr = OUTPUT_SAMPLE_RATE as f32;
        let eff_bpm = if bpm > 50.0 && bpm < 220.0 { bpm } else { 126.0 };
        // 3/4 beat (dotted eighth / classic DJM Echo-Out groove!)
        let delay_secs = (60.0 / eff_bpm) * 0.75;
        let delay_frames = ((delay_secs * sr) as usize).clamp(4800, 48_000);
        Self {
            buf_l: vec![0.0; delay_frames],
            buf_r: vec![0.0; delay_frames],
            write_pos: 0,
            delay_frames,
            hp: StereoBiquad::highpass(320.0, 0.707, sr),
            lp: StereoBiquad::lowpass(4800.0, 0.707, sr),
        }
    }

    #[inline]
    fn process(&mut self, in_l: f32, in_r: f32, send: f32, feedback: f32) -> (f32, f32) {
        let dl = self.buf_l[self.write_pos];
        let dr = self.buf_r[self.write_pos];
        let (fl, fr) = self.hp.process(dl, dr);
        let (fl, fr) = self.lp.process(fl, fr);

        // Cross-feed slightly for wide stereo ping-pong club shimmer!
        self.buf_l[self.write_pos] = in_l * send + (fl * 0.65 + fr * 0.35) * feedback;
        self.buf_r[self.write_pos] = in_r * send + (fr * 0.65 + fl * 0.35) * feedback;
        self.write_pos += 1;
        if self.write_pos >= self.delay_frames {
            self.write_pos = 0;
        }
        (fl, fr)
    }
}

/// Real-time Club Dual-Deck DJ Transition Processor (48 kHz stereo).
pub struct DjTransitionProcessor {
    pub style: DjTransitionStyle,
    pub fx_label: &'static str,
    pub total_frames: u64,
    pub elapsed_frames: u64,
    pub start_beatmatch_ratio: f32,
    pub deck_a_gain: f32,
    pub deck_b_gain: f32,
    beat_frames: usize,
    lp_a: StereoBiquad,
    lp_b: StereoBiquad,
    sweep_hp_a: StereoBiquad,
    echo: StereoDubEcho,
    // Deck A beat-repeat & vinyl-brake capture buffer (for RollDrop!)
    roll_buf: Vec<f32>,
    roll_pos: f64,
    brake_speed: f64,
    // Deck B fractional accumulator (for beatmatch tempo ramp & slam drop timing!)
    deck_b_buf: Vec<f32>,
    deck_b_pos: f64,
}

impl DjTransitionProcessor {
    pub fn new(
        style: DjTransitionStyle,
        transition_secs: f32,
        bpm_a: f32,
        beatmatch_ratio: f32,
        deck_a_gain: f32,
        deck_b_gain: f32,
    ) -> Self {
        let sr = OUTPUT_SAMPLE_RATE as f32;
        let eff_bpm = if bpm_a > 50.0 && bpm_a < 220.0 {
            bpm_a
        } else {
            126.0
        };
        let beat_secs = 60.0 / eff_bpm;
        let beat_frames = ((beat_secs * sr) as usize).clamp(8_000, 48_000);

        // Tune duration to exact musical beats/bars depending on the DJ technique!
        let (effective_secs, fx_label) = match style {
            DjTransitionStyle::RollDrop => {
                // 8 beats build-up roll + 1.5 beat brake/echo + 4 beats drop tail (~5.5 - 7.5s)
                ((beat_secs * 13.0).clamp(4.8, 7.8), "BEAT ROLL → DROP")
            }
            DjTransitionStyle::EchoDrop => {
                // 4 beats echo build + 6 beats slam + dub echo tail (~4.5 - 6.8s)
                ((beat_secs * 10.0).clamp(4.2, 6.8), "ECHO OUT → SLAM")
            }
            DjTransitionStyle::ClubPhrase | DjTransitionStyle::Auto => (
                transition_secs.clamp(5.0, 16.0),
                if (beatmatch_ratio - 1.0).abs() > 0.002 {
                    "BASS-SWAP SYNC"
                } else {
                    "CLUB BASS-SWAP"
                },
            ),
            DjTransitionStyle::FilterSweep => (transition_secs.clamp(4.0, 14.0), "FILTER SWEEP"),
        };

        Self {
            style,
            fx_label,
            total_frames: (effective_secs * sr) as u64,
            elapsed_frames: 0,
            start_beatmatch_ratio: beatmatch_ratio.clamp(0.91, 1.09),
            deck_a_gain,
            deck_b_gain,
            beat_frames,
            lp_a: StereoBiquad::lowpass(250.0, 0.707, sr),
            lp_b: StereoBiquad::lowpass(250.0, 0.707, sr),
            sweep_hp_a: StereoBiquad::highpass(30.0, 1.15, sr),
            echo: StereoDubEcho::new(eff_bpm),
            roll_buf: Vec::with_capacity(beat_frames * 2),
            roll_pos: 0.0,
            brake_speed: 1.0,
            deck_b_buf: Vec::with_capacity(8192),
            deck_b_pos: 0.0,
        }
    }

    pub fn progress(&self) -> f32 {
        if self.total_frames == 0 {
            1.0
        } else {
            (self.elapsed_frames as f32 / self.total_frames as f32).clamp(0.0, 1.0)
        }
    }

    pub fn is_done(&self) -> bool {
        self.elapsed_frames >= self.total_frames
    }

    /// True if Deck B should cue directly to its detected DROP point instead of gentle intro!
    pub fn wants_drop_entry(&self) -> bool {
        matches!(
            self.style,
            DjTransitionStyle::RollDrop | DjTransitionStyle::EchoDrop
        )
    }

    pub fn push_deck_b(&mut self, interleaved: &[f32]) {
        self.deck_b_buf.extend_from_slice(interleaved);
    }

    pub fn deck_b_available_frames(&self) -> usize {
        let total = self.deck_b_buf.len() / 2;
        total.saturating_sub(self.deck_b_pos.floor() as usize + 2)
    }

    pub fn mix_frames(&mut self, deck_a: &[f32], out: &mut Vec<f32>) -> usize {
        let frames_a = deck_a.len() / 2;
        let max_b = self.deck_b_available_frames();
        let n_frames = frames_a
            .min(max_b)
            .min((self.total_frames - self.elapsed_frames) as usize);
        if n_frames == 0 {
            return 0;
        }

        out.reserve(n_frames * 2);
        let sr = OUTPUT_SAMPLE_RATE as f32;

        for i in 0..n_frames {
            let t = self.progress();
            let al = deck_a[i * 2] * self.deck_a_gain;
            let ar = deck_a[i * 2 + 1] * self.deck_a_gain;

            let (ml, mr) = match self.style {
                DjTransitionStyle::RollDrop => {
                    // Phase 1 (0..0.52): Capture first full beat of Deck A, then stutter-roll 1/2 -> 1/4 -> 1/8 + rising HPF!
                    // Phase 2 (0.52..0.64): Short Vinyl Brake slowdown + Dub Echo ring-out (clears the floor!)
                    // Phase 3 (0.64..1.00): SLAM DROP! Deck B hits at 100% punch while Deck A's dub echo fades!
                    if t < 0.52 {
                        let (sig_l, sig_r) = if self.roll_buf.len() < self.beat_frames * 2 {
                            self.roll_buf.push(al);
                            self.roll_buf.push(ar);
                            (al, ar)
                        } else {
                            // Progressive club snare/beat roll: 1/2 -> 1/4 -> 1/8 -> 1/16 beat!
                            let roll_div = if t < 0.28 {
                                2usize
                            } else if t < 0.40 {
                                4usize
                            } else if t < 0.48 {
                                8usize
                            } else {
                                12usize
                            };
                            let slice_frames = (self.beat_frames / roll_div).max(1600);
                            let idx = (self.roll_pos as usize) % slice_frames;
                            self.roll_pos += 1.0;
                            // Tiny 64-sample edge micro-fade to eliminate loop boundary click
                            let edge = if idx < 48 {
                                idx as f32 / 48.0
                            } else if idx + 48 > slice_frames {
                                (slice_frames - idx) as f32 / 48.0
                            } else {
                                1.0
                            };
                            (
                                self.roll_buf[idx * 2] * edge,
                                self.roll_buf[idx * 2 + 1] * edge,
                            )
                        };

                        if self.elapsed_frames % 64 == 0 {
                            let sweep_t = (t / 0.52).clamp(0.0, 1.0);
                            let hz = 45.0 * (58.0f32).powf(sweep_t); // 45 Hz -> 2600 Hz
                            self.sweep_hp_a.set_highpass(hz, 1.25, sr);
                        }
                        let (fl, fr) = self.sweep_hp_a.process(sig_l, sig_r);
                        let (el, er) = self.echo.process(fl, fr, 0.35 + t * 0.5, 0.62);
                        (fl + el * 0.45, fr + er * 0.45)
                    } else if t < 0.64 {
                        // Vinyl brake pitch-down stop into a tiny club silence breath with dub echo!
                        let bt = ((t - 0.52) / 0.12).clamp(0.0, 1.0);
                        self.brake_speed = (1.0 - bt as f64 * 0.92).max(0.06);
                        let (vl, vr) = if self.roll_buf.len() >= 4 {
                            let total_f = self.roll_buf.len() / 2;
                            let idx0 = (self.roll_pos.floor() as usize) % total_f;
                            let idx1 = (idx0 + 1) % total_f;
                            let frac = (self.roll_pos - self.roll_pos.floor()) as f32;
                            self.roll_pos += self.brake_speed;
                            let env = (1.0 - bt).powf(1.4);
                            (
                                (self.roll_buf[idx0 * 2] * (1.0 - frac)
                                    + self.roll_buf[idx1 * 2] * frac)
                                    * env,
                                (self.roll_buf[idx0 * 2 + 1] * (1.0 - frac)
                                    + self.roll_buf[idx1 * 2 + 1] * frac)
                                    * env,
                            )
                        } else {
                            (0.0, 0.0)
                        };
                        let (el, er) = self.echo.process(vl, vr, 0.55 * (1.0 - bt), 0.65);
                        (vl * 0.7 + el * 0.65, vr * 0.7 + er * 0.65)
                    } else {
                        // SLAM DROP! Deck B explodes in at native speed right on the beat!
                        let dt = ((t - 0.64) / 0.36).clamp(0.0, 1.0);
                        let b_env = (dt / 0.015).clamp(0.0, 1.0); // crisp 25ms anti-click slam
                        let idx0 = self.deck_b_pos.floor() as usize;
                        let bl = self.deck_b_buf[idx0 * 2] * self.deck_b_gain * b_env;
                        let br = self.deck_b_buf[idx0 * 2 + 1] * self.deck_b_gain * b_env;
                        self.deck_b_pos += 1.0;

                        // Echo tail from Deck A dissolves naturally over Deck B's drop!
                        let (el, er) = self.echo.process(0.0, 0.0, 0.0, 0.58 * (1.0 - dt * 0.5));
                        let echo_fade = (1.0 - dt).powf(1.5) * 0.55;
                        (bl + el * echo_fade, br + er * echo_fade)
                    }
                }
                DjTransitionStyle::EchoDrop => {
                    // Phase 1 (0..0.44): Deck A washes into warm BPM-synced Dub Echo + gentle HPF
                    // Phase 2 (0.44..1.00): Deck A cuts cleanly, Deck B slams in over rhythmic Dub Echo tail!
                    if t < 0.44 {
                        let et = (t / 0.44).clamp(0.0, 1.0);
                        if self.elapsed_frames % 64 == 0 {
                            let hz = 35.0 * (38.0f32).powf(et); // 35 Hz -> 1330 Hz
                            self.sweep_hp_a.set_highpass(hz, 0.95, sr);
                        }
                        let (fl, fr) = self.sweep_hp_a.process(al, ar);
                        let dry_g = 1.0 - et * 0.35;
                        let (el, er) = self.echo.process(fl, fr, 0.45 + et * 0.45, 0.64);
                        (fl * dry_g + el * 0.55, fr * dry_g + er * 0.55)
                    } else {
                        let dt = ((t - 0.44) / 0.56).clamp(0.0, 1.0);
                        let b_env = (dt / 0.02).clamp(0.0, 1.0);
                        let idx0 = self.deck_b_pos.floor() as usize;
                        let bl = self.deck_b_buf[idx0 * 2] * self.deck_b_gain * b_env;
                        let br = self.deck_b_buf[idx0 * 2 + 1] * self.deck_b_gain * b_env;
                        self.deck_b_pos += 1.0;

                        let (el, er) = self.echo.process(0.0, 0.0, 0.0, 0.60 * (1.0 - dt * 0.4));
                        let echo_fade = (1.0 - dt).powf(1.3) * 0.62;
                        (bl + el * echo_fade, br + er * echo_fade)
                    }
                }
                DjTransitionStyle::ClubPhrase | DjTransitionStyle::Auto => {
                    // True beatmatched Dual-Deck 250 Hz Bass-Swap + HPF exit + Echo tail!
                    let ratio = if (self.start_beatmatch_ratio - 1.0).abs() > 0.001 {
                        let ramp = ((t - 0.35) / 0.65).clamp(0.0, 1.0);
                        let smooth = ramp * ramp * (3.0 - 2.0 * ramp);
                        self.start_beatmatch_ratio + (1.0 - self.start_beatmatch_ratio) * smooth
                    } else {
                        1.0
                    };

                    let idx0 = self.deck_b_pos.floor() as usize;
                    let frac = (self.deck_b_pos - idx0 as f64) as f32;
                    let idx1 = idx0 + 1;
                    let bl = (self.deck_b_buf[idx0 * 2] * (1.0 - frac)
                        + self.deck_b_buf[idx1 * 2] * frac)
                        * self.deck_b_gain;
                    let br = (self.deck_b_buf[idx0 * 2 + 1] * (1.0 - frac)
                        + self.deck_b_buf[idx1 * 2 + 1] * frac)
                        * self.deck_b_gain;
                    self.deck_b_pos += ratio as f64;

                    let (a_low_l, a_low_r) = self.lp_a.process(al, ar);
                    let (a_hi_l, a_hi_r) = (al - a_low_l, ar - a_low_r);
                    let (b_low_l, b_low_r) = self.lp_b.process(bl, br);
                    let (b_hi_l, b_hi_r) = (bl - b_low_l, br - b_low_r);

                    let b_hi_g = (t / 0.50).clamp(0.0, 1.0);
                    let a_hi_g = ((1.0 - t) / 0.55).clamp(0.0, 1.0);

                    // Crisp club bass swap at midpoint (t = 0.45..0.55)
                    let bass_t = ((t - 0.45) / 0.10).clamp(0.0, 1.0);
                    let a_low_g = (1.0 - bass_t).sqrt();
                    let b_low_g = bass_t.sqrt();

                    // Subtle dub echo wash on outgoing Deck A highs during final 35%
                    let echo_send = ((t - 0.50) / 0.25).clamp(0.0, 1.0) * (1.0 - t);
                    let (el, er) = self.echo.process(a_hi_l, a_hi_r, echo_send * 0.55, 0.52);

                    (
                        a_low_l * a_low_g
                            + a_hi_l * a_hi_g
                            + b_low_l * b_low_g
                            + b_hi_l * b_hi_g
                            + el * 0.32,
                        a_low_r * a_low_g
                            + a_hi_r * a_hi_g
                            + b_low_r * b_low_g
                            + b_hi_r * b_hi_g
                            + er * 0.32,
                    )
                }
                DjTransitionStyle::FilterSweep => {
                    let ratio = if (self.start_beatmatch_ratio - 1.0).abs() > 0.001 {
                        let ramp = ((t - 0.35) / 0.65).clamp(0.0, 1.0);
                        self.start_beatmatch_ratio + (1.0 - self.start_beatmatch_ratio) * ramp
                    } else {
                        1.0
                    };
                    let idx0 = self.deck_b_pos.floor() as usize;
                    let frac = (self.deck_b_pos - idx0 as f64) as f32;
                    let idx1 = idx0 + 1;
                    let bl = (self.deck_b_buf[idx0 * 2] * (1.0 - frac)
                        + self.deck_b_buf[idx1 * 2] * frac)
                        * self.deck_b_gain;
                    let br = (self.deck_b_buf[idx0 * 2 + 1] * (1.0 - frac)
                        + self.deck_b_buf[idx1 * 2 + 1] * frac)
                        * self.deck_b_gain;
                    self.deck_b_pos += ratio as f64;

                    if self.elapsed_frames % 64 == 0 {
                        let hz = 30.0 * (80.0f32).powf(t);
                        self.sweep_hp_a.set_highpass(hz, 1.05, sr);
                    }
                    let (fa_l, fa_r) = self.sweep_hp_a.process(al, ar);
                    let ga = (t * PI * 0.5).cos();
                    let gb = (t * PI * 0.5).sin();
                    (fa_l * ga + bl * gb, fa_r * ga + br * gb)
                }
            };

            let clip = |x: f32| {
                if x.abs() <= 0.95 {
                    x
                } else {
                    x.signum() * (0.95 + 0.05 * ((x.abs() - 0.95) / 0.05).tanh())
                }
            };
            out.push(clip(ml));
            out.push(clip(mr));

            self.elapsed_frames += 1;
        }

        let consumed = self.deck_b_pos.floor() as usize;
        if consumed >= 2048 {
            self.deck_b_buf.drain(..consumed * 2);
            self.deck_b_pos -= consumed as f64;
        }

        n_frames
    }

    pub fn drain_remaining_deck_b(&mut self) -> Vec<f32> {
        let start = (self.deck_b_pos.floor() as usize * 2).min(self.deck_b_buf.len());
        self.deck_b_buf.drain(start..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_camelot_and_beatmatch() {
        assert_eq!(camelot_distance("8A", "8A"), 0);
        assert_eq!(camelot_distance("8A", "9A"), 1);
        assert_eq!(camelot_distance("8A", "8B"), 1);
        assert_eq!(camelot_distance("12A", "1A"), 1);

        assert!(is_bpm_compatible(128.0, 124.0));
        assert!(is_bpm_compatible(170.0, 85.0));
        assert!(!is_bpm_compatible(140.0, 95.0));
    }

    #[test]
    fn test_auto_picks_club_fx_for_unmixable_bpms() {
        let a = TrackDjAnalysis {
            bpm: 92.0,
            ..TrackDjAnalysis::fallback(180.0)
        };
        let b = TrackDjAnalysis {
            bpm: 150.0,
            energy: 0.85,
            ..TrackDjAnalysis::fallback(180.0)
        };
        assert_eq!(
            pick_auto_club_style(Some(&a), Some(&b), 0),
            DjTransitionStyle::RollDrop
        );
        assert_eq!(
            pick_auto_club_style(Some(&a), Some(&b), 1),
            DjTransitionStyle::EchoDrop
        );
    }

    #[test]
    fn test_roll_drop_and_echo_drop_dsp_stay_bounded() {
        for style in [
            DjTransitionStyle::RollDrop,
            DjTransitionStyle::EchoDrop,
            DjTransitionStyle::ClubPhrase,
            DjTransitionStyle::FilterSweep,
        ] {
            let mut proc = DjTransitionProcessor::new(style, 5.0, 128.0, 1.02, 1.0, 1.0);
            let deck_a = vec![0.45f32; 4096];
            let deck_b = vec![-0.35f32; 8192];
            proc.push_deck_b(&deck_b);
            let mut out = Vec::new();
            let n = proc.mix_frames(&deck_a, &mut out);
            assert!(n > 0);
            assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        }
    }

    #[test]
    fn test_harmonic_plan_orders_matching_tracks_together() {
        let mk = |bpm: f32, cam: &str| {
            Some(TrackDjAnalysis {
                bpm,
                camelot: cam.into(),
                key_name: cam.into(),
                intro_cue_secs: 0.0,
                drop_cue_secs: 15.0,
                mid_exit_secs: 70.0,
                outro_cue_secs: 180.0,
                beat_offset_secs: 0.0,
                energy: 0.7,
            })
        };
        let list = vec![mk(128.0, "8A"), mk(90.0, "2B"), mk(126.0, "9A")];
        let order = plan_dj_mix_order(&list, list[0].as_ref());
        assert_eq!(order, vec![0, 2, 1]);
    }
}
