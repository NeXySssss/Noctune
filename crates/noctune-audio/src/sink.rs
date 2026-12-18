use crate::dsp::{DspProcessor, EqSettings, OUTPUT_SAMPLE_RATE};
use anyhow::Result;
use parking_lot::{Condvar, Mutex};
use ringbuf::traits::Consumer;
#[cfg(target_os = "linux")]
use ringbuf::traits::Split;
use ringbuf::HeapCons;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

#[cfg(not(target_os = "android"))]
mod cpal_output;

pub const SPECTRUM_BANDS: usize = 32;
pub static OUTPUT_SHORT_BLOCKS: AtomicU64 = AtomicU64::new(0);
const FFT_SIZE: usize = 2048;
const FFT_HOP: usize = 512;
const SPECTRUM_MIN_HZ: f32 = 34.0;
const SPECTRUM_MAX_HZ: f32 = 16_000.0;
const SPECTRUM_MIN_DB: f32 = -60.0;
const SPECTRUM_MAX_DB: f32 = -6.0;
const SPECTRUM_ATTACK: f32 = 0.62;
const SPECTRUM_RELEASE: f32 = 0.20;

const BEAT_HOP: usize = 256;
const BASS_WIN_HOPS: usize = 6;
const MID_WIN_HOPS: usize = 2;
const HIGH_WIN_HOPS: usize = 2;
const PREV_HIST_HOPS: usize = 4;
const BEAT_COOLDOWN_HOPS: u16 = 16;

/// Lock-free snapshot of real-time audio-thread onset detection and linear band dynamics.
/// Monotonic `kick_seq` / `snare_seq` counters guarantee zero dropped beats regardless of
/// audio buffer size or UI monitor refresh rate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AudioBeatSnapshot {
    pub kick_seq: u32,
    pub kick_strength: f32,
    pub snare_seq: u32,
    pub snare_strength: f32,
    /// Adaptive linear dynamic energy (`0.0..=1.0`) for `[bass, mid, high]`.
    pub bands: [f32; 3],
}

pub(crate) struct BeatAtomics {
    kick_seq: AtomicU32,
    kick_strength: AtomicU32,
    snare_seq: AtomicU32,
    snare_strength: AtomicU32,
    bands: [AtomicU32; 3],
}

impl BeatAtomics {
    fn new() -> Self {
        Self {
            kick_seq: AtomicU32::new(0),
            kick_strength: AtomicU32::new(0),
            snare_seq: AtomicU32::new(0),
            snare_strength: AtomicU32::new(0),
            bands: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }

    fn emit_kick(&self, strength: f32) {
        self.kick_strength
            .store(strength.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.kick_seq.fetch_add(1, Ordering::Release);
    }

    fn emit_snare(&self, strength: f32) {
        self.snare_strength
            .store(strength.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.snare_seq.fetch_add(1, Ordering::Release);
    }

    fn store_bands(&self, bands: [f32; 3]) {
        for (dst, val) in self.bands.iter().zip(bands) {
            dst.store(val.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }

    fn snapshot(&self) -> AudioBeatSnapshot {
        let kick_seq = self.kick_seq.load(Ordering::Acquire);
        let snare_seq = self.snare_seq.load(Ordering::Acquire);
        AudioBeatSnapshot {
            kick_seq,
            kick_strength: f32::from_bits(self.kick_strength.load(Ordering::Relaxed)),
            snare_seq,
            snare_strength: f32::from_bits(self.snare_strength.load(Ordering::Relaxed)),
            bands: std::array::from_fn(|i| f32::from_bits(self.bands[i].load(Ordering::Relaxed))),
        }
    }
}

/// Zero-allocation 3-band linear PCM onset detector running directly on the 48 kHz audio callback
/// in fixed 256-frame (5.33 ms) hops. Avoids log-dB compression and FFT Hann-window smearing so
/// loud mastered tracks (`-6..-9 LUFS`), fast double-kicks, and snares register cleanly.
pub struct BeatTracker {
    a_lo: f32,
    a_hi: f32,
    lp1_a: f32,
    lp1_b: f32,
    lp2_a: f32,
    lp2_b: f32,
    hop_count: usize,
    hop_bass_sq: f32,
    hop_mid_sq: f32,
    hop_high_sq: f32,
    bass_ring: [f32; BASS_WIN_HOPS],
    bass_ring_pos: usize,
    mid_ring: [f32; MID_WIN_HOPS],
    mid_ring_pos: usize,
    high_ring: [f32; HIGH_WIN_HOPS],
    high_ring_pos: usize,
    prev_bass: [f32; PREV_HIST_HOPS],
    prev_snap: [f32; PREV_HIST_HOPS],
    prev_high: [f32; PREV_HIST_HOPS],
    prev_pos: usize,
    bass_base: f32,
    snap_base: f32,
    high_base: f32,
    bass_peak: f32,
    mid_peak: f32,
    high_peak: f32,
    kick_cooldown: u16,
    snare_cooldown: u16,
    kick_lockout_for_snare: u16,
}

impl BeatTracker {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1) as f32;
        // Two cascaded 1-pole stages: -3 dB around ~135 Hz (captures 50 Hz 808 + 100..180 Hz kick punch)
        let a_lo = 1.0 - (-2.0 * PI * 210.0 / sr).exp();
        // High split around 2.2 kHz for crisp snare crack, claps, and hi-hats
        let a_hi = 1.0 - (-2.0 * PI * 2200.0 / sr).exp();
        Self {
            a_lo,
            a_hi,
            lp1_a: 0.0,
            lp1_b: 0.0,
            lp2_a: 0.0,
            lp2_b: 0.0,
            hop_count: 0,
            hop_bass_sq: 0.0,
            hop_mid_sq: 0.0,
            hop_high_sq: 0.0,
            bass_ring: [0.0; BASS_WIN_HOPS],
            bass_ring_pos: 0,
            mid_ring: [0.0; MID_WIN_HOPS],
            mid_ring_pos: 0,
            high_ring: [0.0; HIGH_WIN_HOPS],
            high_ring_pos: 0,
            prev_bass: [0.0; PREV_HIST_HOPS],
            prev_snap: [0.0; PREV_HIST_HOPS],
            prev_high: [0.0; PREV_HIST_HOPS],
            prev_pos: 0,
            bass_base: 0.0,
            snap_base: 0.0,
            high_base: 0.0,
            bass_peak: 0.025,
            mid_peak: 0.025,
            high_peak: 0.025,
            kick_cooldown: 0,
            snare_cooldown: 0,
            kick_lockout_for_snare: 0,
        }
    }

    fn reset_state(&mut self, atomics: &BeatAtomics) {
        self.lp1_a = 0.0;
        self.lp1_b = 0.0;
        self.lp2_a = 0.0;
        self.lp2_b = 0.0;
        self.hop_count = 0;
        self.hop_bass_sq = 0.0;
        self.hop_mid_sq = 0.0;
        self.hop_high_sq = 0.0;
        self.bass_ring = [0.0; BASS_WIN_HOPS];
        self.bass_ring_pos = 0;
        self.mid_ring = [0.0; MID_WIN_HOPS];
        self.mid_ring_pos = 0;
        self.high_ring = [0.0; HIGH_WIN_HOPS];
        self.high_ring_pos = 0;
        self.prev_bass = [0.0; PREV_HIST_HOPS];
        self.prev_snap = [0.0; PREV_HIST_HOPS];
        self.prev_high = [0.0; PREV_HIST_HOPS];
        self.prev_pos = 0;
        self.bass_base = 0.0;
        self.snap_base = 0.0;
        self.high_base = 0.0;
        self.bass_peak = 0.025;
        self.mid_peak = 0.025;
        self.high_peak = 0.025;
        self.kick_cooldown = 0;
        self.snare_cooldown = 0;
        self.kick_lockout_for_snare = 0;
        atomics.store_bands([0.0; 3]);
    }

    fn process_interleaved(&mut self, interleaved: &[f32], atomics: &BeatAtomics) {
        for pair in interleaved.as_chunks::<2>().0 {
            let mono = 0.5 * (pair[0] + pair[1]);
            self.lp1_a += self.a_lo * (mono - self.lp1_a);
            self.lp1_b += self.a_lo * (self.lp1_a - self.lp1_b);
            let bass = self.lp1_b;

            self.lp2_a += self.a_hi * (mono - self.lp2_a);
            self.lp2_b += self.a_hi * (self.lp2_a - self.lp2_b);
            let mid = self.lp2_b - bass;
            let high = mono - self.lp2_b;

            self.hop_bass_sq += bass * bass;
            self.hop_mid_sq += mid * mid;
            self.hop_high_sq += high * high;
            self.hop_count += 1;

            if self.hop_count >= BEAT_HOP {
                self.eval_hop(atomics);
            }
        }
    }

    fn eval_hop(&mut self, atomics: &BeatAtomics) {
        self.bass_ring[self.bass_ring_pos] = self.hop_bass_sq;
        self.bass_ring_pos = (self.bass_ring_pos + 1) % BASS_WIN_HOPS;
        let bass_rms =
            (self.bass_ring.iter().sum::<f32>() / (BEAT_HOP * BASS_WIN_HOPS) as f32).sqrt();

        self.mid_ring[self.mid_ring_pos] = self.hop_mid_sq;
        self.mid_ring_pos = (self.mid_ring_pos + 1) % MID_WIN_HOPS;
        let mid_rms =
            (self.mid_ring.iter().sum::<f32>() / (BEAT_HOP * MID_WIN_HOPS) as f32).sqrt();

        self.high_ring[self.high_ring_pos] = self.hop_high_sq;
        self.high_ring_pos = (self.high_ring_pos + 1) % HIGH_WIN_HOPS;
        let high_rms =
            (self.high_ring.iter().sum::<f32>() / (BEAT_HOP * HIGH_WIN_HOPS) as f32).sqrt();

        self.hop_count = 0;
        self.hop_bass_sq = 0.0;
        self.hop_mid_sq = 0.0;
        self.hop_high_sq = 0.0;

        let snap_rms = high_rms * 1.25 + mid_rms * 0.40;

        self.kick_cooldown = self.kick_cooldown.saturating_sub(1);
        self.snare_cooldown = self.snare_cooldown.saturating_sub(1);
        self.kick_lockout_for_snare = self.kick_lockout_for_snare.saturating_sub(1);

        let bass_prev_min = self
            .prev_bass
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let snap_prev_min = self
            .prev_snap
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        let high_prev_min = self
            .prev_high
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);

        let bass_rise = (bass_rms - bass_prev_min).max(0.0);
        let snap_rise = (snap_rms - snap_prev_min).max(0.0);
        let high_rise = (high_rms - high_prev_min).max(0.0);

        Self::update_peak(&mut self.bass_peak, bass_rms);
        Self::update_peak(&mut self.mid_peak, mid_rms);
        Self::update_peak(&mut self.high_peak, high_rms);

        let bass_norm = (bass_rms / self.bass_peak.max(0.025)).clamp(0.0, 1.0);
        let mid_norm = (mid_rms / self.mid_peak.max(0.025)).clamp(0.0, 1.0);
        let high_norm = (high_rms / self.high_peak.max(0.025)).clamp(0.0, 1.0);
        atomics.store_bands([bass_norm, mid_norm, high_norm]);

        let kick_ratio = bass_rms / (self.bass_base + 0.004);
        let kick_hit = self.kick_cooldown == 0
            && bass_rms > 0.010
            && bass_rms > self.bass_base * 1.15 + 0.005
            && bass_rise > self.bass_base * 0.16 + 0.005;

        if kick_hit {
            let jump = ((kick_ratio - 1.12) * 1.45).clamp(0.0, 1.0);
            let strength = (0.48 + 0.30 * jump + 0.28 * bass_norm).clamp(0.50, 1.0);
            atomics.emit_kick(strength);
            self.kick_cooldown = BEAT_COOLDOWN_HOPS;
            self.kick_lockout_for_snare = 5;
        }

        let snap_ratio = snap_rms / (self.snap_base + 0.004);
        let high_ratio = high_rms / (self.high_base + 0.003);
        let strong_high_burst = high_rms > 0.014
            && high_ratio > 1.32
            && high_rise > self.high_base * 0.34 + 0.008;
        let snare_allowed = self.kick_lockout_for_snare == 0 || strong_high_burst;
        let snare_hit = self.snare_cooldown == 0
            && snare_allowed
            && snap_rms > 0.012
            && snap_rms > self.snap_base * 1.18 + 0.006
            && snap_rise > self.snap_base * 0.20 + 0.006;

        if snare_hit {
            let jump = ((snap_ratio - 1.16) * 1.25).clamp(0.0, 1.0);
            let strength = (0.45 + 0.35 * jump + 0.25 * high_norm.max(mid_norm)).clamp(0.45, 1.0);
            atomics.emit_snare(strength);
            self.snare_cooldown = BEAT_COOLDOWN_HOPS;
        }

        self.prev_bass[self.prev_pos] = bass_rms;
        self.prev_snap[self.prev_pos] = snap_rms;
        self.prev_high[self.prev_pos] = high_rms;
        self.prev_pos = (self.prev_pos + 1) % PREV_HIST_HOPS;

        Self::update_base(&mut self.bass_base, bass_rms);
        Self::update_base(&mut self.snap_base, snap_rms);
        Self::update_base(&mut self.high_base, high_rms);
    }

    fn update_peak(peak: &mut f32, val: f32) {
        let floor = 0.025;
        if val > *peak {
            *peak += (val - *peak) * 0.35;
        } else {
            *peak += (val.max(floor) - *peak) * 0.0022;
        }
    }

    fn update_base(base: &mut f32, val: f32) {
        if *base < 1e-5 && val > 1e-4 {
            *base = val * 0.55;
            return;
        }
        let capped = val.min(*base * 1.45 + 0.015);
        let alpha = if capped > *base { 0.032 } else { 0.11 };
        *base += (capped - *base) * alpha;
    }
}

/// Zero-allocation real-time 32-band logarithmic FFT spectrum analyzer (2048-pt Hann window,
/// ~23.4 Hz bin resolution, 512-sample hop, +3.5 dB/oct pink spectral tilt, and adaptive ceiling).
pub struct SpectrumAnalyzer {
    hann: [f32; FFT_SIZE],
    bitrev: [u16; FFT_SIZE],
    cos_tab: Vec<f32>,
    sin_tab: Vec<f32>,
    fft_re: [f32; FFT_SIZE],
    fft_im: [f32; FFT_SIZE],
    ring: [f32; FFT_SIZE],
    ring_pos: usize,
    hop_accum: usize,
    bin_ranges: [(usize, usize); SPECTRUM_BANDS],
    tilt_gain_db: [f32; SPECTRUM_BANDS],
    smoothed: [f32; SPECTRUM_BANDS],
    agc_peak_db: f32,
}

impl SpectrumAnalyzer {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1) as f32;
        let hann = std::array::from_fn(|n| {
            0.5 * (1.0 - (2.0 * PI * n as f32 / FFT_SIZE as f32).cos())
        });
        let bits = FFT_SIZE.trailing_zeros() as usize;
        let bitrev = std::array::from_fn(|i| {
            let mut x = i;
            let mut r = 0usize;
            for _ in 0..bits {
                r = (r << 1) | (x & 1);
                x >>= 1;
            }
            r as u16
        });

        let half = FFT_SIZE / 2;
        let mut cos_tab = Vec::with_capacity(half);
        let mut sin_tab = Vec::with_capacity(half);
        for k in 0..half {
            let ang = -2.0 * PI * k as f32 / FFT_SIZE as f32;
            cos_tab.push(ang.cos());
            sin_tab.push(ang.sin());
        }

        let bin_hz = sr / FFT_SIZE as f32;
        let max_bin = half - 1;
        let ratio = SPECTRUM_MAX_HZ / SPECTRUM_MIN_HZ;
        let mut bin_ranges = [(1usize, 1usize); SPECTRUM_BANDS];
        let mut tilt_gain_db = [0.0f32; SPECTRUM_BANDS];

        for b in 0..SPECTRUM_BANDS {
            let t0 = (b as f32 - 0.5).max(0.0) / SPECTRUM_BANDS as f32;
            let t1 = ((b as f32 + 0.5) / SPECTRUM_BANDS as f32).min(1.0);
            let f_lo = SPECTRUM_MIN_HZ * ratio.powf(t0);
            let f_hi = SPECTRUM_MIN_HZ * ratio.powf(t1);
            let f_mid = SPECTRUM_MIN_HZ * ratio.powf(b as f32 / (SPECTRUM_BANDS - 1) as f32);

            let mut lo = (f_lo / bin_hz).floor() as usize;
            let mut hi = (f_hi / bin_hz).ceil() as usize;
            lo = lo.clamp(1, max_bin);
            hi = hi.clamp(lo, max_bin);
            bin_ranges[b] = (lo, hi);

            // Compensate -3 dB/oct natural music roll-off above 250 Hz while gently taming sub-bass mud
            tilt_gain_db[b] = (f_mid / 250.0).log2() * 3.5;
        }

        Self {
            hann,
            bitrev,
            cos_tab,
            sin_tab,
            fft_re: [0.0; FFT_SIZE],
            fft_im: [0.0; FFT_SIZE],
            ring: [0.0; FFT_SIZE],
            ring_pos: 0,
            hop_accum: 0,
            bin_ranges,
            tilt_gain_db,
            smoothed: [0.0; SPECTRUM_BANDS],
            agc_peak_db: SPECTRUM_MAX_DB,
        }
    }

    /// Logarithmic center frequencies (Hz) for the 32 bands (~34 Hz .. ~16 kHz).
    pub fn band_frequencies_hz() -> [f32; SPECTRUM_BANDS] {
        let ratio = SPECTRUM_MAX_HZ / SPECTRUM_MIN_HZ;
        let denom = (SPECTRUM_BANDS - 1) as f32;
        std::array::from_fn(|b| SPECTRUM_MIN_HZ * ratio.powf(b as f32 / denom))
    }

    /// Accumulate interleaved stereo f32 samples and run an overlapped 2048-pt FFT every 512 frames.
    /// Performs zero heap allocations on the real-time audio path.
    pub fn process_interleaved(
        &mut self,
        interleaved: &[f32],
        out: &[AtomicU32; SPECTRUM_BANDS],
    ) {
        for pair in interleaved.as_chunks::<2>().0 {
            self.ring[self.ring_pos] = 0.5 * (pair[0] + pair[1]);
            self.ring_pos = (self.ring_pos + 1) & (FFT_SIZE - 1);
            self.hop_accum += 1;
            if self.hop_accum >= FFT_HOP {
                self.hop_accum = 0;
                self.compute_and_store(out);
            }
        }
    }

    /// Smoothly decay all 32 bands toward 0.0 when paused or silent.
    pub fn decay_silence(&mut self, out: &[AtomicU32; SPECTRUM_BANDS]) {
        self.ring.fill(0.0);
        self.hop_accum = 0;
        let retain = 1.0 - SPECTRUM_RELEASE;
        for b in 0..SPECTRUM_BANDS {
            let mut next = self.smoothed[b] * retain;
            if next < 1e-4 {
                next = 0.0;
            }
            self.smoothed[b] = next;
            out[b].store(next.to_bits(), Ordering::Relaxed);
        }
    }

    fn compute_and_store(&mut self, out: &[AtomicU32; SPECTRUM_BANDS]) {
        // Permute sliding circular buffer with Hann window into bit-reversed FFT arrays.
        let mut src = self.ring_pos;
        for n in 0..FFT_SIZE {
            let rev = self.bitrev[n] as usize;
            self.fft_re[rev] = self.ring[src] * self.hann[n];
            self.fft_im[rev] = 0.0;
            src = (src + 1) & (FFT_SIZE - 1);
        }

        // Iterative in-place radix-2 Cooley-Tukey FFT.
        let mut half_size = 1usize;
        let mut step = FFT_SIZE / 2;
        while half_size < FFT_SIZE {
            let block = half_size * 2;
            let mut start = 0usize;
            while start < FFT_SIZE {
                let mut tw = 0usize;
                for j in 0..half_size {
                    let a = start + j;
                    let b = a + half_size;
                    let c = self.cos_tab[tw];
                    let s = self.sin_tab[tw];
                    let br = self.fft_re[b];
                    let bi = self.fft_im[b];
                    let tr = br * c - bi * s;
                    let ti = br * s + bi * c;
                    let ar = self.fft_re[a];
                    let ai = self.fft_im[a];
                    self.fft_re[b] = ar - tr;
                    self.fft_im[b] = ai - ti;
                    self.fft_re[a] = ar + tr;
                    self.fft_im[a] = ai + ti;
                    tw += step;
                }
                start += block;
            }
            half_size = block;
            step >>= 1;
        }

        // Coherent gain of Hann window for a full-scale sine wave is N / 4.
        let inv_norm_sq = (4.0 / FFT_SIZE as f32) * (4.0 / FFT_SIZE as f32);

        let mut band_dbs = [SPECTRUM_MIN_DB; SPECTRUM_BANDS];
        let mut frame_max_db = SPECTRUM_MIN_DB;
        for b in 0..SPECTRUM_BANDS {
            let (lo, hi) = self.bin_ranges[b];
            let mut energy_sum = 0.0f32;
            let mut peak_sq = 0.0f32;
            for k in lo..=hi {
                let re = self.fft_re[k];
                let im = self.fft_im[k];
                let mag_sq = (re * re + im * im) * inv_norm_sq;
                energy_sum += mag_sq;
                if mag_sq > peak_sq {
                    peak_sq = mag_sq;
                }
            }
            let count = (hi - lo + 1) as f32;
            let rms_sq = energy_sum / count;
            // Blend bin peak and band RMS so pure sine tones remain sharp while dense mixes show power.
            let mag = (rms_sq * 0.5 + peak_sq * 0.5).sqrt();
            let raw_db = if mag > 1e-7 {
                20.0 * mag.log10() + self.tilt_gain_db[b]
            } else {
                SPECTRUM_MIN_DB
            };
            band_dbs[b] = raw_db;
            if raw_db > frame_max_db {
                frame_max_db = raw_db;
            }
        }

        // Gentle adaptive peak ceiling so quiet passages stay expressive and loud masters stay clean.
        let clamped_peak = frame_max_db.clamp(SPECTRUM_MIN_DB + 18.0, 2.0);
        if clamped_peak > self.agc_peak_db {
            self.agc_peak_db += (clamped_peak - self.agc_peak_db) * 0.15;
        } else {
            self.agc_peak_db += (clamped_peak - self.agc_peak_db) * 0.008;
        }
        let ceiling_db = (0.55 * SPECTRUM_MAX_DB + 0.45 * self.agc_peak_db).clamp(-26.0, 0.0);
        let db_span = (ceiling_db - SPECTRUM_MIN_DB).max(18.0);

        for b in 0..SPECTRUM_BANDS {
            let target = ((band_dbs[b] - SPECTRUM_MIN_DB) / db_span).clamp(0.0, 1.0);
            let prev = self.smoothed[b];
            let alpha = if target > prev {
                SPECTRUM_ATTACK
            } else {
                SPECTRUM_RELEASE
            };
            let mut next = prev + alpha * (target - prev);
            if next < 1e-4 {
                next = 0.0;
            }
            self.smoothed[b] = next;
            out[b].store(next.to_bits(), Ordering::Relaxed);
        }
    }
}

pub struct OutputShared {
    pub dsp: Mutex<DspProcessor>,
    pub playing: AtomicBool,
    pub stream_playing: AtomicBool,
    pub flush_requested: AtomicBool,
    pub skip_stale_samples: AtomicUsize,
    pub flush_sync: Mutex<()>,
    pub played_frames: AtomicU64,
    pub volume_bits: AtomicU32,
    pub muted: AtomicBool,
    pub(crate) level_bits: AtomicU32,
    pub(crate) speed_bits: AtomicU32,
    pub eq_dirty: Mutex<Option<EqSettings>>,
    pub spectrum: [AtomicU32; SPECTRUM_BANDS],
    spectrum_analyzer: Mutex<Box<SpectrumAnalyzer>>,
    beat_atomics: BeatAtomics,
    beat_tracker: Mutex<BeatTracker>,
    sink_wake: (Mutex<bool>, Condvar),
}

impl OutputShared {
    pub fn new(initial_volume: f32) -> Self {
        let vol = initial_volume.clamp(0.0, 1.0);
        Self {
            dsp: Mutex::new(DspProcessor::new(OUTPUT_SAMPLE_RATE, vol)),
            playing: AtomicBool::new(false),
            stream_playing: AtomicBool::new(false),
            flush_requested: AtomicBool::new(false),
            skip_stale_samples: AtomicUsize::new(0),
            flush_sync: Mutex::new(()),
            played_frames: AtomicU64::new(0),
            volume_bits: AtomicU32::new(vol.to_bits()),
            muted: AtomicBool::new(false),
            level_bits: AtomicU32::new(0),
            speed_bits: AtomicU32::new(1.0f32.to_bits()),
            eq_dirty: Mutex::new(None),
            spectrum: std::array::from_fn(|_| AtomicU32::new(0)),
            spectrum_analyzer: Mutex::new(Box::new(SpectrumAnalyzer::new(OUTPUT_SAMPLE_RATE))),
            beat_atomics: BeatAtomics::new(),
            beat_tracker: Mutex::new(BeatTracker::new(OUTPUT_SAMPLE_RATE)),
            sink_wake: (Mutex::new(false), Condvar::new()),
        }
    }

    pub fn wake_sink(&self) {
        let mut signaled = self.sink_wake.0.lock();
        *signaled = true;
        self.sink_wake.1.notify_all();
    }

    #[cfg(target_os = "android")]
    pub(crate) fn prepare_sink_wait(&self) {
        *self.sink_wake.0.lock() = false;
    }

    #[cfg(target_os = "android")]
    pub(crate) fn wait_sink_if_not_signaled(&self, timeout: Option<std::time::Duration>) {
        let mut signaled = self.sink_wake.0.lock();
        if !*signaled {
            match timeout {
                Some(dur) => {
                    let _ = self.sink_wake.1.wait_for(&mut signaled, dur);
                }
                None => {
                    self.sink_wake.1.wait(&mut signaled);
                }
            }
        }
        *signaled = false;
    }

    pub fn set_volume(&self, volume: f32, muted: bool) {
        self.volume_bits
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.muted.store(muted, Ordering::Release);
    }

    /// Lock-free snapshot of the 32 logarithmic real-time spectrum bands (`0.0..=1.0`).
    pub fn spectrum(&self) -> [f32; SPECTRUM_BANDS] {
        std::array::from_fn(|i| f32::from_bits(self.spectrum[i].load(Ordering::Relaxed)))
    }

    /// Lock-free snapshot of audio-thread onset counters (`kick_seq`/`snare_seq`) & linear bands.
    pub fn audio_beat(&self) -> AudioBeatSnapshot {
        self.beat_atomics.snapshot()
    }

    /// Non-blocking update from interleaved 48 kHz stereo PCM (never blocks RT callback).
    pub fn update_spectrum(&self, interleaved: &[f32]) {
        if let Some(mut analyzer) = self.spectrum_analyzer.try_lock() {
            analyzer.process_interleaved(interleaved, &self.spectrum);
        }
        if let Some(mut tracker) = self.beat_tracker.try_lock() {
            tracker.process_interleaved(interleaved, &self.beat_atomics);
        }
    }

    /// Non-blocking smooth decay toward 0.0 when paused/silent (never blocks RT callback).
    pub fn decay_spectrum(&self) {
        if let Some(mut analyzer) = self.spectrum_analyzer.try_lock() {
            analyzer.decay_silence(&self.spectrum);
        }
        if let Some(mut tracker) = self.beat_tracker.try_lock() {
            tracker.reset_state(&self.beat_atomics);
        }
    }

    fn reset_beat_tracker(&self) {
        if let Some(mut tracker) = self.beat_tracker.try_lock() {
            tracker.reset_state(&self.beat_atomics);
        }
    }
}

/// Fill stereo interleaved `f32` buffer from the lock-free ringbuf and apply real-time DSP.
pub fn render_audio_block(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    out: &mut [f32],
) {
    let flushed = shared.flush_requested.swap(false, Ordering::AcqRel);
    render_engine_frames(cons, shared, out, flushed);
}

fn render_engine_frames(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    out: &mut [f32],
    flushed: bool,
) {
    // Never block the device thread, even if a flush coincides with contention.
    let Some(_flush_guard) = shared.flush_sync.try_lock() else {
        if flushed {
            shared.flush_requested.store(true, Ordering::Release);
        }
        out.fill(0.0);
        return;
    };
    let Some(mut dsp) = shared.dsp.try_lock() else {
        if flushed {
            shared.flush_requested.store(true, Ordering::Release);
        }
        out.fill(0.0);
        return;
    };
    let mut did_flush = flushed;
    if flushed {
        cons.skip(usize::MAX);
        shared.skip_stale_samples.store(0, Ordering::Release);
    } else {
        let skip = shared.skip_stale_samples.swap(0, Ordering::AcqRel);
        if skip > 0 {
            cons.skip(skip);
            did_flush = true;
        }
    }
    let is_playing = shared.playing.load(Ordering::Acquire);
    let vol = f32::from_bits(shared.volume_bits.load(Ordering::Relaxed));
    let muted = shared.muted.load(Ordering::Acquire);

    if did_flush {
        dsp.reset_source_frame_accum();
        shared.reset_beat_tracker();
    }
    if let Some(mut dirty) = shared.eq_dirty.try_lock()
        && let Some(eq) = dirty.take() {
            dsp.apply_eq(&eq);
        }
    dsp.set_volume(vol, muted);
    dsp.set_playing(is_playing);

    if !is_playing && dsp.is_effectively_silent() {
        out.fill(0.0);
        shared.level_bits.store(0, Ordering::Relaxed);
        shared.decay_spectrum();
        return;
    }

    let popped = cons.pop_slice(out);
    if popped < out.len() {
        if is_playing && !did_flush {
            OUTPUT_SHORT_BLOCKS.fetch_add(1, Ordering::Relaxed);
        }
        out[popped..].fill(0.0);
    }
    if popped > 0 {
        let speed = f32::from_bits(shared.speed_bits.load(Ordering::Relaxed)) as f64;
        let source_frames = dsp.advance_source_frames((popped / 2) as f64, speed);
        shared
            .played_frames
            .fetch_add(source_frames, Ordering::Relaxed);
    }

    // Apply EQ first so both signal level and FFT spectrum reflect the user's EQ curve
    // while staying independent of master volume.
    dsp.apply_eq_interleaved(out);
    shared
        .level_bits
        .store(signal_level(out).to_bits(), Ordering::Relaxed);
    if is_playing {
        shared.update_spectrum(out);
    } else {
        shared.decay_spectrum();
    }
    dsp.apply_output_gain(out);
}

// Sample one stereo pair in eight before volume scaling. No extra locks or allocations.
fn signal_level(out: &[f32]) -> f32 {
    let mut power = 0.0;
    let frames = out.as_chunks::<2>().0.iter().step_by(8);
    let samples = frames.len() * 2;
    for pair in frames {
        power += pair[0] * pair[0] + pair[1] * pair[1];
    }
    (power / samples.max(1) as f32).sqrt()
}

pub enum AudioSinkHandle {
    #[cfg(target_os = "linux")]
    PipeWire {
        stop: Arc<AtomicBool>,
        quit_tx: pipewire::channel::Sender<()>,
        _thread: std::thread::JoinHandle<()>,
    },
    Cpal {
        stop_tx: std::sync::mpsc::Sender<()>,
        shared: Arc<OutputShared>,
        _thread: std::thread::JoinHandle<()>,
    },
}

impl Drop for AudioSinkHandle {
    fn drop(&mut self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::PipeWire { stop, quit_tx, .. } => {
                stop.store(true, Ordering::Release);
                let _ = quit_tx.send(());
            }
            Self::Cpal { stop_tx, shared, .. } => {
                let _ = stop_tx.send(());
                shared.wake_sink();
            }
        }
    }
}

pub fn start_audio_sink(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> Result<AudioSinkHandle> {
    #[cfg(target_os = "linux")]
    {
        match start_pipewire_sink(cons, shared.clone()) {
            Ok(handle) => {
                tracing::info!("Started native PipeWire audio sink (application.name = Noctune, 1024/48000)");
                Ok(handle)
            }
            Err((err, returned_cons)) => {
                tracing::warn!("PipeWire sink unavailable ({err:#}), falling back to cpal");
                start_cpal_sink(returned_cons, shared)
            }
        }
    }

    #[cfg(target_os = "android")]
    {
        start_android_sink(cons, shared)
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        start_cpal_sink(cons, shared)
    }
}

#[cfg(target_os = "linux")]
fn start_pipewire_sink(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> std::result::Result<AudioSinkHandle, (anyhow::Error, HeapCons<f32>)> {
    use libspa::param::audio::{AudioFormat, AudioInfoRaw};
    use libspa::pod::Pod;
    use pipewire as pw;

    let pw_runtime_ok = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| std::path::PathBuf::from(d).join("pipewire-0").exists())
        .unwrap_or(false);
    if !pw_runtime_ok {
        return Err((anyhow::anyhow!("pipewire-0 socket not found"), cons));
    }

    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = stop.clone();
    let cons_slot = Arc::new(Mutex::new(Some(cons)));
    let cons_thread = cons_slot.clone();
    let (quit_tx, quit_rx) = pw::channel::channel::<()>();
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);

    let thread = match std::thread::Builder::new()
        .name("noctune-pipewire".into())
        .spawn(move || {
            pw::init();

            let mainloop = match pw::main_loop::MainLoopRc::new(None) {
                Ok(ml) => ml,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("MainLoop::new: {e}")));
                    return;
                }
            };
            let context = match pw::context::ContextRc::new(&mainloop, None) {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Context::new: {e}")));
                    return;
                }
            };
            let core = match context.connect_rc(None) {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Core connect: {e}")));
                    return;
                }
            };

            let props = pw::properties::properties! {
                *pw::keys::MEDIA_TYPE => "Audio",
                *pw::keys::MEDIA_CATEGORY => "Playback",
                *pw::keys::MEDIA_ROLE => "Music",
                *pw::keys::APP_NAME => "Noctune",
                *pw::keys::APP_ICON_NAME => "noctune",
                *pw::keys::NODE_NAME => "noctune",
                *pw::keys::NODE_DESCRIPTION => "Noctune",
                *pw::keys::NODE_LATENCY => "1024/48000",
            };

            let stream = match pw::stream::StreamBox::new(&core, "Noctune", props) {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Stream::new: {e}")));
                    return;
                }
            };

            let _quit_attached = quit_rx.attach(mainloop.loop_(), {
                let ml = mainloop.clone();
                move |_| ml.quit()
            });

            let mut cons_opt: Option<HeapCons<f32>> = None;
            let cons_for_cb = cons_thread.clone();
            let shared_cb = shared.clone();
            let stop_cb = stop_clone.clone();
            let weak_loop = mainloop.downgrade();

            let _listener = match stream
                .add_local_listener_with_user_data(())
                .process(move |stream, _| {
                    if stop_cb.load(Ordering::Relaxed) {
                        if let Some(ml) = weak_loop.upgrade() {
                            ml.quit();
                        }
                        return;
                    }
                    if cons_opt.is_none() {
                        cons_opt = cons_for_cb.lock().take();
                    }
                    let Some(mut buffer) = stream.dequeue_buffer() else {
                        return;
                    };
                    let requested = buffer.requested() as usize;
                    let datas = buffer.datas_mut();
                    if datas.is_empty() {
                        return;
                    }
                    let data = &mut datas[0];
                    if let Some(slice) = data.data() {
                        let max_frames = slice.len() / 8;
                        let n_frames = if requested > 0 {
                            requested.min(max_frames)
                        } else {
                            max_frames.min(1024)
                        };
                        let n_samples = n_frames * 2;
                        let n_bytes = n_samples * 4;
                        let f32_slice: &mut [f32] = unsafe {
                            std::slice::from_raw_parts_mut(
                                slice.as_mut_ptr() as *mut f32,
                                n_samples,
                            )
                        };
                        if let Some(ref mut c) = cons_opt {
                            render_audio_block(c, &shared_cb, f32_slice);
                        } else {
                            f32_slice.fill(0.0);
                        }
                        let chunk = data.chunk_mut();
                        *chunk.offset_mut() = 0;
                        *chunk.stride_mut() = 8;
                        *chunk.size_mut() = n_bytes as u32;
                    }
                })
                .register()
            {
                Ok(l) => l,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Stream listener: {e}")));
                    return;
                }
            };

            let mut audio_info = AudioInfoRaw::new();
            audio_info.set_format(AudioFormat::F32LE);
            audio_info.set_rate(OUTPUT_SAMPLE_RATE);
            audio_info.set_channels(2);
            let mut pos = [0u32; 64];
            pos[0] = libspa::sys::SPA_AUDIO_CHANNEL_FL;
            pos[1] = libspa::sys::SPA_AUDIO_CHANNEL_FR;
            audio_info.set_position(pos);

            let obj = libspa::pod::Object {
                type_: libspa::sys::SPA_TYPE_OBJECT_Format,
                id: libspa::sys::SPA_PARAM_EnumFormat,
                properties: audio_info.into(),
            };
            let values: Vec<u8> = match libspa::pod::serialize::PodSerializer::serialize(
                std::io::Cursor::new(Vec::new()),
                &libspa::pod::Value::Object(obj),
            ) {
                Ok(res) => res.0.into_inner(),
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Pod serialize: {e:?}")));
                    return;
                }
            };

            let Some(pod) = Pod::from_bytes(&values) else {
                let _ = ready_tx.send(Err(anyhow::anyhow!("Invalid SPA format pod")));
                return;
            };
            let mut params = [pod];
            if let Err(e) = stream.connect(
                libspa::utils::Direction::Output,
                None,
                pw::stream::StreamFlags::AUTOCONNECT
                    | pw::stream::StreamFlags::MAP_BUFFERS
                    | pw::stream::StreamFlags::RT_PROCESS,
                &mut params,
            ) {
                let _ = ready_tx.send(Err(anyhow::anyhow!("Stream connect: {e}")));
                return;
            }

            shared.stream_playing.store(true, Ordering::Release);
            let _ = ready_tx.send(Ok(()));
            mainloop.run();
            shared.stream_playing.store(false, Ordering::Release);
        }) {
        Ok(t) => t,
        Err(e) => {
            let recovered = cons_slot.lock().take();
            if let Some(c) = recovered {
                return Err((anyhow::anyhow!("spawn noctune-pipewire: {e}"), c));
            }
            unreachable!("consumer never moved before thread spawn");
        }
    };

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(AudioSinkHandle::PipeWire {
            stop,
            quit_tx,
            _thread: thread,
        }),
        Ok(Err(e)) => {
            let _ = quit_tx.send(());
            let _ = thread.join();
            let recovered = cons_slot
                .lock()
                .take()
                .unwrap_or_else(|| ringbuf::HeapRb::<f32>::new(4).split().1);
            Err((e, recovered))
        }
        Err(e) => {
            let _ = thread.join();
            let recovered = cons_slot
                .lock()
                .take()
                .unwrap_or_else(|| ringbuf::HeapRb::<f32>::new(4).split().1);
            Err((anyhow::anyhow!("PipeWire thread exited prematurely: {e}"), recovered))
        }
    }
}

// Oboe's default output follows Android's media route. Keep the engine's stereo
// 48 kHz clock across route changes (NEVER call default_output_config(), which picks 192 kHz!).
#[cfg(target_os = "android")]
fn start_android_sink(cons: HeapCons<f32>, shared: Arc<OutputShared>) -> Result<AudioSinkHandle> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::mpsc::{channel, sync_channel, TryRecvError};
    use std::time::{Duration, Instant};

    const REOPEN_BACKOFF_MS: [u64; 4] = [40, 100, 250, 500];

    let (ready_tx, ready_rx) = sync_channel::<Result<()>>(1);
    let (stop_tx, stop_rx) = channel();
    let shared_handle = shared.clone();
    let thread = std::thread::Builder::new().name("ym-media-route".into()).spawn(move || {
        let input = Arc::new(Mutex::new(cons));
        let mut started = false;
        let mut backoff_idx = 0usize;
        loop {
            if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                return;
            }
            // After an initial open, never reopen onto phone speaker when paused/stopped!
            if started && !shared.playing.load(Ordering::Acquire) {
                shared.prepare_sink_wait();
                if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                    return;
                }
                if !shared.playing.load(Ordering::Acquire) {
                    shared.wait_sink_if_not_signaled(None);
                    continue;
                }
            }
            if started && shared.playing.load(Ordering::Acquire) {
                // Smooth 5-8 ms fade-in after route change so plugging headphones never pops
                shared.dsp.lock().reset_play_env();
            }

            let failed = Arc::new(AtomicBool::new(false));
            let open = || -> Result<cpal::Stream> {
                let device = cpal::default_host().default_output_device()
                    .ok_or_else(|| anyhow::anyhow!("No Android media output"))?;
                let config = cpal::StreamConfig {
                    channels: 2,
                    sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                    buffer_size: cpal::BufferSize::Default,
                };
                let source = input.clone();
                let state = shared.clone();
                let disconnect = failed.clone();
                let wake_err = shared.clone();
                let stream = device.build_output_stream(&config,
                    move |data: &mut [f32], _| {
                        if let Some(mut consumer) = source.try_lock() {
                            render_audio_block(&mut consumer, &state, data);
                        } else { data.fill(0.0); }
                    },
                    move |_| {
                        disconnect.store(true, Ordering::Release);
                        wake_err.wake_sink();
                    }, None)?;
                stream.play()?;
                Ok(stream)
            };
            match open() {
                Ok(stream) => {
                    backoff_idx = 0;
                    if !started { let _ = ready_tx.send(Ok(())); started = true; }
                    let mut stream_playing = true;
                    shared.stream_playing.store(true, Ordering::Release);
                    let mut pause_failures: u8 = 0;
                    let mut next_pause_retry_at: Option<Instant> = None;
                    let mut pause_wait_start: Option<Instant> = None;

                    // Both Oboe error callbacks may fire. Only this owner may
                    // destroy or reopen the stream, never the callback itself.
                    loop {
                        shared.prepare_sink_wait();
                        if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                            shared.stream_playing.store(false, Ordering::Release);
                            drop(stream);
                            return;
                        }
                        if failed.load(Ordering::Acquire) {
                            break;
                        }
                        let want_playing = shared.playing.load(Ordering::Acquire);
                        if want_playing {
                            pause_wait_start = None;
                            pause_failures = 0;
                            next_pause_retry_at = None;
                            if !stream_playing {
                                shared.dsp.lock().reset_play_env();
                                if stream.play().is_err() {
                                    break;
                                }
                                stream_playing = true;
                                shared.stream_playing.store(true, Ordering::Release);
                            }
                            shared.wait_sink_if_not_signaled(None);
                        } else if stream_playing && pause_failures < 3 {
                            if let Some(retry_at) = next_pause_retry_at {
                                let now = Instant::now();
                                if now < retry_at {
                                    shared.wait_sink_if_not_signaled(Some(retry_at - now));
                                    continue;
                                }
                            }
                            let started_at = *pause_wait_start.get_or_insert_with(Instant::now);
                            let silent = shared
                                .dsp
                                .try_lock()
                                .is_some_and(|dsp| dsp.is_effectively_silent())
                                || started_at.elapsed() >= Duration::from_millis(28);
                            if !silent {
                                shared.wait_sink_if_not_signaled(Some(Duration::from_millis(10)));
                                continue;
                            }
                            pause_wait_start = None;
                            match stream.pause() {
                                Ok(()) => {
                                    stream_playing = false;
                                    shared.stream_playing.store(false, Ordering::Release);
                                    pause_failures = 0;
                                    next_pause_retry_at = None;
                                    shared.wait_sink_if_not_signaled(None);
                                }
                                Err(err) => {
                                    pause_failures = pause_failures.saturating_add(1);
                                    if pause_failures < 3 {
                                        next_pause_retry_at =
                                            Some(Instant::now() + Duration::from_millis(100));
                                        shared.wait_sink_if_not_signaled(Some(
                                            Duration::from_millis(100),
                                        ));
                                    } else {
                                        tracing::warn!("Android Oboe stream.pause() rejected {pause_failures} times ({err}); keeping zero-fill fallback");
                                        shared.wait_sink_if_not_signaled(None);
                                    }
                                }
                            }
                        } else {
                            shared.wait_sink_if_not_signaled(None);
                        }
                    }
                    shared.stream_playing.store(false, Ordering::Release);
                    drop(stream);
                }
                Err(err) if !started => { let _ = ready_tx.send(Err(err)); return; }
                Err(_) => {}
            }
            if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                return;
            }
            let delay = Duration::from_millis(REOPEN_BACKOFF_MS[backoff_idx]);
            backoff_idx = (backoff_idx + 1).min(REOPEN_BACKOFF_MS.len() - 1);
            shared.prepare_sink_wait();
            if !matches!(stop_rx.try_recv(), Err(TryRecvError::Empty)) {
                return;
            }
            shared.wait_sink_if_not_signaled(Some(delay));
        }
    })?;
    ready_rx.recv()??;
    Ok(AudioSinkHandle::Cpal { stop_tx, shared: shared_handle, _thread: thread })
}

#[cfg(not(target_os = "android"))]
fn start_cpal_sink(
    mut cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> Result<AudioSinkHandle> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let shared_handle = shared.clone();

    let thread = std::thread::Builder::new()
        .name("noctune-cpal".into())
        .spawn(move || {
            let host = cpal::default_host();
            let Some(device) = host.default_output_device() else {
                let _ = ready_tx.send(Err(anyhow::anyhow!("No default audio output device found")));
                return;
            };
            let (config, out_channels) = match device.supported_output_configs() {
                Ok(mut ranges) => {
                    let supports_48k_stereo = ranges.any(|r| {
                        r.channels() == 2
                            && r.min_sample_rate().0 <= OUTPUT_SAMPLE_RATE
                            && r.max_sample_rate().0 >= OUTPUT_SAMPLE_RATE
                    });
                    if supports_48k_stereo {
                        (
                            cpal::StreamConfig {
                                channels: 2,
                                sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                                buffer_size: cpal::BufferSize::Default,
                            },
                            2usize,
                        )
                    } else if let Ok(def) = device.default_output_config() {
                        let cfg = def.config();
                        let ch = cfg.channels.max(1) as usize;
                        (cfg, ch)
                    } else {
                        (
                            cpal::StreamConfig {
                                channels: 2,
                                sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                                buffer_size: cpal::BufferSize::Default,
                            },
                            2usize,
                        )
                    }
                }
                Err(_) => (
                    cpal::StreamConfig {
                        channels: 2,
                        sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                        buffer_size: cpal::BufferSize::Default,
                    },
                    2usize,
                ),
            };
            let mut output = match cpal_output::CpalOutput::new(config.sample_rate.0, out_channels) {
                Ok(output) => output,
                Err(err) => {
                    // A disconnected receiver means the caller has already gone away.
                    let _ = ready_tx.send(Err(err));
                    return;
                }
            };
            let shared_cb = shared.clone();
            let stream = match device.build_output_stream(
                &config,
                move |data: &mut [f32], _| output.render(&mut cons, &shared_cb, data),
                |err| tracing::error!("cpal audio output error: {err}"),
                None,
            ) {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(e.into()));
                    return;
                }
            };
            if let Err(e) = stream.play() {
                let _ = ready_tx.send(Err(e.into()));
                return;
            }
            shared.stream_playing.store(true, Ordering::Release);
            let _ = ready_tx.send(Ok(()));
            let _ = stop_rx.recv();
            shared.stream_playing.store(false, Ordering::Release);
            drop(stream);
        })?;

    ready_rx.recv()??;
    Ok(AudioSinkHandle::Cpal {
        stop_tx,
        shared: shared_handle,
        _thread: thread,
    })
}

#[cfg(test)]
mod tests {
    use super::{signal_level, OutputShared, SpectrumAnalyzer, SPECTRUM_BANDS};
    use crate::dsp::OUTPUT_SAMPLE_RATE;
    use std::f32::consts::PI;

    #[test]
    fn stereo_level_tracks_power_and_silence() {
        assert_eq!(signal_level(&[]), 0.0);
        assert_eq!(signal_level(&[0.0; 512]), 0.0);
        assert_eq!(signal_level(&[0.25, -0.25].repeat(256)), 0.25);
        assert!((signal_level(&[0.0, 1.0].repeat(256)) - 0.5_f32.sqrt()).abs() < 1e-6);
    }

    #[test]
    fn test_spectrum_detects_tone_and_decays_on_silence() {
        let shared = OutputShared::new(1.0);
        assert_eq!(shared.spectrum(), [0.0; SPECTRUM_BANDS]);

        // Generate 8192 frames (~170 ms, 16 hops) of a 440 Hz stereo sine wave so initial ring-fill transient decays
        let frames = 8192usize;
        let mut tone = Vec::with_capacity(frames * 2);
        for n in 0..frames {
            let s = 0.5 * (2.0 * PI * 440.0 * n as f32 / OUTPUT_SAMPLE_RATE as f32).sin();
            tone.push(s);
            tone.push(s);
        }
        shared.update_spectrum(&tone);

        let spec = shared.spectrum();
        for &v in &spec {
            assert!(v.is_finite() && (0.0..=1.0).contains(&v));
        }

        // Find the band closest to 440 Hz and ensure sharp frequency localization
        let freqs = SpectrumAnalyzer::band_frequencies_hz();
        let target_band = freqs
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (*a - 440.0).abs().total_cmp(&(*b - 440.0).abs()))
            .map(|(i, _)| i)
            .unwrap();
        let peak_val = spec[target_band];
        let sub_bass_val = spec[0];
        let far_high_val = spec[SPECTRUM_BANDS - 1];

        assert!(
            peak_val > 0.3,
            "expected band {target_band} ({:.1} Hz) > 0.3, got {peak_val}",
            freqs[target_band]
        );
        assert!(
            sub_bass_val < 0.05 && far_high_val < 0.05,
            "expected crisp 2048-pt FFT selectivity (sub={sub_bass_val}, high={far_high_val})"
        );

        // Feed silence hops and verify smooth monotonic decay toward 0.0
        let silence_block = vec![0.0f32; 512 * 2];
        let mut prev = peak_val;
        for _ in 0..6 {
            shared.update_spectrum(&silence_block);
            let cur = shared.spectrum()[target_band];
            assert!(
                cur < prev && cur >= 0.0,
                "expected smooth decay on silence: prev={prev}, cur={cur}"
            );
            prev = cur;
        }
        for _ in 0..64 {
            shared.decay_spectrum();
        }
        let final_spec = shared.spectrum();
        assert!(
            final_spec.iter().all(|&v| v == 0.0),
            "expected full decay to 0.0, got max={}",
            final_spec.iter().copied().fold(0.0f32, f32::max)
        );
    }

    #[test]
    fn beat_tracker_catches_mastered_kicks_double_kicks_snares_without_strobing() {
        let sr = OUTPUT_SAMPLE_RATE as f32;
        let shared = OutputShared::new(1.0);

        // 1. Sustained constant sub-bass (35 Hz alone, then 55 Hz + 1 kHz chord) must NOT strobe.
        let block_frames = 1024usize;
        for (f1, f2) in [(35.0f32, 0.0f32), (55.0, 1000.0)] {
            shared.decay_spectrum();
            let mut seq_after_warmup = None;
            let mut sample_idx = 0usize;
            for blk in 0..94 {
                let mut pcm = Vec::with_capacity(block_frames * 2);
                for _ in 0..block_frames {
                    let t = sample_idx as f32 / sr;
                    let s = 0.30 * (2.0 * PI * f1 * t).sin()
                        + if f2 > 0.0 {
                            0.15 * (2.0 * PI * f2 * t).sin()
                        } else {
                            0.0
                        };
                    pcm.push(s);
                    pcm.push(s);
                    sample_idx += 1;
                }
                shared.update_spectrum(&pcm);
                if blk == 14 {
                    let snap = shared.audio_beat();
                    seq_after_warmup = Some((snap.kick_seq, snap.snare_seq));
                }
            }
            let steady = shared.audio_beat();
            assert_eq!(
                Some((steady.kick_seq, steady.snare_seq)),
                seq_after_warmup,
                "sustained constant tone ({f1} Hz + {f2} Hz) must never strobe"
            );
        }

        // 2. Brickwalled mastered track (~-8 LUFS): continuous 60 Hz 808 bassline +
        //    kicks at [0.20, 0.66, 0.82 (160ms double-kick!), 1.28, 1.74] +
        //    snares/claps at [0.43, 1.05, 1.51, 1.97], passed through tanh mastering limiter.
        shared.decay_spectrum();
        let start_snap = shared.audio_beat();
        let kick_times = [0.20f32, 0.66, 0.82, 1.28, 1.74];
        let snare_times = [0.43f32, 1.05, 1.51, 1.97];
        let total_frames = (2.3 * sr) as usize;
        let mut noise_state = 0x1234_5678u32;
        let mut kick_hits_times = Vec::new();
        let mut snare_hits_times = Vec::new();
        let mut last_k = start_snap.kick_seq;
        let mut last_s = start_snap.snare_seq;

        let mut f = 0usize;
        while f < total_frames {
            let n = block_frames.min(total_frames - f);
            let mut pcm = Vec::with_capacity(n * 2);
            for i in 0..n {
                let t = (f + i) as f32 / sr;
                // Continuous loud 808 bassline + warm synth pad
                let mut s = 0.24 * (2.0 * PI * 60.0 * t).sin()
                    + 0.10 * (2.0 * PI * 330.0 * t).sin();
                // Add punchy pitch-swept kick drums
                for &kt in &kick_times {
                    let dt = t - kt;
                    if (0.0..0.09).contains(&dt) {
                        let env = (-dt * 34.0).exp();
                        let freq = 52.0 + 110.0 * (-dt * 45.0).exp();
                        s += 0.68 * env * (2.0 * PI * freq * dt).sin();
                    }
                }
                // Add crisp snares / claps (high-frequency noise burst + 220 Hz snap)
                for &st in &snare_times {
                    let dt = t - st;
                    if (0.0..0.08).contains(&dt) {
                        noise_state = noise_state.wrapping_mul(1664525).wrapping_add(1013904223);
                        let white = ((noise_state >> 9) as f32 / (1u32 << 23) as f32) * 2.0 - 1.0;
                        let env = (-dt * 42.0).exp();
                        s += 0.55 * env * white;
                    }
                }
                // Soft mastering limiter (simulating loud brickwalled pop/rap/EDM master)
                let limited = (s * 1.35).tanh() * 0.92;
                pcm.push(limited);
                pcm.push(limited);
            }
            shared.update_spectrum(&pcm);
            let snap = shared.audio_beat();
            let cur_t = (f + n) as f32 / sr;
            if snap.kick_seq != last_k {
                kick_hits_times.push(cur_t);
                last_k = snap.kick_seq;
            }
            if snap.snare_seq != last_s {
                snare_hits_times.push(cur_t);
                last_s = snap.snare_seq;
            }
            f += n;
        }

        for &kt in &kick_times {
            assert!(
                kick_hits_times.iter().any(|&ht| ht >= kt && ht <= kt + 0.06),
                "missed kick at {kt:.2}s! detected kicks at {kick_hits_times:?}"
            );
        }
        for &st in &snare_times {
            assert!(
                snare_hits_times.iter().any(|&ht| ht >= st && ht <= st + 0.06),
                "missed snare at {st:.2}s! detected snares at {snare_hits_times:?}"
            );
        }

        // 3. Quiet acoustic/lo-fi track (10x quieter) must also capture every kick.
        shared.decay_spectrum();
        let quiet_start = shared.audio_beat().kick_seq;
        let quiet_kicks = [0.25f32, 0.75, 1.25];
        let q_frames = (1.6 * sr) as usize;
        let mut q_hits = Vec::new();
        let mut last_qk = quiet_start;
        let mut qf = 0usize;
        while qf < q_frames {
            let n = block_frames.min(q_frames - qf);
            let mut pcm = Vec::with_capacity(n * 2);
            for i in 0..n {
                let t = (qf + i) as f32 / sr;
                let mut s = 0.020 * (2.0 * PI * 75.0 * t).sin();
                for &kt in &quiet_kicks {
                    let dt = t - kt;
                    if (0.0..0.08).contains(&dt) {
                        let env = (-dt * 30.0).exp();
                        s += 0.075 * env * (2.0 * PI * 85.0 * dt).sin();
                    }
                }
                pcm.push(s);
                pcm.push(s);
            }
            shared.update_spectrum(&pcm);
            let snap = shared.audio_beat();
            if snap.kick_seq != last_qk {
                q_hits.push((qf + n) as f32 / sr);
                last_qk = snap.kick_seq;
            }
            qf += n;
        }
        for &kt in &quiet_kicks {
            assert!(
                q_hits.iter().any(|&ht| ht >= kt && ht <= kt + 0.06),
                "missed quiet-track kick at {kt:.2}s! detected at {q_hits:?}"
            );
        }
    }
}
