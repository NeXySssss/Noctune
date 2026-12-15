use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

pub const OUTPUT_SAMPLE_RATE: u32 = 48_000;
pub const EQ_BANDS_HZ: [f32; 10] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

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
pub struct EqSettings {
    pub enabled: bool,
    /// Gains in dB (-12.0 ..= +12.0) for the 10 bands in `EQ_BANDS_HZ`.
    pub gains_db: [f32; 10],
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
            gains_db: [0.0; 10],
            preset_name: "Плоский".into(),
        }
    }

    pub fn presets() -> Vec<(&'static str, [f32; 10])> {
        vec![
            ("Плоский", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
            ("Бас", [5.0, 4.5, 3.0, 1.0, 0.0, 0.0, 0.5, 1.0, 1.5, 1.5]),
            ("Рок", [3.5, 2.5, 1.0, -1.0, -0.5, 1.0, 2.5, 3.0, 3.5, 3.0]),
            ("Электроника", [4.5, 3.5, 1.5, 0.0, -1.5, 1.0, 1.5, 2.5, 3.5, 4.0]),
            ("Вокал", [-2.0, -1.5, -0.5, 1.5, 3.0, 3.5, 2.5, 1.0, 0.0, -1.0]),
            ("Джаз", [2.5, 1.5, 0.5, 1.5, -1.0, -1.0, 0.0, 1.5, 2.5, 3.0]),
            ("Акустика", [2.0, 1.5, 0.5, 0.5, 1.5, 1.5, 2.0, 2.5, 2.0, 1.5]),
        ]
    }
}

#[derive(Debug, Clone, Copy)]
struct Biquad {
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
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
            return;
        }
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (freq_hz / sample_rate).clamp(0.0001, 0.48);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;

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

pub struct DspProcessor {
    sample_rate: f32,
    eq_enabled: bool,
    bands: [Biquad; 10],
    /// Smoothly ramped volume gain (10 ms ramp)
    current_gain: f32,
    target_gain: f32,
    /// Instant 8 ms pause/play envelope (0.0 = paused, 1.0 = playing)
    play_env: f32,
    play_target: f32,
    norm_gain: f32,
}

impl DspProcessor {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate as f32,
            eq_enabled: false,
            bands: [Biquad::bypass(); 10],
            current_gain: studio_gain(0.5),
            target_gain: studio_gain(0.5),
            play_env: 0.0,
            play_target: 0.0,
            norm_gain: 1.0,
        }
    }

    pub fn set_volume(&mut self, vol: f32, muted: bool) {
        self.target_gain = if muted { 0.0 } else { studio_gain(vol) };
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.play_target = if playing { 1.0 } else { 0.0 };
    }

    pub fn set_norm_gain(&mut self, norm: f32) {
        self.norm_gain = norm.clamp(0.1, 3.0);
    }

    pub fn apply_eq(&mut self, eq: &EqSettings) {
        self.eq_enabled = eq.enabled;
        for (i, &freq) in EQ_BANDS_HZ.iter().enumerate() {
            let db = eq.gains_db[i].clamp(-12.0, 12.0);
            self.bands[i].set_peaking(freq, self.sample_rate, 1.41, db);
        }
    }

    pub fn is_effectively_silent(&self) -> bool {
        self.play_target == 0.0 && self.play_env < 0.0002
    }

    /// Process interleaved stereo f32 frames in-place with smooth ramps, EQ, normalization, and soft-clip safety.
    pub fn process_interleaved(&mut self, samples: &mut [f32]) {
        // 10 ms volume ramp, 8 ms pause/play ramp
        let vol_step = 1.0 / (self.sample_rate * 0.010).max(1.0);
        let env_step = 1.0 / (self.sample_rate * 0.008).max(1.0);

        for frame in samples.chunks_exact_mut(2) {
            // Ramp volume gain
            let diff_g = self.target_gain - self.current_gain;
            if diff_g.abs() <= vol_step {
                self.current_gain = self.target_gain;
            } else {
                self.current_gain += diff_g.signum() * vol_step;
            }

            // Ramp play/pause envelope
            let diff_e = self.play_target - self.play_env;
            if diff_e.abs() <= env_step {
                self.play_env = self.play_target;
            } else {
                self.play_env += diff_e.signum() * env_step;
            }

            let mut l = frame[0];
            let mut r = frame[1];

            if self.eq_enabled {
                for b in &mut self.bands {
                    let (nl, nr) = b.process_stereo(l, r);
                    l = nl;
                    r = nr;
                }
            }

            let total_gain = self.current_gain * self.play_env * self.norm_gain;
            // Gentle soft-limiter if EQ boosts push above 1.0
            let sl = (l * total_gain).clamp(-1.0, 1.0);
            let sr = (r * total_gain).clamp(-1.0, 1.0);
            frame[0] = sl;
            frame[1] = sr;
        }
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
}
