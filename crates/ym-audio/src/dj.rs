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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DjTransitionStyle {
    #[default]
    BassSwap,
    FilterSweep,
    SmoothPower,
    QuickCut,
}

impl DjTransitionStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::BassSwap => "Bass-Swap",
            Self::FilterSweep => "Filter Sweep",
            Self::SmoothPower => "Плавный",
            Self::QuickCut => "Быстрый",
        }
    }

    pub fn from_str_id(s: &str) -> Self {
        match s {
            "filter_sweep" => Self::FilterSweep,
            "smooth_power" => Self::SmoothPower,
            "quick_cut" => Self::QuickCut,
            _ => Self::BassSwap,
        }
    }

    pub fn as_str_id(self) -> &'static str {
        match self {
            Self::BassSwap => "bass_swap",
            Self::FilterSweep => "filter_sweep",
            Self::SmoothPower => "smooth_power",
            Self::QuickCut => "quick_cut",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DjConfig {
    pub enabled: bool,
    pub style: DjTransitionStyle,
    pub transition_secs: f32,
    pub beatmatch: bool,
}

impl Default for DjConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            style: DjTransitionStyle::BassSwap,
            transition_secs: 10.0,
            beatmatch: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackDjAnalysis {
    pub bpm: f32,
    pub camelot: String,
    pub key_name: String,
    pub intro_cue_secs: f64,
    pub outro_cue_secs: f64,
    pub beat_offset_secs: f64,
    pub energy: f32,
}

impl TrackDjAnalysis {
    pub fn fallback(duration_secs: f64) -> Self {
        Self {
            bpm: 0.0,
            camelot: String::new(),
            key_name: String::new(),
            intro_cue_secs: 0.0,
            outro_cue_secs: (duration_secs - 10.0).max(0.0),
            beat_offset_secs: 0.0,
            energy: 0.5,
        }
    }
}

/// Analyze a track's BPM, beat grid, Camelot musical key, and smart DJ cue points using `stratum-dsp`.
/// Decodes up to 48 seconds of mono audio to stay super fast (~100-200ms) even on streamed FLACs.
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

    // Decode up to 48 seconds of mono audio (enough for accurate tempo + HPCP key + intro cue)
    let max_samples = (sample_rate as usize).saturating_mul(48);
    let mut mono = Vec::with_capacity(max_samples.min(44_100 * 48));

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

    // 1. Find intro cue: first 100ms block where RMS exceeds -32 dBFS (skip dead leading silence)
    let block = (sample_rate as usize / 10).max(1);
    let mut intro_secs = 0.0f64;
    let mut energy_sum = 0.0f64;
    let mut energy_blocks = 0usize;
    let mut found_intro = false;
    for (bi, chunk) in mono.chunks(block).enumerate() {
        let sq: f64 = chunk.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sq / chunk.len().max(1) as f64).sqrt();
        energy_sum += rms;
        energy_blocks += 1;
        if !found_intro && rms > 0.028 {
            intro_secs = (bi as f64) * 0.1;
            found_intro = true;
        }
    }
    let avg_energy = if energy_blocks > 0 {
        ((energy_sum / energy_blocks as f64) as f32 * 3.2).clamp(0.05, 1.0)
    } else {
        0.5
    };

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

    // Snap intro cue to the nearest downbeat/beat near the start (cap at 12s so we never skip vocals)
    let beat_offset_secs = res
        .beat_grid
        .downbeats
        .first()
        .or_else(|| res.beat_grid.beats.first())
        .copied()
        .unwrap_or(0.0) as f64;

    if !res.beat_grid.downbeats.is_empty() && intro_secs < 10.0 {
        if let Some(&db) = res
            .beat_grid
            .downbeats
            .iter()
            .find(|&&t| (t as f64) >= (intro_secs - 0.15).max(0.0))
        {
            if (db as f64) <= 10.0 {
                intro_secs = db as f64;
            }
        }
    }
    intro_secs = intro_secs.clamp(0.0, (duration_secs * 0.18).min(10.0));

    // Align outro cue roughly 10-14 seconds before track end, snapped to beat period
    let mut outro_secs = (duration_secs - 11.0).max(intro_secs + 12.0);
    if bpm > 0.0 {
        let bar_secs = (60.0 / bpm as f64) * 4.0;
        if bar_secs > 0.5 {
            let n_bars = ((outro_secs - beat_offset_secs) / bar_secs).round().max(1.0);
            let snapped = beat_offset_secs + n_bars * bar_secs;
            if snapped < duration_secs - 4.0 && snapped > intro_secs + 10.0 {
                outro_secs = snapped;
            }
        }
    }

    Ok(TrackDjAnalysis {
        bpm,
        camelot,
        key_name,
        intro_cue_secs: intro_secs,
        outro_cue_secs: outro_secs.min((duration_secs - 3.0).max(0.0)),
        beat_offset_secs,
        energy: avg_energy,
    })
}

/// Compute Camelot Wheel harmonic distance between two keys (`"8A"`, `"9B"`, etc.).
/// `0` = identical, `1` = harmonic match (±1 step or relative major/minor), `2` = energy boost (+2).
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
    // Only beatmatch if within ±8% so vocals/pitch never sound chipmunked
    if (best - 1.0).abs() <= 0.08 {
        best
    } else {
        1.0
    }
}

/// Score transition compatibility between two tracks (lower = smoother DJ transition).
pub fn dj_transition_cost(a: &TrackDjAnalysis, b: &TrackDjAnalysis) -> f32 {
    let bpm_cost = if a.bpm > 45.0 && b.bpm > 45.0 {
        let ratio = compute_beatmatch_ratio(a.bpm, b.bpm);
        if (ratio - 1.0).abs() <= 0.08 {
            ((ratio - 1.0).abs() * 100.0) * 1.2
        } else {
            let d1 = (a.bpm - b.bpm).abs();
            let d2 = (a.bpm * 2.0 - b.bpm).abs();
            let d3 = (a.bpm * 0.5 - b.bpm).abs();
            d1.min(d2).min(d3) * 0.45 + 10.0
        }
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

    // Pick starting track closest to anchor (or lowest-to-mid energy analyzed track)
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

// ─────────────────────────── Real-Time Dual-Deck DJ DSP ───────────────────────────

/// Stereo 2nd-order Butterworth Low-Pass / High-Pass filter for DJ Bass-Swap & Filter Sweep.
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

/// Real-time dual-deck DJ transition processor (runs at 48 kHz stereo inside `decoder_loop`).
pub struct DjTransitionProcessor {
    pub style: DjTransitionStyle,
    pub total_frames: u64,
    pub elapsed_frames: u64,
    pub start_beatmatch_ratio: f32,
    pub deck_a_gain: f32,
    pub deck_b_gain: f32,
    lp_a: StereoBiquad,
    lp_b: StereoBiquad,
    sweep_hp_a: StereoBiquad,
    // Deck B fractional accumulator for beatmatch tempo ramp
    deck_b_buf: Vec<f32>,
    deck_b_pos: f64,
}

impl DjTransitionProcessor {
    pub fn new(
        style: DjTransitionStyle,
        transition_secs: f32,
        beatmatch_ratio: f32,
        deck_a_gain: f32,
        deck_b_gain: f32,
    ) -> Self {
        let effective_secs = match style {
            DjTransitionStyle::QuickCut => transition_secs.min(4.0).max(2.0),
            _ => transition_secs.clamp(3.0, 18.0),
        };
        let sr = OUTPUT_SAMPLE_RATE as f32;
        Self {
            style,
            total_frames: (effective_secs * sr) as u64,
            elapsed_frames: 0,
            start_beatmatch_ratio: beatmatch_ratio.clamp(0.92, 1.08),
            deck_a_gain,
            deck_b_gain,
            lp_a: StereoBiquad::lowpass(250.0, 0.707, sr),
            lp_b: StereoBiquad::lowpass(250.0, 0.707, sr),
            sweep_hp_a: StereoBiquad::highpass(30.0, 0.95, sr),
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

    /// Push newly decoded 48 kHz interleaved stereo samples from Deck B into the beatmatch buffer.
    pub fn push_deck_b(&mut self, interleaved: &[f32]) {
        self.deck_b_buf.extend_from_slice(interleaved);
    }

    pub fn deck_b_available_frames(&self) -> usize {
        let total = self.deck_b_buf.len() / 2;
        total.saturating_sub(self.deck_b_pos.floor() as usize + 2)
    }

    /// Mix `deck_a` (interleaved stereo) with buffered `deck_b` samples into `out`.
    /// Returns number of stereo frames consumed from `deck_a`.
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

            // Smooth tempo ramp: start matched to Deck A's BPM, ease back to Deck B native 1.0x
            let ratio = if (self.start_beatmatch_ratio - 1.0).abs() > 0.001 {
                let ramp = ((t - 0.35) / 0.65).clamp(0.0, 1.0);
                let smooth = ramp * ramp * (3.0 - 2.0 * ramp);
                self.start_beatmatch_ratio + (1.0 - self.start_beatmatch_ratio) * smooth
            } else {
                1.0
            };

            // Read Deck A stereo frame
            let al = deck_a[i * 2] * self.deck_a_gain;
            let ar = deck_a[i * 2 + 1] * self.deck_a_gain;

            // Interpolate Deck B stereo frame at fractional beatmatch position
            let idx0 = self.deck_b_pos.floor() as usize;
            let frac = (self.deck_b_pos - idx0 as f64) as f32;
            let idx1 = idx0 + 1;
            let bl = (self.deck_b_buf[idx0 * 2] * (1.0 - frac) + self.deck_b_buf[idx1 * 2] * frac)
                * self.deck_b_gain;
            let br = (self.deck_b_buf[idx0 * 2 + 1] * (1.0 - frac)
                + self.deck_b_buf[idx1 * 2 + 1] * frac)
                * self.deck_b_gain;
            self.deck_b_pos += ratio as f64;

            let (ml, mr) = match self.style {
                DjTransitionStyle::BassSwap => {
                    // Split both decks into Sub/Bass (<250 Hz) and Mid+High (>=250 Hz)
                    let (a_low_l, a_low_r) = self.lp_a.process(al, ar);
                    let (a_hi_l, a_hi_r) = (al - a_low_l, ar - a_low_r);

                    let (b_low_l, b_low_r) = self.lp_b.process(bl, br);
                    let (b_hi_l, b_hi_r) = (bl - b_low_l, br - b_low_r);

                    // Deck B highs rise smoothly in first 55%, Deck A highs drop smoothly in last 55%
                    let b_hi_g = (t / 0.55).clamp(0.0, 1.0);
                    let a_hi_g = ((1.0 - t) / 0.55).clamp(0.0, 1.0);

                    // Classic DJ bass swap right across the middle (t = 0.44..0.56): zero muddy bass clash!
                    let bass_t = ((t - 0.44) / 0.12).clamp(0.0, 1.0);
                    let a_low_g = (1.0 - bass_t).sqrt();
                    let b_low_g = bass_t.sqrt();

                    (
                        a_low_l * a_low_g + a_hi_l * a_hi_g + b_low_l * b_low_g + b_hi_l * b_hi_g,
                        a_low_r * a_low_g + a_hi_r * a_hi_g + b_low_r * b_low_g + b_hi_r * b_hi_g,
                    )
                }
                DjTransitionStyle::FilterSweep => {
                    // Update resonant HPF sweep every 64 frames to keep CPU near zero
                    if self.elapsed_frames % 64 == 0 {
                        let hz = 30.0 * (80.0f32).powf(t); // exponential 30 Hz -> 2400 Hz
                        self.sweep_hp_a.set_highpass(hz, 1.05, sr);
                    }
                    let (fa_l, fa_r) = self.sweep_hp_a.process(al, ar);
                    let ga = (t * PI * 0.5).cos();
                    let gb = (t * PI * 0.5).sin();
                    (fa_l * ga + bl * gb, fa_r * ga + br * gb)
                }
                DjTransitionStyle::SmoothPower | DjTransitionStyle::QuickCut => {
                    let ga = (t * PI * 0.5).cos();
                    let gb = (t * PI * 0.5).sin();
                    (al * ga + bl * gb, ar * ga + br * gb)
                }
            };

            // Gentle soft-clip protection if combined peaks exceed 0.96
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

        // Compact consumed Deck B samples periodically
        let consumed = self.deck_b_pos.floor() as usize;
        if consumed >= 2048 {
            self.deck_b_buf.drain(..consumed * 2);
            self.deck_b_pos -= consumed as f64;
        }

        n_frames
    }

    /// Return any leftover unconsumed Deck B samples so Deck B continues seamlessly with zero drop!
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

        let r1 = compute_beatmatch_ratio(128.0, 124.0);
        assert!((r1 - 128.0 / 124.0).abs() < 1e-4);
        // Double-time match (170 vs 85 BPM)
        let r2 = compute_beatmatch_ratio(170.0, 85.0);
        assert!((r2 - 1.0).abs() < 1e-4);
        // Too far apart (>8%) -> keep 1.0
        assert_eq!(compute_beatmatch_ratio(140.0, 100.0), 1.0);
    }

    #[test]
    fn test_dj_bass_swap_mix_produces_clean_audio() {
        let mut proc = DjTransitionProcessor::new(DjTransitionStyle::BassSwap, 4.0, 1.02, 1.0, 1.0);
        let deck_a = vec![0.4f32; 2048];
        let deck_b = vec![-0.3f32; 4096];
        proc.push_deck_b(&deck_b);
        let mut out = Vec::new();
        let n = proc.mix_frames(&deck_a, &mut out);
        assert_eq!(n, 1024);
        assert_eq!(out.len(), 2048);
        assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }

    #[test]
    fn test_harmonic_plan_orders_matching_tracks_together() {
        let mk = |bpm: f32, cam: &str| {
            Some(TrackDjAnalysis {
                bpm,
                camelot: cam.into(),
                key_name: cam.into(),
                intro_cue_secs: 0.0,
                outro_cue_secs: 180.0,
                beat_offset_secs: 0.0,
                energy: 0.7,
            })
        };
        let list = vec![
            mk(128.0, "8A"),
            mk(90.0, "2B"),
            mk(126.0, "9A"),
        ];
        let order = plan_dj_mix_order(&list, list[0].as_ref());
        // Should keep 128/8A -> 126/9A adjacent instead of jumping to 90/2B first!
        assert_eq!(order, vec![0, 2, 1]);
    }
}
