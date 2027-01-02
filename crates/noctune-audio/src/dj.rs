use crate::dsp::OUTPUT_SAMPLE_RATE;
use crate::source::{open_media_source, TrackMediaInput};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use stratum_dsp::{analyze_audio, AnalysisConfig, Key};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Clean, musical Club DJ transition styles (zero harsh cuts, zero vocal-stutter glitches!).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DjTransitionStyle {
    /// Smart Club DJ: Beatmatched 3-band Bass-Swap when BPMs match (±8% or ×2/÷2),
    /// Velvet Reverb/Echo Wash-Out when BPMs differ ("mix the unmixable" cleanly!).
    #[default]
    Auto,
    /// Velvet Club Wash-Out: Deck A melts smoothly into warm stereo reverb + dub echo as Deck B enters clean!
    EchoDrop,
    /// Beatmatched 3-Band EQ Bass-Swap with vocal-mid ducking so vocals never clash!
    ClubPhrase,
    /// Smooth resonant High-Pass Filter Sweep + equal-power blend
    FilterSweep,
    /// Tight Radio Beat Mix (short 5s smooth energy crossfade)
    RollDrop,
}

impl DjTransitionStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Авто-DJ",
            Self::EchoDrop => "Wash-Out",
            Self::ClubPhrase => "Bass-Swap",
            Self::FilterSweep => "Фильтр",
            Self::RollDrop => "Быстрый",
        }
    }

    pub fn from_str_id(s: &str) -> Self {
        match s {
            "echo_drop" | "wash_out" => Self::EchoDrop,
            "club_phrase" | "bass_swap" => Self::ClubPhrase,
            "filter_sweep" => Self::FilterSweep,
            "roll_drop" | "quick_cut" => Self::RollDrop,
            _ => Self::Auto,
        }
    }

    pub fn as_str_id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::EchoDrop => "echo_drop",
            Self::ClubPhrase => "club_phrase",
            Self::FilterSweep => "filter_sweep",
            Self::RollDrop => "roll_drop",
        }
    }
}

/// Pacing mode for DJ sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DjSetMode {
    /// Party / Club set: mixes smoothly in the middle of each track (~50–75s) into the next track!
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
    /// First musical beat after leading silence (never cuts mid-lyric!)
    pub intro_cue_secs: f64,
    /// Kept for backwards compat — always aligned to clean phrase start
    pub drop_cue_secs: f64,
    /// Mid-track phrase exit point (~50–72s in, snapped to 4-bar downbeat) for Party sets
    pub mid_exit_secs: f64,
    /// End-of-track outro cue point for Full-Track mode
    pub outro_cue_secs: f64,
    pub beat_offset_secs: f64,
    pub energy: f32,
}

impl TrackDjAnalysis {
    pub fn fallback(duration_secs: f64) -> Self {
        let dur = if duration_secs.is_finite() {
            duration_secs.max(0.0)
        } else {
            0.0
        };
        let max_mid = (dur - 2.0).max(0.0);
        let mid = if dur <= 16.0 {
            (dur * 0.5).clamp(0.0, max_mid)
        } else {
            let cap = (dur - 12.0).max(0.0).min(max_mid);
            (dur * 0.48).clamp(42.0_f64.min(cap), 72.0_f64.min(cap))
        };
        Self {
            bpm: 124.0,
            camelot: String::new(),
            key_name: String::new(),
            intro_cue_secs: 0.0,
            drop_cue_secs: 0.0,
            mid_exit_secs: mid,
            outro_cue_secs: (dur - 10.0).max(0.0),
            beat_offset_secs: 0.0,
            energy: 0.6,
        }
    }
}

/// Analyze a track's BPM, beat grid, Camelot key, and clean musical cue points via `stratum-dsp`.
pub fn analyze_track_media(media: &TrackMediaInput, duration_ms: u64) -> Result<TrackDjAnalysis> {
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
        .ok_or_else(|| anyhow::anyhow!("No audio track for DJ analysis"))?;
    let track_id = track.id;
    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(|cp| cp.audio())
        .ok_or_else(|| anyhow::anyhow!("No audio codec parameters for DJ analysis"))?;
    let mut sample_rate = audio_params.sample_rate.filter(|&r| r > 0).unwrap_or(44_100);
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(audio_params, &AudioDecoderOptions::default())?;

    // Decode up to 44 seconds of mono PCM (lean RAM + fast ~120ms analysis)
    let mut max_samples = (sample_rate as usize).saturating_mul(44);
    let mut mono = Vec::with_capacity(max_samples.min(44_100 * 44));
    let mut interleaved = Vec::<f32>::new();

    while mono.len() < max_samples {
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
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let pkt_rate = decoded.spec().rate();
        if pkt_rate > 0 && pkt_rate != sample_rate {
            if mono.len() >= (sample_rate as usize).saturating_mul(4) {
                break;
            }
            sample_rate = pkt_rate;
            max_samples = (sample_rate as usize).saturating_mul(44);
            mono.clear();
        }
        let channels = decoded.spec().channels().count().max(1);
        decoded.copy_to_vec_interleaved(&mut interleaved);
        let inv_ch = 1.0 / channels as f32;
        for frame in interleaved.chunks_exact(channels) {
            let sum: f32 = frame.iter().copied().sum();
            mono.push(sum * inv_ch);
            if mono.len() >= max_samples {
                break;
            }
        }
    }

    let duration_secs =
        (duration_ms as f64 / 1000.0).max(mono.len() as f64 / sample_rate.max(1) as f64);
    if mono.len() < (sample_rate as usize).saturating_mul(4) {
        return Ok(TrackDjAnalysis::fallback(duration_secs));
    }

    // 1. Find clean leading-silence skip ONLY (never jump into the middle of vocals!)
    let block = (sample_rate as usize / 20).max(1); // 50ms blocks
    let mut intro_secs = 0.0f64;
    let mut found_intro = false;
    let mut energy_sum = 0.0f64;
    let mut energy_blocks = 0usize;
    for (bi, chunk) in mono.chunks(block).enumerate() {
        let sq: f64 = chunk.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sq / chunk.len().max(1) as f64).sqrt() as f32;
        energy_sum += rms as f64;
        energy_blocks += 1;
        if !found_intro && rms > 0.015 {
            // Back off 50ms so the very first transient/attack is preserved 100% intact!
            intro_secs = ((bi as f64) * 0.05 - 0.05).max(0.0);
            found_intro = true;
        }
    }
    let avg_rms = (energy_sum / energy_blocks.max(1) as f64) as f32;
    let avg_energy = (avg_rms * 3.2).clamp(0.05, 1.0);

    // 2. Run stratum-dsp BPM + beat grid + Camelot musical key analysis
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

    let raw_beat_offset = res
        .beat_grid
        .downbeats
        .first()
        .or_else(|| res.beat_grid.beats.first())
        .copied()
        .unwrap_or(0.0) as f64;
    let beat_offset_secs = if raw_beat_offset.is_finite() {
        raw_beat_offset.max(0.0)
    } else {
        0.0
    };

    let snap_to_bar = |target: f64| -> f64 {
        if bpm > 45.0 {
            let bar_secs = (60.0 / bpm as f64) * 4.0;
            let n_bars = ((target - beat_offset_secs) / bar_secs).round().max(1.0);
            return (beat_offset_secs + n_bars * bar_secs).max(0.0);
        }
        target
    };

    // Never skip more than 5 seconds of leading silence at start of track
    intro_secs = if intro_secs.is_finite() {
        intro_secs.clamp(0.0, 5.0)
    } else {
        0.0
    };

    // Mid-Track Party Exit Cue: play ~50–68 seconds of the track, snapped to a 4-bar downbeat!
    let max_mid = (duration_secs - 2.0).max(0.0);
    let mid_exit_secs = if duration_secs <= 16.0 {
        snap_to_bar(duration_secs * 0.5).clamp(0.0, max_mid)
    } else {
        let mid_cap = (duration_secs - 10.0).max(0.0).min(max_mid);
        let raw_cap = (duration_secs - 12.0).max(0.0).min(mid_cap);
        let raw_mid = (duration_secs * 0.48).clamp(45.0_f64.min(raw_cap), 68.0_f64.min(raw_cap));
        let min_mid = (intro_secs + 32.0)
            .min((duration_secs * 0.60).max(0.0))
            .min(mid_cap);
        snap_to_bar(raw_mid).clamp(min_mid, mid_cap)
    };

    // Full-Track Outro Cue: ~10–12s before end, snapped to bar
    let max_outro = (duration_secs - 4.0).max(0.0);
    let min_outro = (duration_secs - 16.0)
        .max(intro_secs + 8.0)
        .min(max_outro);
    let raw_outro = (duration_secs - 11.0).max(intro_secs + 12.0);
    let outro_cue_secs = snap_to_bar(raw_outro).clamp(min_outro, max_outro);

    Ok(TrackDjAnalysis {
        bpm,
        camelot,
        key_name,
        intro_cue_secs: intro_secs,
        drop_cue_secs: intro_secs,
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
    // Keep pitch shift gentle (±6% max!) so vocals never sound chipmunked or sluggish
    if (best - 1.0).abs() <= 0.06 {
        best
    } else {
        1.0
    }
}

/// Check if two tracks can be directly beatmatched (within ±6% or half/double time).
pub fn is_bpm_compatible(bpm_a: f32, bpm_b: f32) -> bool {
    if bpm_a <= 45.0 || bpm_b <= 45.0 {
        return false;
    }
    let candidates = [bpm_a / bpm_b, (bpm_a * 2.0) / bpm_b, (bpm_a * 0.5) / bpm_b];
    candidates.into_iter().any(|r| (r - 1.0).abs() <= 0.06)
}

/// Automatically pick the smoothest musical transition for a pair of tracks!
pub fn pick_auto_club_style(
    a: Option<&TrackDjAnalysis>,
    b: Option<&TrackDjAnalysis>,
    _transition_counter: u64,
) -> DjTransitionStyle {
    let bpm_a = a.map(|x| x.bpm).unwrap_or(0.0);
    let bpm_b = b.map(|x| x.bpm).unwrap_or(0.0);

    if is_bpm_compatible(bpm_a, bpm_b) {
        DjTransitionStyle::ClubPhrase
    } else {
        // Different BPMs ("mix the unmixable"): smooth Reverb + Echo Wash-Out into clean Deck B entry!
        DjTransitionStyle::EchoDrop
    }
}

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
        let Some(&prev) = order.last() else {
            break;
        };
        let prev_a = analyses[prev].as_ref();
        let Some(next) = (0..n)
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
        else {
            break;
        };
        used[next] = true;
        order.push(next);
    }

    order
}

// ─────────────────────────── Clean Club DJ DSP (100% Bounds-Safe!) ───────────────────────────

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
        let mut f = Self::identity();
        f.set_lowpass(freq_hz, q, sample_rate);
        f
    }

    fn highpass(freq_hz: f32, q: f32, sample_rate: f32) -> Self {
        let mut f = Self::identity();
        f.set_highpass(freq_hz, q, sample_rate);
        f
    }

    fn peaking(freq_hz: f32, q: f32, gain_db: f32, sample_rate: f32) -> Self {
        let mut f = Self::identity();
        f.set_peaking(freq_hz, q, gain_db, sample_rate);
        f
    }

    fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }

    fn set_lowpass(&mut self, freq_hz: f32, q: f32, sample_rate: f32) {
        let w0 = 2.0 * PI * (freq_hz.clamp(25.0, sample_rate * 0.45) / sample_rate);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.25));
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
        let alpha = w0.sin() / (2.0 * q.max(0.25));
        let a0 = 1.0 + alpha;
        self.b0 = ((1.0 + cos_w0) * 0.5) / a0;
        self.b1 = -(1.0 + cos_w0) / a0;
        self.b2 = ((1.0 + cos_w0) * 0.5) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    fn set_peaking(&mut self, freq_hz: f32, q: f32, gain_db: f32, sample_rate: f32) {
        let a = 10.0f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (freq_hz.clamp(80.0, sample_rate * 0.42) / sample_rate);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.3));
        let a0 = 1.0 + alpha / a;
        self.b0 = (1.0 + alpha * a) / a0;
        self.b1 = (-2.0 * cos_w0) / a0;
        self.b2 = (1.0 - alpha * a) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha / a) / a0;
    }

    #[inline]
    fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let l = if l.is_finite() { l } else { 0.0 };
        let r = if r.is_finite() { r } else { 0.0 };
        let ol = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * ol + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * ol;

        let or = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * or + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * or;

        (ol, or)
    }
}

/// Lush warm stereo cloud reverb + tempo-synced echo (Pioneer DJM Wash-Out / Space Reverb).
struct VelvetWashReverb {
    // 4 mutually-prime parallel damped comb delays (stereo decorrelated)
    combs_l: [Vec<f32>; 4],
    combs_r: [Vec<f32>; 4],
    pos_l: [usize; 4],
    pos_r: [usize; 4],
    damp_l: [f32; 4],
    damp_r: [f32; 4],
    // BPM-synced subtle dub echo tap
    echo_l: Vec<f32>,
    echo_r: Vec<f32>,
    echo_pos: usize,
    hp: StereoBiquad,
    lp: StereoBiquad,
}

impl VelvetWashReverb {
    fn new(bpm: f32) -> Self {
        let sr = OUTPUT_SAMPLE_RATE as f32;
        let eff_bpm = if bpm > 50.0 && bpm < 220.0 { bpm } else { 124.0 };
        let echo_frames = (((60.0 / eff_bpm) * 0.5 * sr) as usize).clamp(6_000, 36_000);
        // Classic Schroeder/Freeverb-tuned prime lengths scaled for 48 kHz
        let lens_l = [1557, 1617, 1491, 1422];
        let lens_r = [1580, 1640, 1514, 1445];
        Self {
            combs_l: lens_l.map(|n| vec![0.0; n]),
            combs_r: lens_r.map(|n| vec![0.0; n]),
            pos_l: [0; 4],
            pos_r: [0; 4],
            damp_l: [0.0; 4],
            damp_r: [0.0; 4],
            echo_l: vec![0.0; echo_frames],
            echo_r: vec![0.0; echo_frames],
            echo_pos: 0,
            hp: StereoBiquad::highpass(260.0, 0.707, sr),
            lp: StereoBiquad::lowpass(4200.0, 0.707, sr),
        }
    }

    #[inline]
    fn process(&mut self, in_l: f32, in_r: f32, send: f32, decay: f32) -> (f32, f32) {
        let in_l = if in_l.is_finite() { in_l } else { 0.0 };
        let in_r = if in_r.is_finite() { in_r } else { 0.0 };
        let send = if send.is_finite() { send } else { 0.0 };
        let (fl, fr) = self.hp.process(in_l * send, in_r * send);
        let (fl, fr) = self.lp.process(fl, fr);
        let fl = if fl.is_finite() { fl } else { 0.0 };
        let fr = if fr.is_finite() { fr } else { 0.0 };

        let fb = if decay.is_finite() {
            decay.clamp(0.45, 0.86)
        } else {
            0.72
        };
        let damp = 0.35f32;
        let mut sum_l = 0.0f32;
        let mut sum_r = 0.0f32;

        for c in 0..4 {
            let pl = self.pos_l[c];
            let yl = self.combs_l[c][pl];
            let yl = if yl.is_finite() { yl } else { 0.0 };
            self.damp_l[c] = yl * (1.0 - damp) + self.damp_l[c] * damp;
            self.combs_l[c][pl] = fl + self.damp_l[c] * fb;
            self.pos_l[c] = (pl + 1) % self.combs_l[c].len();
            sum_l += yl;

            let pr = self.pos_r[c];
            let yr = self.combs_r[c][pr];
            let yr = if yr.is_finite() { yr } else { 0.0 };
            self.damp_r[c] = yr * (1.0 - damp) + self.damp_r[c] * damp;
            self.combs_r[c][pr] = fr + self.damp_r[c] * fb;
            self.pos_r[c] = (pr + 1) % self.combs_r[c].len();
            sum_r += yr;
        }

        // Subtle rhythmic 1/2-beat echo layered into the velvet wash
        let el = self.echo_l[self.echo_pos];
        let er = self.echo_r[self.echo_pos];
        let el = if el.is_finite() { el } else { 0.0 };
        let er = if er.is_finite() { er } else { 0.0 };
        self.echo_l[self.echo_pos] = fl * 0.55 + (el * 0.6 + er * 0.4) * (fb * 0.62);
        self.echo_r[self.echo_pos] = fr * 0.55 + (er * 0.6 + el * 0.4) * (fb * 0.62);
        self.echo_pos = (self.echo_pos + 1) % self.echo_l.len();

        let out_l = sum_l * 0.24 + el * 0.30;
        let out_r = sum_r * 0.24 + er * 0.30;
        (
            if out_l.is_finite() { out_l } else { 0.0 },
            if out_r.is_finite() { out_r } else { 0.0 },
        )
    }
}

#[inline]
fn smoothstep(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Real-time 100% bounds-safe Club Dual-Deck DJ Transition Processor (48 kHz stereo).
pub struct DjTransitionProcessor {
    pub style: DjTransitionStyle,
    pub fx_label: &'static str,
    pub total_frames: u64,
    pub elapsed_frames: u64,
    pub start_beatmatch_ratio: f32,
    pub deck_a_gain: f32,
    pub deck_b_gain: f32,
    lp_a: StereoBiquad,
    lp_b: StereoBiquad,
    vocal_duck_a: StereoBiquad,
    sweep_a: StereoBiquad,
    wash: VelvetWashReverb,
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
        let safe_secs = if transition_secs.is_finite() {
            transition_secs
        } else {
            8.0
        };
        let safe_ratio = if beatmatch_ratio.is_finite() {
            beatmatch_ratio.clamp(0.94, 1.06)
        } else {
            1.0
        };
        let safe_gain_a = if deck_a_gain.is_finite() {
            deck_a_gain.max(0.0)
        } else {
            1.0
        };
        let safe_gain_b = if deck_b_gain.is_finite() {
            deck_b_gain.max(0.0)
        } else {
            1.0
        };
        let (effective_secs, fx_label) = match style {
            DjTransitionStyle::EchoDrop => (safe_secs.clamp(5.0, 11.0), "WASH-OUT MIX"),
            DjTransitionStyle::ClubPhrase | DjTransitionStyle::Auto => (
                safe_secs.clamp(6.0, 14.0),
                if (safe_ratio - 1.0).abs() > 0.002 {
                    "BASS-SWAP SYNC"
                } else {
                    "CLUB BASS-SWAP"
                },
            ),
            DjTransitionStyle::FilterSweep => (safe_secs.clamp(5.0, 12.0), "FILTER SWEEP"),
            DjTransitionStyle::RollDrop => (safe_secs.clamp(3.5, 5.0), "QUICK MIX"),
        };

        Self {
            style,
            fx_label,
            total_frames: (effective_secs * sr) as u64,
            elapsed_frames: 0,
            start_beatmatch_ratio: safe_ratio,
            deck_a_gain: safe_gain_a,
            deck_b_gain: safe_gain_b,
            lp_a: StereoBiquad::lowpass(220.0, 0.707, sr),
            lp_b: StereoBiquad::lowpass(220.0, 0.707, sr),
            vocal_duck_a: StereoBiquad::peaking(1800.0, 0.75, 0.0, sr),
            sweep_a: StereoBiquad::highpass(24.0, 0.80, sr),
            wash: VelvetWashReverb::new(bpm_a),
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

    pub fn push_deck_b(&mut self, interleaved: &[f32]) {
        self.deck_b_buf.extend_from_slice(interleaved);
    }

    /// Safe number of output frames we can produce without EVER out-of-bounds reading `deck_b_buf`,
    /// accounting for worst-case beatmatch speed ratio (`<= 1.08`).
    pub fn deck_b_available_frames(&self) -> usize {
        let total_frames = self.deck_b_buf.len() / 2;
        let cur = self.deck_b_pos.floor() as usize;
        let raw_avail = total_frames.saturating_sub(cur + 4);
        // Scale down by max possible ratio (1.10) so deck_b_pos + n * ratio ALWAYS stays strictly in bounds!
        ((raw_avail as f64) / 1.10).floor() as usize
    }

    #[inline]
    fn sample_deck_b(&mut self, step: f64) -> (f32, f32) {
        let total_frames = self.deck_b_buf.len() / 2;
        if total_frames < 2 {
            return (0.0, 0.0);
        }
        let max_idx = total_frames - 2;
        let idx0 = (self.deck_b_pos.floor() as usize).min(max_idx);
        let frac = (self.deck_b_pos - idx0 as f64).clamp(0.0, 1.0) as f32;
        let idx1 = idx0 + 1;
        let l = (self.deck_b_buf[idx0 * 2] * (1.0 - frac) + self.deck_b_buf[idx1 * 2] * frac)
            * self.deck_b_gain;
        let r = (self.deck_b_buf[idx0 * 2 + 1] * (1.0 - frac)
            + self.deck_b_buf[idx1 * 2 + 1] * frac)
            * self.deck_b_gain;
        self.deck_b_pos += step;
        (
            if l.is_finite() { l } else { 0.0 },
            if r.is_finite() { r } else { 0.0 },
        )
    }

    pub fn mix_frames(&mut self, deck_a: &[f32], out: &mut Vec<f32>) -> usize {
        let frames_a = deck_a.len() / 2;
        let max_b = self.deck_b_available_frames();
        let n_frames = frames_a
            .min(max_b)
            .min(self.total_frames.saturating_sub(self.elapsed_frames) as usize);
        if n_frames == 0 {
            return 0;
        }

        out.reserve(n_frames * 2);
        let sr = OUTPUT_SAMPLE_RATE as f32;

        for i in 0..n_frames {
            let t = self.progress();
            let raw_al = deck_a[i * 2] * self.deck_a_gain;
            let raw_ar = deck_a[i * 2 + 1] * self.deck_a_gain;
            let al = if raw_al.is_finite() { raw_al } else { 0.0 };
            let ar = if raw_ar.is_finite() { raw_ar } else { 0.0 };

            let (ml, mr) = match self.style {
                DjTransitionStyle::EchoDrop => {
                    // Velvet Club Wash-Out (ZERO abrupt cuts!):
                    // 0.00..0.55: Deck A smoothly loses bass + melts into lush stereo reverb/echo cloud
                    // 0.35..0.85: Deck B enters smoothly from its clean start with full clarity
                    // 0.55..1.00: Deck A's warm reverb cloud floats gently behind Deck B and fades to 0
                    let a_dry_env = 1.0 - smoothstep((t - 0.10) / 0.50);
                    let a_bass_cut = 1.0 - smoothstep(t / 0.32);

                    let (a_low_l, a_low_r) = self.lp_a.process(al, ar);
                    let (a_hi_l, a_hi_r) = (al - a_low_l, ar - a_low_r);
                    let a_shaped_l = a_low_l * a_bass_cut + a_hi_l;
                    let a_shaped_r = a_low_r * a_bass_cut + a_hi_r;

                    // Send swells smoothly up to t=0.45 then smoothly drops to 0 by t=0.65 (only tail rings!)
                    let send_up = smoothstep(t / 0.35);
                    let send_down = 1.0 - smoothstep((t - 0.42) / 0.22);
                    let wash_send = send_up * send_down * 0.72;
                    let (wl, wr) = self.wash.process(a_hi_l, a_hi_r, wash_send, 0.80);
                    let wash_out_gain = (1.0 - smoothstep((t - 0.65) / 0.35)) * 0.75;

                    // Deck B starts cleanly at t = 0.32 and rises smoothly into full mix
                    let (bl, br) = if t >= 0.32 {
                        let b_env = smoothstep((t - 0.32) / 0.36);
                        let (raw_bl, raw_br) = self.sample_deck_b(1.0);
                        (raw_bl * b_env, raw_br * b_env)
                    } else {
                        (0.0, 0.0)
                    };

                    (
                        a_shaped_l * a_dry_env + wl * wash_out_gain + bl,
                        a_shaped_r * a_dry_env + wr * wash_out_gain + br,
                    )
                }
                DjTransitionStyle::ClubPhrase | DjTransitionStyle::Auto => {
                    // Pro 3-Band Club Mix:
                    // - Gentle tempo beatmatch ramp back to 1.0x
                    // - Smooth vocal-mid ducking (-7 dB @ 1.8 kHz) on outgoing Deck A so vocals NEVER clash!
                    // - Smooth 220 Hz Bass-Swap across midpoint (t = 0.40..0.60)
                    // - Delicate stereo reverb tail on Deck A exit
                    let ratio = if (self.start_beatmatch_ratio - 1.0).abs() > 0.001 {
                        let r = smoothstep((t - 0.35) / 0.65);
                        self.start_beatmatch_ratio + (1.0 - self.start_beatmatch_ratio) * r
                    } else {
                        1.0
                    };
                    let (bl, br) = self.sample_deck_b(ratio as f64);

                    if self.elapsed_frames.is_multiple_of(64) {
                        // Gently scoop vocal presence on Deck A (-7 dB) as Deck B takes over
                        let duck_db = -7.5 * smoothstep((t - 0.15) / 0.45);
                        self.vocal_duck_a.set_peaking(1800.0, 0.75, duck_db, sr);
                    }
                    let (al_d, ar_d) = self.vocal_duck_a.process(al, ar);

                    let (a_low_l, a_low_r) = self.lp_a.process(al_d, ar_d);
                    let (a_hi_l, a_hi_r) = (al_d - a_low_l, ar_d - a_low_r);
                    let (b_low_l, b_low_r) = self.lp_b.process(bl, br);
                    let (b_hi_l, b_hi_r) = (bl - b_low_l, br - b_low_r);

                    // Equal-power S-curves for highs/mids
                    let hi_theta = smoothstep(t) * PI * 0.5;
                    let a_hi_g = hi_theta.cos();
                    let b_hi_g = hi_theta.sin();

                    // Clean Bass-Swap across center without bass doubling or dips
                    let bass_theta = smoothstep((t - 0.38) / 0.24) * PI * 0.5;
                    let a_low_g = bass_theta.cos();
                    let b_low_g = bass_theta.sin();

                    let wash_send = smoothstep((t - 0.40) / 0.25) * (1.0 - smoothstep((t - 0.65) / 0.25)) * 0.35;
                    let (wl, wr) = self.wash.process(a_hi_l, a_hi_r, wash_send, 0.72);
                    let wash_g = (1.0 - smoothstep((t - 0.75) / 0.25)) * 0.45;

                    (
                        a_low_l * a_low_g
                            + a_hi_l * a_hi_g
                            + b_low_l * b_low_g
                            + b_hi_l * b_hi_g
                            + wl * wash_g,
                        a_low_r * a_low_g
                            + a_hi_r * a_hi_g
                            + b_low_r * b_low_g
                            + b_hi_r * b_hi_g
                            + wr * wash_g,
                    )
                }
                DjTransitionStyle::FilterSweep => {
                    let ratio = if (self.start_beatmatch_ratio - 1.0).abs() > 0.001 {
                        let r = smoothstep((t - 0.35) / 0.65);
                        self.start_beatmatch_ratio + (1.0 - self.start_beatmatch_ratio) * r
                    } else {
                        1.0
                    };
                    let (bl, br) = self.sample_deck_b(ratio as f64);

                    if self.elapsed_frames.is_multiple_of(64) {
                        let hz = 24.0 * (75.0f32).powf(smoothstep(t)); // smooth 24 Hz -> 1800 Hz
                        self.sweep_a.set_highpass(hz, 0.82, sr);
                    }
                    let (fa_l, fa_r) = self.sweep_a.process(al, ar);
                    let theta = smoothstep(t) * PI * 0.5;
                    (
                        fa_l * theta.cos() + bl * theta.sin(),
                        fa_r * theta.cos() + br * theta.sin(),
                    )
                }
                DjTransitionStyle::RollDrop => {
                    // Tight clean 4-5s equal-power Quick Mix
                    let (bl, br) = self.sample_deck_b(1.0);
                    let theta = smoothstep(t) * PI * 0.5;
                    (
                        al * theta.cos() + bl * theta.sin(),
                        ar * theta.cos() + br * theta.sin(),
                    )
                }
            };

            let clip = |x: f32| {
                if !x.is_finite() {
                    0.0
                } else if x.abs() <= 0.94 {
                    x
                } else {
                    x.signum() * (0.94 + 0.06 * ((x.abs() - 0.94) / 0.06).tanh())
                }
            };
            out.push(clip(ml));
            out.push(clip(mr));

            self.elapsed_frames += 1;
        }

        let consumed = self.deck_b_pos.floor() as usize;
        if consumed >= 2048 && consumed * 2 <= self.deck_b_buf.len() {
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
    fn test_auto_picks_washout_for_unmixable_bpms() {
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
            DjTransitionStyle::EchoDrop
        );
    }

    #[test]
    fn test_all_dj_styles_never_panic_even_at_max_beatmatch_ratio() {
        for style in [
            DjTransitionStyle::EchoDrop,
            DjTransitionStyle::ClubPhrase,
            DjTransitionStyle::FilterSweep,
            DjTransitionStyle::RollDrop,
        ] {
            let mut proc = DjTransitionProcessor::new(style, 4.0, 128.0, 1.08, 1.0, 1.0);
            // Exact regression test for the 9216-sample boundary panic!
            let deck_a = vec![0.45f32; 9216];
            let deck_b = vec![-0.35f32; 9216];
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
                drop_cue_secs: 0.0,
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

    #[test]
    fn test_short_track_fallback_mid_exit_within_duration() {
        for dur in [0.0, 1.0, 4.0, 8.0, 12.0, 15.9, 16.0, 20.0, 180.0, f64::NAN] {
            let a = TrackDjAnalysis::fallback(dur);
            assert!(a.mid_exit_secs.is_finite());
            assert!(a.outro_cue_secs.is_finite());
            if dur.is_finite() && dur > 2.0 {
                assert!(
                    a.mid_exit_secs <= dur - 2.0 + 1e-9,
                    "dur={dur}, mid_exit_secs={}",
                    a.mid_exit_secs
                );
            }
        }
    }

    #[test]
    fn test_dj_processor_sanitizes_nan_params_and_samples() {
        for style in [
            DjTransitionStyle::EchoDrop,
            DjTransitionStyle::ClubPhrase,
            DjTransitionStyle::FilterSweep,
            DjTransitionStyle::RollDrop,
        ] {
            let mut proc =
                DjTransitionProcessor::new(style, f32::NAN, f32::NAN, f32::NAN, f32::NAN, f32::NAN);
            assert!(proc.total_frames > 0);
            assert!(!proc.is_done());
            assert!(proc.start_beatmatch_ratio.is_finite());

            let mut deck_a = vec![0.3f32; 4096];
            let mut deck_b = vec![-0.3f32; 4096];
            deck_a[0] = f32::NAN;
            deck_a[1] = f32::INFINITY;
            deck_b[2] = f32::NAN;
            proc.push_deck_b(&deck_b);
            let mut out = Vec::new();
            let n = proc.mix_frames(&deck_a, &mut out);
            assert!(n > 0);
            assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));

            // Subsequent finite block must not remain latched at NaN/0 from VelvetWashReverb
            let clean_a = vec![0.25f32; 4096];
            let clean_b = vec![0.25f32; 4096];
            proc.push_deck_b(&clean_b);
            out.clear();
            let n2 = proc.mix_frames(&clean_a, &mut out);
            assert!(n2 > 0);
            assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        }
    }
}
