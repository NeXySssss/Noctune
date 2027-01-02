use serde::{Deserialize, Serialize};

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
    if !v.is_finite() || v <= 0.0005 {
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
            let gain_at = |idx: usize| -> f32 {
                let v = self.gains_db[idx];
                if v.is_finite() {
                    v.clamp(-12.0, 12.0)
                } else {
                    0.0
                }
            };
            for (i, &hz) in EQ_BANDS_HZ.iter().enumerate() {
                let lf = hz.log2();
                let val = if lf <= LEGACY_HZ[0].log2() {
                    gain_at(0)
                } else if lf >= LEGACY_HZ[9].log2() {
                    gain_at(9)
                } else {
                    let mut v = 0.0;
                    for k in 0..9 {
                        let a = LEGACY_HZ[k].log2();
                        let b = LEGACY_HZ[k + 1].log2();
                        if lf >= a && lf <= b {
                            let t = (lf - a) / (b - a);
                            let g0 = gain_at(k);
                            let g1 = gain_at(k + 1);
                            v = g0 + (g1 - g0) * t;
                            break;
                        }
                    }
                    v
                };
                out[i] = if val.is_finite() {
                    val.clamp(-12.0, 12.0)
                } else {
                    0.0
                };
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
            self.gains_db[i] = if db.is_finite() {
                db.clamp(-12.0, 12.0)
            } else {
                0.0
            };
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
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1_l: f64,
    z2_l: f64,
    z1_r: f64,
    z2_r: f64,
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

    fn reset_state(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }

    fn set_peaking(&mut self, freq_hz: f32, sample_rate: f32, q: f32, gain_db: f32) {
        if !gain_db.is_finite()
            || !freq_hz.is_finite()
            || !sample_rate.is_finite()
            || sample_rate <= 0.0
            || !q.is_finite()
            || q <= 0.0
            || gain_db.abs() < 0.05
        {
            self.active = false;
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
            self.reset_state();
            return;
        }
        let a = 10f64.powf(f64::from(gain_db) / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * (f64::from(freq_hz) / f64::from(sample_rate)).clamp(0.0001, 0.47);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * f64::from(q));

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
    fn process_stereo(&mut self, l: f64, r: f64) -> (f64, f64) {
        let out_l = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * out_l;

        let out_r = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * out_r;

        (out_l, out_r)
    }
}

/// 2.0 ms lookahead (96 stereo frames at 48 kHz) for smooth, zero-hard-clip brickwall limiting.
pub const LOOKAHEAD_FRAMES: usize = 96;
/// Ceiling for EQ-active safety limiting (-0.105 dBFS, guarantees output <= 0.99 under heavy boost).
const EQ_LIMITER_THRESHOLD: f32 = 0.988;
/// Ceiling when EQ is bypassed (0.0 dBFS: 100% bit-identical for all 16/24-bit FLAC masters).
const TRANSPARENT_LIMITER_THRESHOLD: f32 = 1.0;
const SOFT_LIMIT_KNEE: f32 = 0.985;
const SOFT_LIMIT_HEADROOM: f32 = 0.005; // 0.985 + 0.005 = 0.990 <= 0.99 < 1.0
/// 25 ms peak-hold bridges low-frequency (40–60 Hz) half-cycles without gain ripple or pumping.
const LIMITER_HOLD_SECS: f32 = 0.025;
const LIMITER_RELEASE_SECS: f32 = 0.120;

#[inline]
fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let ax = x.abs();
    if ax <= SOFT_LIMIT_KNEE {
        x
    } else {
        // C1-smooth safety catch above -0.13 dBFS, asymptotic <= 0.99
        let excess = (ax - SOFT_LIMIT_KNEE) / SOFT_LIMIT_HEADROOM;
        x.signum() * (SOFT_LIMIT_KNEE + SOFT_LIMIT_HEADROOM * excess.tanh())
    }
}

/// Zero-allocation O(1) stereo-linked lookahead peak limiter:
/// - Passes all samples <= threshold 100% bit-identically (0.000% THD, 0.000% IMD).
/// - Ramps gain smoothly across the full 2 ms lookahead before any peak exits the delay line,
///   eliminating rising-edge hard-clipping corners.
/// - Holds peak gain for 25 ms before 120 ms exponential release so 40–60 Hz bass never pumps.
struct LookaheadLimiter {
    delay: [[f32; 2]; LOOKAHEAD_FRAMES],
    delay_pos: usize,
    sample_index: u64,
    max_deque: [(u64, f32); LOOKAHEAD_FRAMES],
    dq_head: usize,
    dq_len: usize,
    held_peak: f32,
    hold_remaining: u32,
    gain_ring: [f64; LOOKAHEAD_FRAMES],
    gain_sum: f64,
    unity_streak: usize,
}

impl LookaheadLimiter {
    fn new() -> Self {
        Self {
            delay: [[0.0; 2]; LOOKAHEAD_FRAMES],
            delay_pos: 0,
            sample_index: 0,
            max_deque: [(0, 0.0); LOOKAHEAD_FRAMES],
            dq_head: 0,
            dq_len: 0,
            held_peak: 0.0,
            hold_remaining: 0,
            gain_ring: [1.0; LOOKAHEAD_FRAMES],
            gain_sum: LOOKAHEAD_FRAMES as f64,
            unity_streak: LOOKAHEAD_FRAMES,
        }
    }

    fn reset(&mut self) {
        self.delay = [[0.0; 2]; LOOKAHEAD_FRAMES];
        self.delay_pos = 0;
        self.sample_index = 0;
        self.dq_head = 0;
        self.dq_len = 0;
        self.held_peak = 0.0;
        self.hold_remaining = 0;
        self.gain_ring = [1.0; LOOKAHEAD_FRAMES];
        self.gain_sum = LOOKAHEAD_FRAMES as f64;
        self.unity_streak = LOOKAHEAD_FRAMES;
    }

    #[inline]
    fn process_frame(
        &mut self,
        in_l: f32,
        in_r: f32,
        threshold: f32,
        eq_active: bool,
        hold_frames: u32,
        release_coeff: f32,
    ) -> (f32, f32) {
        // 1. Apply the already-ramped moving-average gain to the frame exiting the 2 ms delay line.
        let [del_l, del_r] = self.delay[self.delay_pos];
        let smooth_gain = if self.unity_streak == LOOKAHEAD_FRAMES {
            self.gain_sum = LOOKAHEAD_FRAMES as f64;
            1.0f32
        } else {
            (self.gain_sum / LOOKAHEAD_FRAMES as f64).clamp(0.0, 1.0) as f32
        };

        let (out_l, out_r) = if smooth_gain == 1.0 {
            if eq_active {
                (soft_limit(del_l), soft_limit(del_r))
            } else {
                (del_l.clamp(-1.0, 1.0), del_r.clamp(-1.0, 1.0))
            }
        } else if eq_active {
            (soft_limit(del_l * smooth_gain), soft_limit(del_r * smooth_gain))
        } else {
            (
                (del_l * smooth_gain).clamp(-1.0, 1.0),
                (del_r * smooth_gain).clamp(-1.0, 1.0),
            )
        };

        // 2. Push new frame into the delay line and update the O(1) sliding-window peak deque.
        self.delay[self.delay_pos] = [in_l, in_r];
        let peak = in_l.abs().max(in_r.abs());
        let idx = self.sample_index;

        while self.dq_len > 0
            && idx.wrapping_sub(self.max_deque[self.dq_head].0) >= LOOKAHEAD_FRAMES as u64
        {
            self.dq_head = (self.dq_head + 1) % LOOKAHEAD_FRAMES;
            self.dq_len -= 1;
        }
        while self.dq_len > 0 {
            let tail = (self.dq_head + self.dq_len - 1) % LOOKAHEAD_FRAMES;
            if self.max_deque[tail].1 <= peak {
                self.dq_len -= 1;
            } else {
                break;
            }
        }
        let insert_pos = (self.dq_head + self.dq_len) % LOOKAHEAD_FRAMES;
        self.max_deque[insert_pos] = (idx, peak);
        self.dq_len += 1;
        let window_peak = self.max_deque[self.dq_head].1;

        // 3. Peak hold + smooth exponential release.
        if window_peak >= self.held_peak {
            self.held_peak = window_peak;
            if window_peak > threshold {
                self.hold_remaining = hold_frames;
            }
        } else if self.hold_remaining > 0 {
            self.hold_remaining -= 1;
        } else {
            let target = window_peak.max(threshold);
            self.held_peak += (target - self.held_peak) * release_coeff;
            if window_peak <= threshold && (self.held_peak - threshold).abs() < 1e-6 {
                self.held_peak = threshold;
            }
        }

        // 4. Feed required gain into the LOOKAHEAD_FRAMES moving-average FIR smoother so the gain
        //    ramps smoothly across all 96 frames and reaches exact attenuation as the peak exits.
        let req_gain = if self.held_peak > threshold {
            f64::from(threshold) / f64::from(self.held_peak)
        } else {
            1.0
        };
        let old_gain = self.gain_ring[self.delay_pos];
        self.gain_ring[self.delay_pos] = req_gain;
        self.gain_sum += req_gain - old_gain;
        if req_gain >= 1.0 {
            self.unity_streak = (self.unity_streak + 1).min(LOOKAHEAD_FRAMES);
        } else {
            self.unity_streak = 0;
        }

        self.delay_pos = (self.delay_pos + 1) % LOOKAHEAD_FRAMES;
        self.sample_index = self.sample_index.wrapping_add(1);
        (out_l, out_r)
    }
}

pub struct DspProcessor {
    sample_rate: f32,
    eq_enabled: bool,
    eq_preamp: f64,
    bands: [Biquad; EQ_BANDS_COUNT],
    active_bands: Vec<usize>,
    /// Smoothly ramped volume gain (10 ms ramp)
    current_gain: f32,
    target_gain: f32,
    /// Instant 8 ms pause/play envelope (0.0 = paused, 1.0 = playing)
    play_env: f32,
    play_target: f32,
    /// Counts silent frames after `play_env` reaches 0 so the 2 ms lookahead tail flushes cleanly.
    silent_tail_frames: usize,
    /// Stereo-linked transparent 2 ms lookahead brickwall peak limiter.
    limiter: LookaheadLimiter,
    /// Fractional accumulator for source-frame position tracking under non-1.0 playback speed.
    source_frame_accum: f64,
}

impl DspProcessor {
    pub fn new(sample_rate: u32, initial_volume: f32) -> Self {
        let gain = studio_gain(initial_volume);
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
            silent_tail_frames: LOOKAHEAD_FRAMES,
            limiter: LookaheadLimiter::new(),
            source_frame_accum: 0.0,
        }
    }

    /// Reset the play/pause fade envelope and peak limiter so route/track switches fade in cleanly.
    pub fn reset_play_env(&mut self) {
        self.play_env = 0.0;
        self.silent_tail_frames = LOOKAHEAD_FRAMES;
        self.limiter.reset();
    }

    /// Clear all stateful DSP buffers (EQ biquads, lookahead limiter delay, source frame fraction)
    /// on seek or track-switch flush so no stale audio tail ever leaks across boundaries.
    pub fn reset_for_flush(&mut self) {
        self.source_frame_accum = 0.0;
        self.limiter.reset();
        for b in &mut self.bands {
            b.reset_state();
        }
    }

    pub fn set_volume(&mut self, vol: f32, muted: bool) {
        let g = if muted { 0.0 } else { studio_gain(vol) };
        self.target_gain = if g.is_finite() { g } else { 0.0 };
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.play_target = if playing { 1.0 } else { 0.0 };
        if playing {
            self.silent_tail_frames = 0;
        }
    }

    pub fn apply_eq(&mut self, eq: &EqSettings) {
        self.eq_enabled = eq.enabled;
        let preamp_db = if eq.preamp_db.is_finite() {
            eq.preamp_db.clamp(-12.0, 6.0)
        } else {
            0.0
        };
        self.eq_preamp = 10f64.powf(f64::from(preamp_db) / 20.0);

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
        self.play_target == 0.0
            && self.play_env < 0.0002
            && self.silent_tail_frames >= LOOKAHEAD_FRAMES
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

    #[inline]
    fn is_eq_active(&self) -> bool {
        self.eq_enabled && (!self.active_bands.is_empty() || (self.eq_preamp - 1.0).abs() > 1e-4)
    }

    /// Stage 1: Apply 32-band `f64` EQ + preamp in-place (pre-volume, so spectrum metering reflects EQ).
    pub fn apply_eq_interleaved(&mut self, samples: &mut [f32]) {
        if !self.is_eq_active() {
            return;
        }
        for frame in samples.as_chunks_mut::<2>().0 {
            let mut l = f64::from(frame[0]) * self.eq_preamp;
            let mut r = f64::from(frame[1]) * self.eq_preamp;
            for &idx in &self.active_bands {
                let (nl, nr) = self.bands[idx].process_stereo(l, r);
                l = nl;
                r = nr;
            }
            frame[0] = l as f32;
            frame[1] = r as f32;
        }
    }

    /// Stage 2: Apply smooth 10 ms volume ramp, 8 ms play/pause envelope, and transparent 2 ms
    /// stereo-linked lookahead peak limiting (0.000% THD up to 0.0 dBFS with EQ off, clean
    /// zero-corner gain reduction on AAC/MP3 overshoots and heavy EQ overdrive).
    pub fn apply_output_gain(&mut self, samples: &mut [f32]) {
        let vol_step = 1.0 / (self.sample_rate * 0.010).max(1.0);
        let env_step = 1.0 / (self.sample_rate * 0.008).max(1.0);
        let hold_frames = (self.sample_rate * LIMITER_HOLD_SECS).round().max(1.0) as u32;
        let release_coeff =
            1.0 - (-1.0 / (self.sample_rate * LIMITER_RELEASE_SECS).max(1.0)).exp();
        let eq_active = self.is_eq_active();
        let threshold = if eq_active {
            EQ_LIMITER_THRESHOLD
        } else {
            TRANSPARENT_LIMITER_THRESHOLD
        };

        if !self.target_gain.is_finite() {
            self.target_gain = 0.0;
        }
        if !self.current_gain.is_finite() {
            self.current_gain = self.target_gain;
        }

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

            if self.play_target == 0.0 && self.play_env < 0.0002 {
                self.silent_tail_frames = (self.silent_tail_frames + 1).min(LOOKAHEAD_FRAMES);
            } else {
                self.silent_tail_frames = 0;
            }

            let total_gain = self.current_gain * self.play_env;
            let raw_l = frame[0] * total_gain;
            let raw_r = frame[1] * total_gain;
            let (in_l, in_r) = if raw_l.is_finite() && raw_r.is_finite() {
                (raw_l, raw_r)
            } else {
                (0.0, 0.0)
            };

            let (out_l, out_r) = self.limiter.process_frame(
                in_l,
                in_r,
                threshold,
                eq_active,
                hold_frames,
                release_coeff,
            );
            frame[0] = out_l;
            frame[1] = out_r;
        }
    }

    /// Process interleaved stereo f32 frames in-place with EQ, smooth volume/pause ramps, and lookahead limiting.
    pub fn process_interleaved(&mut self, samples: &mut [f32]) {
        self.apply_eq_interleaved(samples);
        self.apply_output_gain(samples);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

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

        // Mastered stereo music hitting full 0.0 dBFS (-1.0 / +1.0, exact 16/24-bit FLAC peaks):
        // must pass 100% bit-identically untouched after the fixed 2 ms lookahead delay!
        let frames = 2048usize;
        let mut original = Vec::with_capacity((frames + LOOKAHEAD_FRAMES) * 2);
        for n in 0..frames {
            let t = n as f32 / OUTPUT_SAMPLE_RATE as f32;
            let l = if n == 500 {
                -1.0
            } else if n == 501 {
                1.0
            } else {
                0.70 * (2.0 * PI * 60.0 * t).sin() + 0.30 * (2.0 * PI * 3000.0 * t).sin()
            };
            let r = 0.50 * (2.0 * PI * 110.0 * t).sin() + 0.49 * (2.0 * PI * 5000.0 * t).sin();
            original.push(l);
            original.push(r);
        }
        original.resize((frames + LOOKAHEAD_FRAMES) * 2, 0.0);
        let mut processed = original.clone();
        dsp.process_interleaved(&mut processed);

        let aligned_in = &original[..frames * 2];
        let aligned_out = &processed[LOOKAHEAD_FRAMES * 2..(frames + LOOKAHEAD_FRAMES) * 2];
        let max_err = aligned_in
            .iter()
            .zip(aligned_out.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert_eq!(
            max_err, 0.0,
            "expected bit-exact pass-through up to 0.0 dBFS, got max_err={max_err}"
        );
    }

    #[test]
    fn test_stereo_linked_limiter_preserves_pan_and_low_thd_under_eq_overdrive() {
        let mut dsp = DspProcessor::new(OUTPUT_SAMPLE_RATE, 1.0);
        let mut eq = EqSettings::flat();
        eq.enabled = true;
        eq.preamp_db = 6.0;
        dsp.apply_eq(&eq);
        dsp.set_playing(true);

        // Warm up envelope + let lookahead limiter settle on an asymmetric 50 Hz +6 dBFS stereo bass
        // (left = 1.0 * +6 dB = 2.0, right = 0.5 * +6 dB = 1.0 -> L/R ratio must remain 2:1!).
        let warmup_frames = 4800usize;
        let eval_frames = 4800usize; // exact 5 cycles of 50 Hz at 48 kHz
        let mut buf = Vec::with_capacity((warmup_frames + eval_frames) * 2);
        for n in 0..(warmup_frames + eval_frames) {
            let s = (2.0 * PI * 50.0 * n as f32 / OUTPUT_SAMPLE_RATE as f32).sin();
            buf.push(s);
            buf.push(0.5 * s);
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
            (ratio - 2.0).abs() < 0.01,
            "stereo-linked limiter must preserve L/R balance (expected ~2.0, got {ratio:.4})"
        );

        // With 2 ms lookahead + 25 ms peak hold, 50 Hz bass overdrive has ultra-low THD (< 0.1%)
        let dft_mag = |harmonic: usize| -> f32 {
            let k = harmonic * 5;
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
        let harm_sq: f32 = (2..=40).map(|h| dft_mag(h).powi(2)).sum();
        let thd_pct = 100.0 * harm_sq.sqrt() / f1.max(1e-9);
        assert!(
            thd_pct < 0.1,
            "expected lookahead limiter 50 Hz THD < 0.1% at +6 dBFS overdrive, got {thd_pct:.4}%"
        );
    }

    #[test]
    fn test_lookahead_limiter_handles_dirac_step_and_aac_overshoot_without_imd() {
        // 1. Instantaneous Dirac step (0 -> 10.0) must never overshoot 1.0 even on the exact spike sample.
        let mut dsp = DspProcessor::new(OUTPUT_SAMPLE_RATE, 1.0);
        dsp.set_playing(true);
        let mut warmup = vec![0.0f32; 1024];
        dsp.process_interleaved(&mut warmup);

        let mut impulse = vec![0.0f32; 512 * 2];
        impulse[100 * 2] = 10.0;
        impulse[100 * 2 + 1] = -5.0;
        dsp.process_interleaved(&mut impulse);
        for (idx, &s) in impulse.iter().enumerate() {
            assert!(
                s.is_finite() && s.abs() <= 1.0,
                "Dirac impulse sample {idx} overshot 1.0: {s}"
            );
        }

        // 2. AAC +1.2 dBFS two-tone overshoot (50 Hz bass + 3 kHz vocal) must have < 0.05% IMD sidebands.
        let mut dsp2 = DspProcessor::new(OUTPUT_SAMPLE_RATE, 1.0);
        dsp2.set_playing(true);
        let warmup_frames = 4800usize;
        let eval_frames = 4800usize;
        let mut buf = Vec::with_capacity((warmup_frames + eval_frames) * 2);
        for n in 0..(warmup_frames + eval_frames) {
            let t = n as f32 / OUTPUT_SAMPLE_RATE as f32;
            let s = 0.85 * (2.0 * PI * 50.0 * t).sin() + 0.30 * (2.0 * PI * 3000.0 * t).sin();
            buf.push(s);
            buf.push(s);
        }
        dsp2.process_interleaved(&mut buf);
        let tail = &buf[warmup_frames * 2..];
        let dft_bin = |freq_hz: usize| -> f32 {
            let k = freq_hz / 10;
            let mut re = 0.0f32;
            let mut im = 0.0f32;
            for (n, frame) in tail.as_chunks::<2>().0.iter().enumerate() {
                let ang = 2.0 * PI * (k * n) as f32 / eval_frames as f32;
                re += frame[0] * ang.cos();
                im += frame[0] * ang.sin();
            }
            (re * re + im * im).sqrt() * 2.0 / eval_frames as f32
        };
        let main_3k = dft_bin(3000);
        let side = (dft_bin(2900).powi(2)
            + dft_bin(3100).powi(2)
            + dft_bin(2950).powi(2)
            + dft_bin(3050).powi(2))
        .sqrt();
        let imd_pct = 100.0 * side / main_3k.max(1e-9);
        assert!(
            imd_pct < 0.05,
            "expected < 0.05% vocal IMD under +1.2 dBFS AAC overshoot, got {imd_pct:.4}%"
        );
    }

    #[test]
    fn test_f64_subbass_biquad_has_clean_noise_floor_and_resets_on_flush() {
        let mut dsp = DspProcessor::new(OUTPUT_SAMPLE_RATE, 1.0);
        let mut eq = EqSettings::flat();
        eq.enabled = true;
        eq.set_gain(0, 6.0); // 16 Hz +6 dB
        dsp.apply_eq(&eq);
        dsp.set_playing(true);

        // Excite 16 Hz filter (tau ≈ 121 ms) until steady state and verify exact +6.0 dB gain.
        let sr = OUTPUT_SAMPLE_RATE as f32;
        let frames = OUTPUT_SAMPLE_RATE as usize * 3;
        let mut sub = Vec::with_capacity(frames * 2);
        for n in 0..frames {
            let s = 0.1 * (2.0 * PI * 16.0 * n as f32 / sr).sin();
            sub.push(s);
            sub.push(s);
        }
        dsp.process_interleaved(&mut sub);
        let steady_peak = sub[(OUTPUT_SAMPLE_RATE as usize * 2) * 2..]
            .iter()
            .map(|v| v.abs())
            .fold(0.0f32, f32::max);
        let gain_db = 20.0 * (steady_peak / 0.1).log10();
        assert!(
            (gain_db - 6.0).abs() < 0.05,
            "expected accurate +6.0 dB gain at 16 Hz in f64 biquad, got {gain_db:+.3} dB"
        );

        // After 3 s of silence (~25 time constants), f64 TDF-II decays cleanly below -140 dB
        // without the limit-cycle rumble floor seen in f32 sub-bass biquads.
        let mut silence = vec![0.0f32; frames * 2];
        dsp.process_interleaved(&mut silence);
        let tail_peak = silence[(frames - 2048) * 2..]
            .iter()
            .map(|v| v.abs())
            .fold(0.0f32, f32::max);
        assert!(
            tail_peak < 1e-7,
            "expected clean f64 sub-bass decay without limit-cycle noise, got {tail_peak:.2e}"
        );

        // Flush reset must immediately silence active biquad & lookahead delay states so the
        // ~0.5 s natural 16 Hz ring never bleeds across track switches or seeks.
        dsp.process_interleaved(&mut sub[..OUTPUT_SAMPLE_RATE as usize * 2]);
        dsp.reset_for_flush();
        let mut post_flush = vec![0.0f32; 512 * 2];
        dsp.process_interleaved(&mut post_flush);
        assert!(
            post_flush.iter().all(|&s| s == 0.0),
            "reset_for_flush must discard biquad and lookahead history completely"
        );
    }
}
