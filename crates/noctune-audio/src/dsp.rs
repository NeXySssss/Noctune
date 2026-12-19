use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

pub const OUTPUT_SAMPLE_RATE: u32 = 48_000;
pub const EQ_BANDS_COUNT: usize = 32;

/// Standard 32-band 1/3-octave graphic EQ center frequencies (16 Hz .. 20 kHz, ISO 266).
pub const EQ_BANDS_HZ: [f32; EQ_BANDS_COUNT] = [
    16.0, 20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0,
    400.0, 500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0,
    6300.0, 8000.0, 10000.0, 12500.0, 16000.0, 20000.0,
];

pub const EQ_BAND_LABELS: [&str; EQ_BANDS_COUNT] = [
    "16", "20", "25", "31.5", "40", "50", "63", "80", "100", "125", "160", "200", "250", "315",
    "400", "500", "630", "800", "1k", "1.25k", "1.6k", "2k", "2.5k", "3.15k", "4k", "5k", "6.3k",
    "8k", "10k", "12.5k", "16k", "20k",
];

/// Exact 1/3-octave Q factor: sqrt(2^(1/3)) / (2^(1/3) - 1) ≈ 4.318
const ONE_THIRD_OCTAVE_Q: f32 = 4.318;

fn default_eq_gains() -> Vec<f32> {
    vec![0.0; EQ_BANDS_COUNT]
}

/// Studio perceptual volume curve validated with Antelope Zen Quadro headphones:
/// - 0% -> exact silence (0.0)
/// - 1% -> ~-68 dB (ultra-fine control in 0..12% range!)
/// - 5% -> ~-48 dB
/// - 10% -> ~-38 dB
/// - 12%..100% -> smooth logarithmic curve (-35 dB .. 0 dB)
pub fn studio_gain(v: f32) -> f32 {
    if v <= 0.0005 {
        return 0.0;
    }
    let c = v.clamp(0.0, 1.0);
    let base = 10f32.powf(-2.0 * (1.0 - c));
    let taper = if c < 0.12 {
        (c / 0.12).powf(1.35)
    } else {
        1.0
    };
    base * taper
}

/// Compute linear ReplayGain/R128 normalization multiplier (target -14 LUFS, peak-safe to -1 dBFS).
pub fn r128_gain(integrated_lufs: f32, true_peak_db: f32) -> f32 {
    if !integrated_lufs.is_finite() || integrated_lufs == 0.0 {
        return 1.0;
    }
    let target_lufs = -14.0f32;
    let mut gain_db = (target_lufs - integrated_lufs).clamp(-12.0, 8.0);
    if true_peak_db.is_finite() {
        let max_safe_db = -1.0 - true_peak_db;
        if gain_db > max_safe_db {
            gain_db = max_safe_db;
        }
    }
    10f32.powf(gain_db / 20.0)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EqSettings {
    pub enabled: bool,
    /// Preamp gain in dB (-12.0 ..= +6.0) to compensate headroom when boosting bands.
    pub preamp_db: f32,
    /// Gains in dB (-12.0 ..= +12.0) for the 32 bands in `EQ_BANDS_HZ`.
    /// Stored as `Vec<f32>` so legacy 10-band `settings.json` files load cleanly without failing.
    #[serde(default = "default_eq_gains")]
    pub gains_db: Vec<f32>,
    pub preset_name: String,
}

impl Default for EqSettings {
    fn default() -> Self {
        Self::flat()
    }
}

impl EqSettings {
    pub fn flat() -> Self {
        Self {
            enabled: false,
            preamp_db: 0.0,
            gains_db: vec![0.0; EQ_BANDS_COUNT],
            preset_name: "Плоский".into(),
        }
    }

    /// Always returns an exact 32-band array, gracefully migrating legacy 10-band configs if present.
    pub fn normalized_gains(&self) -> [f32; EQ_BANDS_COUNT] {
        let mut out = [0.0f32; EQ_BANDS_COUNT];
        if self.gains_db.len() == EQ_BANDS_COUNT {
            for (dst, &src) in out.iter_mut().zip(self.gains_db.iter()) {
                *dst = if src.is_finite() {
                    src.clamp(-12.0, 12.0)
                } else {
                    0.0
                };
            }
        } else if self.gains_db.len() == 10 {
            // Smoothly interpolate legacy 10-band octave gains across 32 1/3-octave bands
            const LEGACY_HZ: [f32; 10] = [
                32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
            ];
            for (i, &hz) in EQ_BANDS_HZ.iter().enumerate() {
                let lf = hz.log2();
                let val = if lf <= LEGACY_HZ[0].log2() {
                    self.gains_db[0]
                } else if lf >= LEGACY_HZ[9].log2() {
                    self.gains_db[9]
                } else {
                    let mut v = 0.0;
                    for k in 0..9 {
                        let a = LEGACY_HZ[k].log2();
                        let b = LEGACY_HZ[k + 1].log2();
                        if lf >= a && lf <= b {
                            let t = (lf - a) / (b - a);
                            v = self.gains_db[k] + (self.gains_db[k + 1] - self.gains_db[k]) * t;
                            break;
                        }
                    }
                    v
                };
                out[i] = val.clamp(-12.0, 12.0);
            }
        } else {
            for (dst, &src) in out.iter_mut().zip(self.gains_db.iter()) {
                *dst = if src.is_finite() {
                    src.clamp(-12.0, 12.0)
                } else {
                    0.0
                };
            }
        }
        out
    }

    pub fn ensure_32(&mut self) {
        if self.gains_db.len() != EQ_BANDS_COUNT {
            self.gains_db = self.normalized_gains().to_vec();
        }
    }

    pub fn set_gain(&mut self, i: usize, db: f32) {
        self.ensure_32();
        if i < EQ_BANDS_COUNT {
            self.gains_db[i] = db.clamp(-12.0, 12.0);
        }
    }

    /// Studio 32-band 1/3-octave presets (name, preamp_db, 32 gains in dB).
    pub fn presets() -> Vec<(&'static str, f32, [f32; EQ_BANDS_COUNT])> {
        vec![
            ("Плоский", 0.0, [0.0; EQ_BANDS_COUNT]),
            (
                "Бас",
                -2.0,
                [
                    2.0, 3.0, 4.0, 5.0, 5.5, 5.0, 4.5, 3.5, 2.5, 1.5, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0,
                    0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0, 1.5, 1.5, 1.5, 1.0, 1.0, 0.5,
                ],
            ),
            (
                "Саб-бас",
                -3.0,
                [
                    4.5, 5.5, 6.5, 7.0, 6.5, 5.0, 3.5, 2.0, 0.5, 0.0, -0.5, -0.5, 0.0, 0.0, 0.0,
                    0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0, 1.5, 1.5, 1.0, 0.5,
                    0.0,
                ],
            ),
            (
                "V-Shape",
                -2.5,
                [
                    2.5, 3.5, 4.0, 4.5, 4.5, 4.0, 3.0, 2.0, 1.0, 0.0, -0.5, -1.0, -1.5, -2.0, -2.0,
                    -2.0, -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5, 4.0, 3.5,
                    2.5, 1.5,
                ],
            ),
            (
                "Рок",
                -2.0,
                [
                    1.5, 2.0, 2.5, 3.0, 3.5, 3.0, 2.5, 1.5, 1.0, 0.5, 0.0, -0.5, -1.0, -1.0, -0.5,
                    0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 2.5, 3.0, 3.0, 3.5, 3.5, 3.0, 3.0, 2.5, 2.0, 1.5,
                    1.0,
                ],
            ),
            (
                "Электроника",
                -2.5,
                [
                    3.0, 4.0, 4.5, 5.0, 4.5, 4.0, 3.0, 2.0, 1.0, 0.5, 0.0, -0.5, -1.0, -1.5, -1.5,
                    -1.0, -0.5, 0.5, 1.0, 1.0, 1.5, 1.5, 2.0, 2.5, 3.0, 3.5, 3.5, 4.0, 4.0, 3.5,
                    3.0, 2.0,
                ],
            ),
            (
                "Вокал",
                -1.5,
                [
                    -2.5, -2.5, -2.0, -2.0, -1.5, -1.5, -1.0, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5, 2.0,
                    2.5, 3.0, 3.0, 3.5, 3.5, 3.5, 3.0, 2.5, 2.0, 1.5, 1.0, 0.5, 0.0, -0.5, -0.5,
                    -1.0, -1.0, -1.5,
                ],
            ),
            (
                "Джаз",
                -1.5,
                [
                    1.5, 2.0, 2.5, 2.5, 2.0, 1.5, 1.5, 1.0, 0.5, 0.5, 1.0, 1.5, 1.0, 0.5, -0.5,
                    -1.0, -1.0, -1.0, -0.5, 0.0, 0.0, 0.5, 1.0, 1.5, 1.5, 2.0, 2.0, 2.5, 2.5, 3.0,
                    2.5, 2.0,
                ],
            ),
            (
                "Акустика",
                -1.5,
                [
                    1.0, 1.5, 2.0, 2.0, 2.0, 1.5, 1.5, 1.0, 0.5, 0.5, 0.5, 0.5, 1.0, 1.0, 1.5, 1.5,
                    1.5, 1.5, 1.5, 1.5, 2.0, 2.0, 2.0, 2.5, 2.5, 2.5, 2.0, 2.0, 1.5, 1.5, 1.0, 1.0,
                ],
            ),
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct Biquad {
    active: bool,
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

impl Biquad {
    fn bypass() -> Self {
        Self {
            active: false,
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

    fn set_peaking(&mut self, freq_hz: f32, sample_rate: f32, q: f32, gain_db: f32) {
        if gain_db.abs() < 0.05 {
            self.active = false;
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
            self.z1_l = 0.0;
            self.z2_l = 0.0;
            self.z1_r = 0.0;
            self.z2_r = 0.0;
            return;
        }
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (freq_hz / sample_rate).clamp(0.0001, 0.47);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;

        self.active = true;
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    #[inline]
    fn process_stereo(&mut self, l: f32, r: f32) -> (f32, f32) {
        let out_l = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * out_l;

        let out_r = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * out_r;

        (out_l, out_r)
    }
}

/// Ceiling where the stereo-linked peak limiter and protective ceiling engage (-0.13 dBFS).
/// All normal mastered audio up to -0.13 dBFS passes 100% bit-transparently (0.000% THD).
const LIMITER_THRESHOLD: f32 = 0.985;
const LIMITER_HEADROOM: f32 = 0.005; // 0.985 + 0.005 = 0.990 <= 0.99 < 1.0
const LIMITER_RELEASE_SECS: f32 = 0.100;

#[inline]
fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let ax = x.abs();
    if ax <= LIMITER_THRESHOLD {
        x
    } else {
        // C1-smooth safety catch above -0.13 dBFS, asymptotic <= 0.99
        let excess = (ax - LIMITER_THRESHOLD) / LIMITER_HEADROOM;
        x.signum() * (LIMITER_THRESHOLD + LIMITER_HEADROOM * excess.tanh())
    }
}

pub struct DspProcessor {
    sample_rate: f32,
    eq_enabled: bool,
    eq_preamp: f32,
    bands: [Biquad; EQ_BANDS_COUNT],
    active_bands: Vec<usize>,
    /// Smoothly ramped volume gain (10 ms ramp)
    current_gain: f32,
    target_gain: f32,
    /// Instant 8 ms pause/play envelope (0.0 = paused, 1.0 = playing)
    play_env: f32,
    play_target: f32,
    /// Stereo-linked transparent peak limiter gain (1.0 when below -0.13 dBFS).
    limiter_gain: f32,
    /// Fractional accumulator for source-frame position tracking under non-1.0 playback speed.
    source_frame_accum: f64,
}

impl DspProcessor {
    pub fn new(sample_rate: u32, initial_volume: f32) -> Self {
        let gain = studio_gain(initial_volume.clamp(0.0, 1.0));
        Self {
            sample_rate: sample_rate as f32,
            eq_enabled: false,
            eq_preamp: 1.0,
            bands: [Biquad::bypass(); EQ_BANDS_COUNT],
            active_bands: Vec::with_capacity(EQ_BANDS_COUNT),
            current_gain: gain,
            target_gain: gain,
            play_env: 0.0,
            play_target: 0.0,
            limiter_gain: 1.0,
            source_frame_accum: 0.0,
        }
    }

    /// Reset the play/pause fade envelope and peak limiter so route/track switches fade in cleanly.
    pub fn reset_play_env(&mut self) {
        self.play_env = 0.0;
        self.limiter_gain = 1.0;
    }

    pub fn set_volume(&mut self, vol: f32, muted: bool) {
        self.target_gain = if muted { 0.0 } else { studio_gain(vol) };
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.play_target = if playing { 1.0 } else { 0.0 };
    }

    pub fn apply_eq(&mut self, eq: &EqSettings) {
        self.eq_enabled = eq.enabled;
        let preamp_db = if eq.preamp_db.is_finite() {
            eq.preamp_db.clamp(-12.0, 6.0)
        } else {
            0.0
        };
        self.eq_preamp = 10f32.powf(preamp_db / 20.0);

        let gains = eq.normalized_gains();
        self.active_bands.clear();
        for (i, &freq) in EQ_BANDS_HZ.iter().enumerate() {
            let db = gains[i].clamp(-12.0, 12.0);
            self.bands[i].set_peaking(freq, self.sample_rate, ONE_THIRD_OCTAVE_Q, db);
            if self.bands[i].active {
                self.active_bands.push(i);
            }
        }
    }

    pub fn is_effectively_silent(&self) -> bool {
        self.play_target == 0.0 && self.play_env < 0.0002
    }

    /// Convert consumed output frames into whole source track frames at `speed`,
    /// preserving fractional remainder across audio callbacks with zero drift.
    pub fn advance_source_frames(&mut self, out_frames: f64, speed: f64) -> u64 {
        self.source_frame_accum += out_frames * speed;
        let whole = self.source_frame_accum.floor() as u64;
        self.source_frame_accum -= whole as f64;
        whole
    }

    pub fn reset_source_frame_accum(&mut self) {
        self.source_frame_accum = 0.0;
    }

    /// Stage 1: Apply 32-band EQ + preamp in-place (pre-volume, so spectrum metering reflects EQ).
    pub fn apply_eq_interleaved(&mut self, samples: &mut [f32]) {
        let run_eq =
            self.eq_enabled && (!self.active_bands.is_empty() || (self.eq_preamp - 1.0).abs() > 1e-4);
        if !run_eq {
            return;
        }
        for frame in samples.as_chunks_mut::<2>().0 {
            let mut l = frame[0] * self.eq_preamp;
            let mut r = frame[1] * self.eq_preamp;
            for &idx in &self.active_bands {
                let (nl, nr) = self.bands[idx].process_stereo(l, r);
                l = nl;
                r = nr;
            }
            frame[0] = l;
            frame[1] = r;
        }
    }

    /// Stage 2: Apply smooth 10 ms volume ramp, 8 ms play/pause envelope, and transparent
    /// stereo-linked peak limiting (0.000% THD below -0.13 dBFS, clean gain reduction on overdrive).
    pub fn apply_output_gain(&mut self, samples: &mut [f32]) {
        let vol_step = 1.0 / (self.sample_rate * 0.010).max(1.0);
        let env_step = 1.0 / (self.sample_rate * 0.008).max(1.0);
        let release_coeff =
            1.0 - (-1.0 / (self.sample_rate * LIMITER_RELEASE_SECS).max(1.0)).exp();

        for frame in samples.as_chunks_mut::<2>().0 {
            let diff_g = self.target_gain - self.current_gain;
            if diff_g.abs() <= vol_step {
                self.current_gain = self.target_gain;
            } else {
                self.current_gain += diff_g.signum() * vol_step;
            }

            let diff_e = self.play_target - self.play_env;
            if diff_e.abs() <= env_step {
                self.play_env = self.play_target;
            } else {
                self.play_env += diff_e.signum() * env_step;
            }

            let total_gain = self.current_gain * self.play_env;
            let l = frame[0] * total_gain;
            let r = frame[1] * total_gain;
            if !l.is_finite() || !r.is_finite() {
                frame[0] = 0.0;
                frame[1] = 0.0;
                continue;
            }

            let peak = l.abs().max(r.abs());
            let needed = if peak > LIMITER_THRESHOLD {
                LIMITER_THRESHOLD / peak
            } else {
                1.0
            };
            if needed < self.limiter_gain {
                self.limiter_gain = needed;
            } else if self.limiter_gain < 1.0 {
                self.limiter_gain += (needed - self.limiter_gain) * release_coeff;
                if needed >= 1.0 && (1.0 - self.limiter_gain) < 1e-5 {
                    self.limiter_gain = 1.0;
                }
            }

            if self.limiter_gain == 1.0 {
                frame[0] = l;
                frame[1] = r;
            } else {
                frame[0] = soft_limit(l * self.limiter_gain);
                frame[1] = soft_limit(r * self.limiter_gain);
            }
        }
    }

    /// Process interleaved stereo f32 frames in-place with EQ, smooth volume/pause ramps, and soft-clip safety.
    pub fn process_interleaved(&mut self, samples: &mut [f32]) {
        self.apply_eq_interleaved(samples);
        self.apply_output_gain(samples);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_studio_gain_curve() {
        assert_eq!(studio_gain(0.0), 0.0);
        let g1 = studio_gain(0.01);
        let g5 = studio_gain(0.05);
        let g10 = studio_gain(0.10);
        let g100 = studio_gain(1.0);
        assert!(g1 > 0.0 && g1 < 0.001); // ~ -68 dB
        assert!(g5 > g1 && g10 > g5);
        assert!((g100 - 1.0).abs() < 1e-5);
    }

    #[test]
    fn test_legacy_10band_migration() {
        let eq = EqSettings {
            enabled: true,
            preamp_db: 0.0,
            gains_db: vec![5.0, 4.0, 3.0, 2.0, 1.0, 0.0, -1.0, -2.0, -3.0, -4.0],
            preset_name: "Old".into(),
        };
        let g = eq.normalized_gains();
        assert_eq!(g.len(), 32);
        assert!((g[3] - 5.0).abs() < 0.2); // 31.5 Hz ≈ 32 Hz
        assert!((g[18] - 0.0).abs() < 0.2); // 1000 Hz
        assert!((g[30] - (-4.0)).abs() < 0.2); // 16000 Hz
    }

    #[test]
    fn test_32band_dsp_active_bands() {
        let mut dsp = DspProcessor::new(OUTPUT_SAMPLE_RATE, 1.0);
        let mut eq = EqSettings::flat();
        eq.enabled = true;
        eq.set_gain(3, 6.0); // 31.5 Hz +6 dB
        eq.set_gain(18, -3.0); // 1 kHz -3 dB
        dsp.apply_eq(&eq);
        assert_eq!(dsp.active_bands, vec![3, 18]);

        dsp.set_volume(1.0, false);
        dsp.set_playing(true);
        let mut buf = vec![0.25f32; 256];
        dsp.process_interleaved(&mut buf);
        assert!(buf.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }

    #[test]
    fn test_soft_limit_untouched_below_knee_and_caps_heavy_eq_overdrive() {
        // Signals <= 0.78 must remain completely untouched
        for &v in &[0.0f32, 0.1, -0.5, 0.78, -0.78] {
            assert_eq!(soft_limit(v), v);
        }
        // Extreme inputs and NaN/Inf stay strictly finite and <= 0.99
        assert_eq!(soft_limit(f32::NAN), 0.0);
        assert_eq!(soft_limit(f32::INFINITY), 0.0);
        assert!(soft_limit(10.0) <= 0.99 && soft_limit(-10.0) >= -0.99);

        // Worst-case headphone overdrive: +12 dB EQ + +6 dB preamp + volume=1.0 + 0 dBFS sine
        let mut dsp = DspProcessor::new(OUTPUT_SAMPLE_RATE, 1.0);
        let mut eq = EqSettings::flat();
        eq.enabled = true;
        eq.preamp_db = 6.0;
        for i in 0..EQ_BANDS_COUNT {
            eq.set_gain(i, 12.0);
        }
        dsp.apply_eq(&eq);
        dsp.set_playing(true);

        let frames = 2048usize;
        let mut buf = Vec::with_capacity(frames * 2);
        for n in 0..frames {
            let s = 0.99 * (2.0 * PI * 100.0 * n as f32 / OUTPUT_SAMPLE_RATE as f32).sin();
            buf.push(s);
            buf.push(-s);
        }
        dsp.process_interleaved(&mut buf);
        for (idx, &s) in buf.iter().enumerate() {
            assert!(
                s.is_finite() && s.abs() <= 0.99,
                "sample {idx} exceeded safety ceiling: {s}"
            );
        }
    }

    #[test]
    fn test_initial_volume_zero_pop_from_sample_zero() {
        for &vol in &[0.0f32, 0.15, 0.5, 1.0] {
            let dsp = DspProcessor::new(OUTPUT_SAMPLE_RATE, vol);
            let expected = studio_gain(vol);
            assert!(
                (dsp.current_gain - expected).abs() < 1e-6
                    && (dsp.target_gain - expected).abs() < 1e-6,
                "initial gain mismatch for vol={vol}: cur={}, tgt={}, exp={expected}",
                dsp.current_gain,
                dsp.target_gain
            );
        }

        // Verify desktop low-volume (0.15) does NOT produce a sample-0 spike toward 0.5
        let mut dsp = DspProcessor::new(OUTPUT_SAMPLE_RATE, 0.15);
        dsp.set_playing(true);
        let mut buf = vec![0.8f32; 64];
        dsp.process_interleaved(&mut buf);
        let max_expected = 0.8 * studio_gain(0.15) + 1e-5;
        assert!(
            buf.iter().all(|s| s.abs() <= max_expected),
            "sample-0 gain spike detected: max_expected={max_expected}, got={buf:?}"
        );
    }

    #[test]
    fn test_unity_playback_is_bit_transparent_up_to_full_mastered_peaks() {
        let mut dsp = DspProcessor::new(OUTPUT_SAMPLE_RATE, 1.0);
        dsp.set_playing(true);

        // Warm up the 8 ms play/pause envelope
        let mut warmup = vec![0.0f32; 1024];
        dsp.process_interleaved(&mut warmup);

        // Mastered stereo music with strong -0.2 dBFS peaks (0.977): bass + treble two-tone
        // must pass completely untouched (0.000% THD, 0.000% IMD, zero stereo shift).
        let frames = 2048usize;
        let mut original = Vec::with_capacity(frames * 2);
        for n in 0..frames {
            let t = n as f32 / OUTPUT_SAMPLE_RATE as f32;
            let l = 0.67 * (2.0 * PI * 60.0 * t).sin() + 0.30 * (2.0 * PI * 3000.0 * t).sin();
            let r = 0.50 * (2.0 * PI * 110.0 * t).sin() + 0.45 * (2.0 * PI * 5000.0 * t).sin();
            original.push(l);
            original.push(r);
        }
        let mut processed = original.clone();
        dsp.process_interleaved(&mut processed);

        let max_err = original
            .iter()
            .zip(processed.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_err < 1e-6,
            "expected transparent pass-through up to -0.13 dBFS, got max_err={max_err}"
        );
    }

    #[test]
    fn test_stereo_linked_limiter_preserves_pan_and_low_thd_under_eq_overdrive() {
        let mut dsp = DspProcessor::new(OUTPUT_SAMPLE_RATE, 1.0);
        dsp.set_playing(true);

        // Warm up envelope + let limiter settle on an asymmetric +6 dBFS stereo sine
        // (left = 2.0, right = 1.0 -> L/R ratio must remain 2:1!).
        let warmup_frames = 4096usize;
        let eval_frames = 4096usize;
        let mut buf = Vec::with_capacity((warmup_frames + eval_frames) * 2);
        for n in 0..(warmup_frames + eval_frames) {
            let s = (2.0 * PI * 16.0 * n as f32 / eval_frames as f32).sin();
            buf.push(2.0 * s);
            buf.push(1.0 * s);
        }
        dsp.process_interleaved(&mut buf);

        let tail = &buf[warmup_frames * 2..];
        let mut peak_l = 0.0f32;
        let mut peak_r = 0.0f32;
        for frame in tail.as_chunks::<2>().0 {
            assert!(frame[0].is_finite() && frame[0].abs() <= 0.99);
            assert!(frame[1].is_finite() && frame[1].abs() <= 0.99);
            peak_l = peak_l.max(frame[0].abs());
            peak_r = peak_r.max(frame[1].abs());
        }
        // Stereo-linked limiting preserves exact 2:1 channel ratio
        let ratio = peak_l / peak_r.max(1e-6);
        assert!(
            (ratio - 2.0).abs() < 0.02,
            "stereo-linked limiter must preserve L/R balance (expected ~2.0, got {ratio:.3})"
        );

        // Verify low THD (< 1.5%, compared to >23% with a memoryless 0.78 tanh waveshaper!)
        let dft_mag = |harmonic: usize| -> f32 {
            let k = harmonic * 16;
            let mut re = 0.0f32;
            let mut im = 0.0f32;
            for (n, frame) in tail.as_chunks::<2>().0.iter().enumerate() {
                let ang = 2.0 * PI * (k * n) as f32 / eval_frames as f32;
                re += frame[0] * ang.cos();
                im += frame[0] * ang.sin();
            }
            (re * re + im * im).sqrt() * 2.0 / eval_frames as f32
        };
        let f1 = dft_mag(1);
        let harm_sq: f32 = (2..=9).map(|h| dft_mag(h).powi(2)).sum();
        let thd_pct = 100.0 * harm_sq.sqrt() / f1.max(1e-9);
        assert!(
            thd_pct < 1.5,
            "expected clean envelope limiting THD < 1.5% at +6 dBFS overdrive, got {thd_pct:.3}%"
        );
    }
}
