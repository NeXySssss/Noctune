use crate::dsp::{DspProcessor, EqSettings, OUTPUT_SAMPLE_RATE};
use anyhow::Result;
use parking_lot::{Condvar, Mutex};
use ringbuf::traits::{Consumer, Split};
use ringbuf::HeapCons;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

#[cfg(any(target_os = "android", test))]
mod android_output;
mod cpal_output;
#[cfg(target_os = "ios")]
pub mod ios_output;
#[cfg(target_os = "macos")]
mod macos_device_watch;
#[cfg(target_os = "windows")]
mod windows_device_watch;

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
    pub stopped: AtomicBool,
    pub keep_session_alive: AtomicBool,
    pub stream_playing: AtomicBool,
    pub flush_requested: AtomicBool,
    pub flush_generation: AtomicU64,
    pub skip_stale_samples: AtomicUsize,
    pub flush_sync: Mutex<()>,
    pub played_frames: AtomicU64,
    pub volume_bits: AtomicU32,
    pub muted: AtomicBool,
    pub(crate) level_bits: AtomicU32,
    pub(crate) speed_bits: AtomicU32,
    pub eq_dirty: Mutex<Option<EqSettings>>,
    pub spectrum: [AtomicU32; SPECTRUM_BANDS],
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    spectrum_enabled: AtomicBool,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    spectrum_analyzer: Mutex<Option<Box<SpectrumAnalyzer>>>,
    beat_atomics: BeatAtomics,
    beat_tracker: Mutex<BeatTracker>,
    sink_wake: (Mutex<bool>, Condvar),
}

pub(crate) fn should_keep_ios_audio_session(wants_play: bool, keep_session_alive: bool) -> bool {
    wants_play || keep_session_alive
}

impl OutputShared {
    pub fn new(initial_volume: f32) -> Self {
        let vol = initial_volume.clamp(0.0, 1.0);
        Self {
            dsp: Mutex::new(DspProcessor::new(OUTPUT_SAMPLE_RATE, vol)),
            playing: AtomicBool::new(false),
            stopped: AtomicBool::new(true),
            keep_session_alive: AtomicBool::new(false),
            stream_playing: AtomicBool::new(false),
            flush_requested: AtomicBool::new(false),
            flush_generation: AtomicU64::new(0),
            skip_stale_samples: AtomicUsize::new(0),
            flush_sync: Mutex::new(()),
            played_frames: AtomicU64::new(0),
            volume_bits: AtomicU32::new(vol.to_bits()),
            muted: AtomicBool::new(false),
            level_bits: AtomicU32::new(0),
            speed_bits: AtomicU32::new(1.0f32.to_bits()),
            eq_dirty: Mutex::new(None),
            spectrum: std::array::from_fn(|_| AtomicU32::new(0)),
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            spectrum_enabled: AtomicBool::new(false),
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            spectrum_analyzer: Mutex::new(None),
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

    pub fn should_keep_audio_session_active(&self) -> bool {
        should_keep_ios_audio_session(
            self.playing.load(Ordering::Acquire),
            self.keep_session_alive.load(Ordering::Acquire),
        )
    }

    pub(crate) fn prepare_sink_wait(&self) {
        *self.sink_wake.0.lock() = false;
    }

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

    /// Enable or disable the 2048-pt FFT spectrum analyzer lazily.
    /// Pre-allocates the analyzer on the caller thread before enabling so the RT audio callback
    /// performs zero heap allocations or trig table initialization; drops buffers immediately when off.
    pub fn set_spectrum_enabled(&self, enabled: bool) {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let mut slot = self.spectrum_analyzer.lock();
            if enabled {
                if slot.is_none() {
                    *slot = Some(Box::new(SpectrumAnalyzer::new(OUTPUT_SAMPLE_RATE)));
                }
                self.spectrum_enabled.store(true, Ordering::Release);
            } else {
                self.spectrum_enabled.store(false, Ordering::Release);
                *slot = None;
                for b in &self.spectrum {
                    b.store(0, Ordering::Relaxed);
                }
            }
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let _ = enabled;
    }

    pub fn is_spectrum_enabled(&self) -> bool {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            self.spectrum_enabled.load(Ordering::Acquire)
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            false
        }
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
    /// On Android mobile (where no FFT spectrum visualizer exists), or when desktop spectrum
    /// consumers (visualizer/lights) are disabled, skips the 2048-pt FFT completely while
    /// keeping the lightweight 3-band BeatTracker active.
    pub fn update_spectrum(&self, interleaved: &[f32]) {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        if self.spectrum_enabled.load(Ordering::Acquire)
            && let Some(mut slot) = self.spectrum_analyzer.try_lock()
            && let Some(analyzer) = slot.as_mut()
        {
            analyzer.process_interleaved(interleaved, &self.spectrum);
        }
        if let Some(mut tracker) = self.beat_tracker.try_lock() {
            tracker.process_interleaved(interleaved, &self.beat_atomics);
        }
    }

    /// Non-blocking smooth decay toward 0.0 when paused/silent (never blocks RT callback).
    pub fn decay_spectrum(&self) {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        if self.spectrum_enabled.load(Ordering::Acquire)
            && let Some(mut slot) = self.spectrum_analyzer.try_lock()
            && let Some(analyzer) = slot.as_mut()
        {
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

/// Fill stereo interleaved `f32` buffer from the lock-free ringbuf and apply real-time DSP
/// without ever blocking (for PipeWire / CPAL RT audio callbacks).
pub fn render_audio_block(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    out: &mut [f32],
) {
    render_engine_frames_inner(cons, shared, out, false, true);
}

/// Fill stereo interleaved `f32` buffer from the ringbuf and apply DSP for blocking writer sinks
/// (such as Android `AudioTrack`), avoiding `try_lock` silence glitches on EQ/seek contention.
#[cfg(target_os = "android")]
pub(super) fn render_audio_block_blocking(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    out: &mut [f32],
) {
    render_engine_frames_blocking_inner(cons, shared, out, false, true);
}

#[cfg(target_os = "android")]
pub(super) fn render_engine_frames_blocking(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    out: &mut [f32],
    flushed: bool,
) {
    render_engine_frames_blocking_inner(cons, shared, out, flushed, false);
}

#[cfg(target_os = "android")]
fn render_engine_frames_blocking_inner(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    out: &mut [f32],
    flushed: bool,
    consume_flush_flag: bool,
) {
    let _flush_guard = shared.flush_sync.lock();
    let mut dsp = shared.dsp.lock();
    let did_flush = if consume_flush_flag {
        flushed || shared.flush_requested.swap(false, Ordering::AcqRel)
    } else {
        flushed
    };
    render_engine_frames_locked(cons, shared, &mut dsp, out, did_flush, true);
}

fn render_engine_frames(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    out: &mut [f32],
    flushed: bool,
) {
    render_engine_frames_inner(cons, shared, out, flushed, false);
}

fn render_engine_frames_inner(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    out: &mut [f32],
    flushed: bool,
    consume_flush_flag: bool,
) {
    // Never block the device thread, even if a flush coincides with contention.
    // Acquire both locks BEFORE consuming `flush_requested` so `decoder_loop` never observes
    // `flush_requested == false` while a deferred flush is still pending.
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
    let did_flush = if consume_flush_flag {
        flushed || shared.flush_requested.swap(false, Ordering::AcqRel)
    } else {
        flushed
    };
    render_engine_frames_locked(cons, shared, &mut dsp, out, did_flush, false);
}

fn render_engine_frames_locked(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    dsp: &mut DspProcessor,
    out: &mut [f32],
    flushed: bool,
    blocking: bool,
) {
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
        dsp.reset_for_flush();
        shared.reset_beat_tracker();
    }
    if blocking {
        if let Some(eq) = shared.eq_dirty.lock().take() {
            dsp.apply_eq(&eq);
        }
    } else if let Some(mut dirty) = shared.eq_dirty.try_lock()
        && let Some(eq) = dirty.take()
    {
        dsp.apply_eq(&eq);
    }
    dsp.set_volume(vol, muted);
    dsp.set_playing(is_playing);

    if out.is_empty() {
        return;
    }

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
    if popped == 0 && is_playing {
        // Never ramp `play_env` up to 1.0 on pure underrun/buffering silence so returning
        // audio always fades in smoothly over 8 ms with zero pop/click.
        dsp.set_playing(false);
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOutputDevice {
    pub name: String,
    pub is_default: bool,
}

pub fn list_output_devices() -> Result<Vec<AudioOutputDevice>> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        #[cfg(target_os = "windows")]
        windows_device_watch::ensure_process_mta_for_cpal();
        use cpal::traits::{DeviceTrait, HostTrait};
        let host = cpal::default_host();
        let default_name = host
            .default_output_device()
            .and_then(|d| d.description().ok().map(|desc| desc.name().to_owned()));
        let mut out = Vec::new();
        for dev in host.output_devices()? {
            if let Ok(desc) = dev.description() {
                let name = desc.name().to_owned();
                let is_default = default_name.as_deref() == Some(name.as_str());
                out.push(AudioOutputDevice { name, is_default });
            }
        }
        Ok(out)
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        Ok(Vec::new())
    }
}

#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
pub(crate) fn is_default_device_selector(selector: Option<&str>) -> bool {
    match selector {
        None => true,
        Some(s) => s.trim().eq_ignore_ascii_case("default"),
    }
}

#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
pub(crate) fn select_output_device_by_name<T>(
    mut devices: Vec<(String, T)>,
    selector: &str,
) -> Result<T> {
    let trimmed = selector.trim();
    if trimmed.is_empty() {
        anyhow::bail!("Audio output device '{selector}' not found");
    }

    // 1. Exact match
    if let Some(idx) = devices
        .iter()
        .position(|(name, _)| name == selector || name == trimmed)
    {
        return Ok(devices.swap_remove(idx).1);
    }

    // 2. Case-insensitive exact match
    let needle_lower = trimmed.to_lowercase();
    let ci_exact_indices: Vec<usize> = devices
        .iter()
        .enumerate()
        .filter_map(|(idx, (name, _))| (name.to_lowercase() == needle_lower).then_some(idx))
        .collect();
    if ci_exact_indices.len() == 1 {
        return Ok(devices.swap_remove(ci_exact_indices[0]).1);
    }
    if ci_exact_indices.len() > 1 {
        let candidates: Vec<&str> = ci_exact_indices
            .iter()
            .map(|&i| devices[i].0.as_str())
            .collect();
        anyhow::bail!(
            "Audio output device '{selector}' is ambiguous; matching devices: {}",
            candidates.join(", ")
        );
    }

    // 3. Unique case-insensitive substring match
    let sub_indices: Vec<usize> = devices
        .iter()
        .enumerate()
        .filter_map(|(idx, (name, _))| {
            name.to_lowercase()
                .contains(&needle_lower)
                .then_some(idx)
        })
        .collect();
    match sub_indices.len() {
        0 => anyhow::bail!("Audio output device '{selector}' not found"),
        1 => Ok(devices.swap_remove(sub_indices[0]).1),
        _ => {
            let candidates: Vec<&str> = sub_indices
                .iter()
                .map(|&i| devices[i].0.as_str())
                .collect();
            anyhow::bail!(
                "Audio output device '{selector}' is ambiguous; matching devices: {}",
                candidates.join(", ")
            );
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn resolve_cpal_device(host: &cpal::Host, selector: &str) -> Result<cpal::Device> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let mut named = Vec::new();
    for dev in host.output_devices()? {
        if let Ok(desc) = dev.description() {
            named.push((desc.name().to_owned(), dev));
        }
    }
    select_output_device_by_name(named, selector)
}

/// Zero-lock RAII guard returning `HeapCons<f32>` back into `slot` when dropped
/// (e.g. when the audio stream/callback drops on sink shutdown).
struct ConsReturnGuard {
    cons: Option<HeapCons<f32>>,
    slot: Arc<Mutex<Option<HeapCons<f32>>>>,
}

impl ConsReturnGuard {
    fn new(cons: HeapCons<f32>, slot: Arc<Mutex<Option<HeapCons<f32>>>>) -> Self {
        Self {
            cons: Some(cons),
            slot,
        }
    }

    fn get_mut(&mut self) -> Option<&mut HeapCons<f32>> {
        self.cons.as_mut()
    }
}

impl Drop for ConsReturnGuard {
    fn drop(&mut self) {
        if let Some(cons) = self.cons.take() {
            *self.slot.lock() = Some(cons);
        }
    }
}

pub enum AudioSinkHandle {
    #[cfg(all(target_os = "linux", feature = "pipewire"))]
    PipeWire {
        stop: Arc<AtomicBool>,
        quit_tx: pipewire::channel::Sender<()>,
        cons_slot: Arc<Mutex<Option<HeapCons<f32>>>>,
        thread: Option<std::thread::JoinHandle<()>>,
    },
    #[cfg(target_os = "android")]
    Android {
        stop_tx: std::sync::mpsc::Sender<()>,
        shared: Arc<OutputShared>,
        cons_slot: Arc<Mutex<Option<HeapCons<f32>>>>,
        thread: Option<std::thread::JoinHandle<()>>,
    },
    #[cfg(target_os = "ios")]
    Cpal {
        stop_tx: std::sync::mpsc::Sender<()>,
        shared: Arc<OutputShared>,
        cons_slot: Arc<Mutex<Option<HeapCons<f32>>>>,
        thread: Option<std::thread::JoinHandle<()>>,
    },
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    Cpal {
        ctrl_tx: std::sync::mpsc::Sender<CpalControl>,
        shared: Arc<OutputShared>,
        cons_slot: Arc<Mutex<Option<HeapCons<f32>>>>,
        thread: Option<std::thread::JoinHandle<()>>,
    },
    Null {
        stop: Arc<AtomicBool>,
        shared: Arc<OutputShared>,
        cons_slot: Arc<Mutex<Option<HeapCons<f32>>>>,
        thread: Option<std::thread::JoinHandle<()>>,
    },
}

impl AudioSinkHandle {
    fn signal_stop(&self) {
        match self {
            #[cfg(all(target_os = "linux", feature = "pipewire"))]
            Self::PipeWire { stop, quit_tx, .. } => {
                stop.store(true, Ordering::Release);
                let _ = quit_tx.send(());
            }
            #[cfg(target_os = "android")]
            Self::Android {
                stop_tx, shared, ..
            } => {
                let _ = stop_tx.send(());
                shared.wake_sink();
            }
            #[cfg(target_os = "ios")]
            Self::Cpal {
                stop_tx, shared, ..
            } => {
                let _ = stop_tx.send(());
                shared.wake_sink();
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            Self::Cpal {
                ctrl_tx, shared, ..
            } => {
                let _ = ctrl_tx.send(CpalControl::Stop);
                shared.wake_sink();
            }
            Self::Null { stop, shared, .. } => {
                stop.store(true, Ordering::Release);
                shared.wake_sink();
            }
        }
    }

    pub fn stop_and_take_consumer(mut self) -> Option<HeapCons<f32>> {
        self.signal_stop();
        match &mut self {
            #[cfg(all(target_os = "linux", feature = "pipewire"))]
            Self::PipeWire {
                cons_slot, thread, ..
            } => {
                if let Some(handle) = thread.take() {
                    let _ = handle.join();
                }
                cons_slot.lock().take()
            }
            #[cfg(target_os = "android")]
            Self::Android {
                cons_slot, thread, ..
            } => {
                if let Some(handle) = thread.take() {
                    let _ = handle.join();
                }
                cons_slot.lock().take()
            }
            #[cfg(target_os = "ios")]
            Self::Cpal {
                cons_slot, thread, ..
            } => {
                if let Some(handle) = thread.take() {
                    let _ = handle.join();
                }
                cons_slot.lock().take()
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            Self::Cpal {
                cons_slot, thread, ..
            } => {
                if let Some(handle) = thread.take() {
                    let _ = handle.join();
                }
                cons_slot.lock().take()
            }
            Self::Null {
                cons_slot, thread, ..
            } => {
                if let Some(handle) = thread.take() {
                    let _ = handle.join();
                }
                cons_slot.lock().take()
            }
        }
    }
}

impl Drop for AudioSinkHandle {
    fn drop(&mut self) {
        self.signal_stop();
    }
}

pub fn start_audio_sink(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> Result<AudioSinkHandle> {
    start_audio_sink_with_options(cons, shared, None, false)
}

pub fn start_audio_sink_with_options(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
    output_device: Option<&str>,
    headless: bool,
) -> Result<AudioSinkHandle> {
    try_start_audio_sink_with_options(cons, shared, output_device, headless)
        .map_err(|(err, _cons)| err)
}

pub(crate) fn try_start_audio_sink_with_options(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
    output_device: Option<&str>,
    headless: bool,
) -> std::result::Result<AudioSinkHandle, (anyhow::Error, HeapCons<f32>)> {
    if headless {
        return start_null_sink(cons, shared);
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if !is_default_device_selector(output_device) {
            return start_cpal_sink_for_device(cons, shared, output_device);
        }

        #[cfg(all(target_os = "linux", feature = "pipewire"))]
        {
            match start_pipewire_sink(cons, shared.clone()) {
                Ok(handle) => {
                    tracing::info!("Started native PipeWire audio sink (application.name = Noctune, 1024/48000)");
                    Ok(handle)
                }
                Err((err, returned_cons)) => {
                    tracing::warn!("PipeWire sink unavailable ({err:#}), falling back to cpal");
                    start_cpal_sink_for_device(returned_cons, shared, None)
                }
            }
        }

        #[cfg(not(all(target_os = "linux", feature = "pipewire")))]
        {
            start_cpal_sink_for_device(cons, shared, None)
        }
    }

    #[cfg(target_os = "android")]
    {
        let _ = output_device;
        android_output::start_android_sink(cons, shared)
    }

    #[cfg(target_os = "ios")]
    {
        let _ = output_device;
        ios_output::start_ios_sink(cons, shared)
    }
}

fn start_null_sink(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> std::result::Result<AudioSinkHandle, (anyhow::Error, HeapCons<f32>)> {
    const NULL_SINK_FRAMES: usize = 1024;
    const NULL_SINK_SAMPLES: usize = NULL_SINK_FRAMES * 2;
    const NULL_SINK_INTERVAL: std::time::Duration = std::time::Duration::from_nanos(21_333_333);

    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let cons_slot = Arc::new(Mutex::new(Some(cons)));
    let cons_thread = cons_slot.clone();
    let shared_thread = shared.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);

    let thread = match std::thread::Builder::new()
        .name("noctune-null-sink".into())
        .spawn(move || {
            let taken = cons_thread.lock().take();
            let mut cons_guard = taken.map(|c| ConsReturnGuard::new(c, cons_thread));
            let mut buf = vec![0.0f32; NULL_SINK_SAMPLES];
            let mut was_playing = false;

            shared_thread.stream_playing.store(true, Ordering::Release);
            let _ = ready_tx.send(Ok(()));

            let mut next_tick = std::time::Instant::now();
            loop {
                if stop_thread.load(Ordering::Acquire) {
                    break;
                }

                let is_playing = shared_thread.playing.load(Ordering::Acquire);
                let has_flush = shared_thread.flush_requested.load(Ordering::Acquire)
                    || shared_thread.skip_stale_samples.load(Ordering::Acquire) > 0;

                if is_playing || has_flush || was_playing {
                    if let Some(c) = cons_guard.as_mut().and_then(ConsReturnGuard::get_mut) {
                        render_audio_block(c, &shared_thread, &mut buf);
                        if !is_playing && was_playing {
                            // One extra silent pass completes DSP 8ms ramp + 2ms tail -> level_bits = 0.0
                            render_audio_block(c, &shared_thread, &mut buf);
                        }
                    }
                    was_playing = is_playing;
                }

                if is_playing {
                    let now = std::time::Instant::now();
                    if next_tick + NULL_SINK_INTERVAL <= now {
                        next_tick = now + NULL_SINK_INTERVAL;
                    } else {
                        next_tick += NULL_SINK_INTERVAL;
                    }
                    let wait_dur = next_tick.saturating_duration_since(now);
                    shared_thread.prepare_sink_wait();
                    if stop_thread.load(Ordering::Acquire) {
                        break;
                    }
                    if shared_thread.playing.load(Ordering::Acquire)
                        && !shared_thread.flush_requested.load(Ordering::Acquire)
                        && shared_thread.skip_stale_samples.load(Ordering::Acquire) == 0
                    {
                        shared_thread.wait_sink_if_not_signaled(Some(wait_dur));
                    }
                } else {
                    shared_thread.prepare_sink_wait();
                    if stop_thread.load(Ordering::Acquire) {
                        break;
                    }
                    if !shared_thread.playing.load(Ordering::Acquire)
                        && !shared_thread.flush_requested.load(Ordering::Acquire)
                        && shared_thread.skip_stale_samples.load(Ordering::Acquire) == 0
                    {
                        shared_thread.wait_sink_if_not_signaled(None);
                    }
                    next_tick = std::time::Instant::now();
                }
            }

            shared_thread.stream_playing.store(false, Ordering::Release);
            drop(cons_guard);
        }) {
        Ok(t) => t,
        Err(e) => {
            if let Some(c) = cons_slot.lock().take() {
                return Err((anyhow::anyhow!("spawn noctune-null-sink: {e}"), c));
            }
            unreachable!("consumer never moved before thread spawn");
        }
    };

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(AudioSinkHandle::Null {
            stop,
            shared,
            cons_slot,
            thread: Some(thread),
        }),
        Ok(Err(e)) => {
            stop.store(true, Ordering::Release);
            shared.wake_sink();
            let _ = thread.join();
            let recovered = cons_slot
                .lock()
                .take()
                .unwrap_or_else(|| ringbuf::HeapRb::<f32>::new(4).split().1);
            Err((e, recovered))
        }
        Err(e) => {
            stop.store(true, Ordering::Release);
            shared.wake_sink();
            let _ = thread.join();
            let recovered = cons_slot
                .lock()
                .take()
                .unwrap_or_else(|| ringbuf::HeapRb::<f32>::new(4).split().1);
            Err((anyhow::anyhow!("Null sink thread exited prematurely: {e}"), recovered))
        }
    }
}

#[cfg(all(target_os = "linux", feature = "pipewire"))]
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

            let mut cons_guard: Option<ConsReturnGuard> = None;
            let cons_for_cb = cons_thread.clone();
            let shared_cb = shared.clone();
            let stop_cb = stop_clone.clone();

            let _listener = match stream
                .add_local_listener_with_user_data(())
                .process(move |stream, _| {
                    if stop_cb.load(Ordering::Acquire) {
                        return;
                    }
                    if cons_guard.is_none()
                        && let Some(c) = cons_for_cb.lock().take()
                    {
                        cons_guard = Some(ConsReturnGuard::new(c, cons_for_cb.clone()));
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
                        let ptr = slice.as_mut_ptr().cast::<f32>();
                        if n_samples == 0 || !ptr.is_aligned() {
                            let chunk = data.chunk_mut();
                            *chunk.offset_mut() = 0;
                            *chunk.stride_mut() = 8;
                            *chunk.size_mut() = 0;
                            return;
                        }
                        // SAFETY: `n_samples > 0`, `ptr` is verified aligned for `f32`,
                        // and `n_samples * size_of::<f32>() == n_bytes <= slice.len()`.
                        let f32_slice: &mut [f32] =
                            unsafe { std::slice::from_raw_parts_mut(ptr, n_samples) };
                        if let Some(c) = cons_guard.as_mut().and_then(ConsReturnGuard::get_mut) {
                            render_audio_block(c, &shared_cb, f32_slice);
                        } else {
                            f32_slice.fill(0.0);
                        }
                        let chunk = data.chunk_mut();
                        *chunk.offset_mut() = 0;
                        *chunk.stride_mut() = 8;
                        *chunk.size_mut() = u32::try_from(n_bytes).unwrap_or(u32::MAX);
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
            drop(_listener);
            drop(stream);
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
            cons_slot,
            thread: Some(thread),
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

/// Choose a low-latency CPAL hardware buffer (~24 ms, e.g. 1024 frames @ 48 kHz) on Linux ALSA
/// so remote Connect Pause/Volume/Seek/Skip commands take audible effect in ~25–50 ms instead of
/// waiting 500–2000 ms for ALSA's default maximum DMA buffer to drain.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn select_low_latency_cpal_buffer_size(
    supported: &cpal::SupportedBufferSize,
    sample_rate: u32,
) -> cpal::BufferSize {
    if !cfg!(target_os = "linux") {
        return cpal::BufferSize::Default;
    }
    match *supported {
        cpal::SupportedBufferSize::Range { min, max } if max > 0 => {
            // Target ~24 ms (~1152 frames @ 48 kHz), rounded cleanly near 1024 frames.
            let target = ((u64::from(sample_rate.max(8_000)) * 24) / 1000)
                .clamp(256, 2048) as u32;
            let clamped = target.clamp(min, max);
            cpal::BufferSize::Fixed(clamped)
        }
        _ => cpal::BufferSize::Default,
    }
}

#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpalControl {
    Stop,
    DefaultDeviceChanged,
    StreamError,
}

#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
const CPAL_SWITCH_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(80);
#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
const CPAL_RETRY_INITIAL: std::time::Duration = std::time::Duration::from_millis(250);
#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
const CPAL_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoalesceOutcome {
    Stop,
    Rebuild { force: bool },
}

#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
fn should_rebuild_cpal_stream(
    has_explicit_selector: bool,
    stream_active: bool,
    force_rebuild: bool,
    active_device_id: Option<&str>,
    latest_default_id: Option<&str>,
) -> bool {
    if !stream_active || force_rebuild {
        return true;
    }
    if has_explicit_selector {
        return false;
    }
    !(latest_default_id.is_some() && latest_default_id == active_device_id)
}

#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
fn next_cpal_retry_backoff(prev: Option<std::time::Duration>) -> std::time::Duration {
    match prev {
        None => CPAL_RETRY_INITIAL,
        Some(d) => d.saturating_mul(2).min(CPAL_RETRY_MAX),
    }
}

#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
fn coalesce_cpal_events(
    first: CpalControl,
    rx: &std::sync::mpsc::Receiver<CpalControl>,
    debounce: std::time::Duration,
) -> CoalesceOutcome {
    if first == CpalControl::Stop {
        return CoalesceOutcome::Stop;
    }
    let mut force = matches!(first, CpalControl::StreamError);
    let deadline = std::time::Instant::now() + debounce;
    loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        match rx.recv_timeout(deadline - now) {
            Ok(CpalControl::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return CoalesceOutcome::Stop;
            }
            Ok(CpalControl::StreamError) => {
                force = true;
            }
            Ok(CpalControl::DefaultDeviceChanged) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
        }
    }
    CoalesceOutcome::Rebuild { force }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn current_cpal_default_device_id(
    host: &cpal::Host,
    #[cfg(target_os = "windows")] watcher: Option<&windows_device_watch::WindowsDeviceWatcher>,
) -> Option<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    #[cfg(target_os = "windows")]
    if let Some(id) = watcher
        .and_then(|w| w.default_output_endpoint_id())
        .or_else(windows_device_watch::query_default_output_endpoint_id)
    {
        return Some(id);
    }
    #[cfg(target_os = "macos")]
    if let Some(id) = macos_device_watch::default_output_device_id() {
        return Some(id);
    }
    host.default_output_device()
        .and_then(|d| d.description().ok().map(|desc| desc.name().to_owned()))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn open_cpal_stream(
    host: &cpal::Host,
    selector: Option<&str>,
    cons_thread: &Arc<Mutex<Option<HeapCons<f32>>>>,
    shared: &Arc<OutputShared>,
    ctrl_tx: &std::sync::mpsc::Sender<CpalControl>,
    active_stream_gen: &Arc<AtomicU64>,
) -> Result<(cpal::Stream, String, u32)> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let device = match selector {
        Some(sel) => resolve_cpal_device(host, sel)?,
        None => host
            .default_output_device()
            .ok_or_else(|| anyhow::anyhow!("No default audio output device found"))?,
    };
    let device_name = device
        .description()
        .map(|d| d.name().to_owned())
        .unwrap_or_else(|_| "unknown".to_string());

    let (mut config, out_channels) = match device.supported_output_configs() {
        Ok(ranges) => {
            let all_ranges: Vec<_> = ranges.collect();
            let best_48k = all_ranges.iter().find(|r| {
                r.channels() == 2
                    && r.min_sample_rate() <= OUTPUT_SAMPLE_RATE
                    && r.max_sample_rate() >= OUTPUT_SAMPLE_RATE
            });
            if let Some(range) = best_48k {
                let buffer_size =
                    select_low_latency_cpal_buffer_size(range.buffer_size(), OUTPUT_SAMPLE_RATE);
                (
                    cpal::StreamConfig {
                        channels: 2,
                        sample_rate: OUTPUT_SAMPLE_RATE,
                        buffer_size,
                    },
                    2usize,
                )
            } else if let Ok(def) = device.default_output_config() {
                let mut cfg = def.config();
                cfg.buffer_size =
                    select_low_latency_cpal_buffer_size(def.buffer_size(), cfg.sample_rate);
                let ch = cfg.channels.max(1) as usize;
                (cfg, ch)
            } else {
                (
                    cpal::StreamConfig {
                        channels: 2,
                        sample_rate: OUTPUT_SAMPLE_RATE,
                        buffer_size: cpal::BufferSize::Default,
                    },
                    2usize,
                )
            }
        }
        Err(_) => (
            cpal::StreamConfig {
                channels: 2,
                sample_rate: OUTPUT_SAMPLE_RATE,
                buffer_size: cpal::BufferSize::Default,
            },
            2usize,
        ),
    };

    let my_gen = active_stream_gen.fetch_add(1, Ordering::AcqRel) + 1;
    let try_open = |cfg: &cpal::StreamConfig| -> Result<cpal::Stream> {
        let mut output = cpal_output::CpalOutput::new(cfg.sample_rate, out_channels)?;
        let taken = cons_thread.lock().take();
        let mut cons_guard = taken.map(|c| ConsReturnGuard::new(c, cons_thread.clone()));
        let sh = shared.clone();
        let err_tx = ctrl_tx.clone();
        let err_gen = active_stream_gen.clone();
        // Zero locks, zero allocations, zero syscalls inside the CPAL real-time audio callback.
        // If `build_output_stream` fails, the closure drops and `ConsReturnGuard` returns `cons`.
        device
            .build_output_stream(
                *cfg,
                move |data: &mut [f32], _| {
                    if let Some(c) = cons_guard.as_mut().and_then(ConsReturnGuard::get_mut) {
                        output.render(c, &sh, data);
                    } else {
                        data.fill(0.0);
                    }
                },
                move |err| {
                    if err_gen.load(Ordering::Acquire) == my_gen {
                        tracing::warn!("cpal audio output error ({err}); scheduling stream rebuild");
                        let _ = err_tx.send(CpalControl::StreamError);
                    } else {
                        tracing::debug!("ignoring stale cpal error from retired stream: {err}");
                    }
                },
                None,
            )
            .map_err(Into::into)
    };

    let stream = match try_open(&config) {
        Ok(s) => s,
        Err(first_err) if !matches!(config.buffer_size, cpal::BufferSize::Default) => {
            tracing::debug!(
                error = %first_err,
                requested = ?config.buffer_size,
                "Low-latency CPAL buffer rejected; retrying with BufferSize::Default"
            );
            config.buffer_size = cpal::BufferSize::Default;
            try_open(&config)?
        }
        Err(e) => return Err(e),
    };
    stream.play()?;
    Ok((stream, device_name, config.sample_rate))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn start_cpal_sink_for_device(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
    device_selector: Option<&str>,
) -> std::result::Result<AudioSinkHandle, (anyhow::Error, HeapCons<f32>)> {
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
    let (ctrl_tx, ctrl_rx) = std::sync::mpsc::channel::<CpalControl>();
    let ctrl_tx_thread = ctrl_tx.clone();
    let shared_handle = shared.clone();
    let cons_slot = Arc::new(Mutex::new(Some(cons)));
    let cons_thread = cons_slot.clone();
    let selector_owned = device_selector.map(str::to_string);

    let thread = match std::thread::Builder::new()
        .name("noctune-cpal".into())
        .spawn(move || {
            #[cfg(target_os = "windows")]
            windows_device_watch::ensure_process_mta_for_cpal();
            #[cfg(target_os = "windows")]
            let _com_guard = windows_device_watch::ComMtaGuard::new();

            let host = cpal::default_host();
            let has_explicit_selector = selector_owned.is_some();

            #[cfg(target_os = "windows")]
            let watcher = if !has_explicit_selector {
                windows_device_watch::WindowsDeviceWatcher::start(ctrl_tx_thread.clone())
                    .map_err(|e| tracing::warn!("Windows audio device watcher unavailable: {e:#}"))
                    .ok()
            } else {
                None
            };
            #[cfg(target_os = "macos")]
            let watcher = if !has_explicit_selector {
                macos_device_watch::MacosDeviceWatcher::start(ctrl_tx_thread.clone())
                    .map_err(|e| tracing::warn!("macOS audio device watcher unavailable: {e:#}"))
                    .ok()
            } else {
                None
            };

            let active_stream_gen = Arc::new(AtomicU64::new(0));

            let (initial_stream, initial_name, initial_rate) = match open_cpal_stream(
                &host,
                selector_owned.as_deref(),
                &cons_thread,
                &shared,
                &ctrl_tx_thread,
                &active_stream_gen,
            ) {
                Ok(opened) => opened,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    #[cfg(any(target_os = "windows", target_os = "macos"))]
                    drop(watcher);
                    return;
                }
            };

            let mut active_device_id = current_cpal_default_device_id(
                &host,
                #[cfg(target_os = "windows")]
                watcher.as_ref(),
            );
            let mut stream_slot: Option<cpal::Stream> = Some(initial_stream);
            shared.stream_playing.store(true, Ordering::Release);
            tracing::debug!("Started CPAL audio output on '{initial_name}' ({initial_rate} Hz)");
            let _ = ready_tx.send(Ok(()));

            let mut retry_delay: Option<std::time::Duration> = None;
            loop {
                let first_ev = match retry_delay {
                    None => match ctrl_rx.recv() {
                        Ok(ev) => ev,
                        Err(_) => break,
                    },
                    Some(delay) => match ctrl_rx.recv_timeout(delay) {
                        Ok(ev) => ev,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            CpalControl::DefaultDeviceChanged
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    },
                };

                let force = match coalesce_cpal_events(first_ev, &ctrl_rx, CPAL_SWITCH_DEBOUNCE) {
                    CoalesceOutcome::Stop => break,
                    CoalesceOutcome::Rebuild { force } => force,
                };

                let latest_default_id = if !has_explicit_selector {
                    current_cpal_default_device_id(
                        &host,
                        #[cfg(target_os = "windows")]
                        watcher.as_ref(),
                    )
                } else {
                    None
                };

                if !should_rebuild_cpal_stream(
                    has_explicit_selector,
                    stream_slot.is_some(),
                    force,
                    active_device_id.as_deref(),
                    latest_default_id.as_deref(),
                ) {
                    continue;
                }

                // Retire old stream before opening the new one so `ConsReturnGuard` returns `cons`.
                active_stream_gen.fetch_add(1, Ordering::AcqRel);
                shared.stream_playing.store(false, Ordering::Release);
                drop(stream_slot.take());

                match open_cpal_stream(
                    &host,
                    selector_owned.as_deref(),
                    &cons_thread,
                    &shared,
                    &ctrl_tx_thread,
                    &active_stream_gen,
                ) {
                    Ok((new_stream, dev_name, rate)) => {
                        stream_slot = Some(new_stream);
                        active_device_id = if !has_explicit_selector {
                            current_cpal_default_device_id(
                                &host,
                                #[cfg(target_os = "windows")]
                                watcher.as_ref(),
                            )
                        } else {
                            None
                        };
                        shared.stream_playing.store(true, Ordering::Release);
                        retry_delay = None;
                        tracing::info!(
                            "Switched CPAL audio output to '{dev_name}' ({rate} Hz)"
                        );
                    }
                    Err(e) => {
                        active_device_id = None;
                        let next_delay = next_cpal_retry_backoff(retry_delay);
                        retry_delay = Some(next_delay);
                        tracing::warn!(
                            "CPAL audio output rebuild failed ({e:#}); retrying in {next_delay:?}"
                        );
                    }
                }
            }

            active_stream_gen.fetch_add(1, Ordering::AcqRel);
            shared.stream_playing.store(false, Ordering::Release);
            drop(stream_slot);
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            drop(watcher);
            // `_com_guard` drops last on Windows.
        }) {
        Ok(t) => t,
        Err(e) => {
            if let Some(c) = cons_slot.lock().take() {
                return Err((anyhow::anyhow!("spawn noctune-cpal: {e}"), c));
            }
            unreachable!("consumer never moved before thread spawn");
        }
    };

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(AudioSinkHandle::Cpal {
            ctrl_tx,
            shared: shared_handle,
            cons_slot,
            thread: Some(thread),
        }),
        Ok(Err(e)) => {
            let _ = ctrl_tx.send(CpalControl::Stop);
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
            Err((anyhow::anyhow!("CPAL thread exited prematurely: {e}"), recovered))
        }
    }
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
        shared.set_spectrum_enabled(true);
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

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn spectrum_analyzer_is_lazy_and_drops_when_disabled() {
        let shared = OutputShared::new(1.0);
        // Starts disabled and unallocated; RT callback never allocates.
        assert!(!shared.is_spectrum_enabled());
        assert!(shared.spectrum_analyzer.lock().is_none());
        let tone: Vec<f32> = (0..4096)
            .flat_map(|n| {
                let s = 0.5 * (2.0 * PI * 440.0 * n as f32 / OUTPUT_SAMPLE_RATE as f32).sin();
                [s, s]
            })
            .collect();
        shared.update_spectrum(&tone);
        assert!(shared.spectrum_analyzer.lock().is_none());
        assert_eq!(shared.spectrum(), [0.0; SPECTRUM_BANDS]);

        // Enabling pre-allocates on the caller thread BEFORE RT callback runs.
        shared.set_spectrum_enabled(true);
        assert!(shared.is_spectrum_enabled());
        assert!(shared.spectrum_analyzer.lock().is_some());
        shared.update_spectrum(&tone);
        assert!(shared.spectrum().iter().any(|&v| v > 0.05));

        // Disabling immediately drops & zeroes.
        shared.set_spectrum_enabled(false);
        assert!(!shared.is_spectrum_enabled());
        assert!(shared.spectrum_analyzer.lock().is_none());
        assert_eq!(shared.spectrum(), [0.0; SPECTRUM_BANDS]);
    }

    #[test]
    fn list_output_devices_returns_without_panicking() {
        let res = super::list_output_devices();
        assert!(res.is_ok(), "list_output_devices failed: {res:?}");
    }

    #[test]
    fn default_selector_recognizes_none_and_default_only() {
        assert!(super::is_default_device_selector(None));
        assert!(super::is_default_device_selector(Some("default")));
        assert!(super::is_default_device_selector(Some("  DeFaUlT  ")));
        assert!(!super::is_default_device_selector(Some("")));
        assert!(!super::is_default_device_selector(Some("   ")));
        assert!(!super::is_default_device_selector(Some("USB DAC")));
    }

    #[test]
    fn select_output_device_by_name_is_deterministic_and_reports_errors() {
        let make_list = || {
            vec![
                ("Built-in Audio Analog Stereo".to_string(), 1usize),
                ("USB Audio".to_string(), 2usize),
                ("USB Audio Pro".to_string(), 3usize),
                ("Динамики (Realtek)".to_string(), 4usize),
            ]
        };

        // 1. Exact match beats substring/prefix collision
        assert_eq!(
            super::select_output_device_by_name(make_list(), "USB Audio").unwrap(),
            2
        );
        // 2. Case-insensitive exact match (ASCII & Cyrillic) beats prefix/substring matches
        assert_eq!(
            super::select_output_device_by_name(make_list(), "usb audio").unwrap(),
            2
        );
        assert_eq!(
            super::select_output_device_by_name(make_list(), "usb audio pro").unwrap(),
            3
        );
        assert_eq!(
            super::select_output_device_by_name(make_list(), "динамики (realtek)").unwrap(),
            4
        );
        // 3. Unique case-insensitive substring match
        assert_eq!(
            super::select_output_device_by_name(make_list(), "analog stereo").unwrap(),
            1
        );
        // Ambiguous substring match lists candidates
        let amb = super::select_output_device_by_name(make_list(), "usb").unwrap_err();
        let amb_msg = amb.to_string();
        assert!(amb_msg.contains("ambiguous"), "unexpected error: {amb_msg}");
        assert!(amb_msg.contains("USB Audio") && amb_msg.contains("USB Audio Pro"));

        // Missing & empty selectors fail with clear "not found" error
        let missing = super::select_output_device_by_name(make_list(), "NoSuchDevice").unwrap_err();
        assert_eq!(
            missing.to_string(),
            "Audio output device 'NoSuchDevice' not found"
        );
        let empty = super::select_output_device_by_name(make_list(), "   ").unwrap_err();
        assert_eq!(empty.to_string(), "Audio output device '   ' not found");
    }

    #[test]
    fn null_sink_consumes_samples_updates_telemetry_and_recovers_consumer() {
        use ringbuf::traits::{Producer, Split};
        use ringbuf::HeapRb;
        use std::sync::atomic::Ordering;
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        let rb = HeapRb::<f32>::new(48_000 * 2);
        let (mut prod, cons) = rb.split();
        let shared = Arc::new(OutputShared::new(1.0));

        // Push 0.5s of 440 Hz stereo audio
        let mut pcm = Vec::with_capacity(24_000 * 2);
        for n in 0..24_000 {
            let s = 0.4 * (2.0 * PI * 440.0 * n as f32 / OUTPUT_SAMPLE_RATE as f32).sin();
            pcm.push(s);
            pcm.push(s);
        }
        assert_eq!(prod.push_slice(&pcm), pcm.len());

        let handle = super::start_audio_sink_with_options(cons, shared.clone(), None, true)
            .expect("headless null sink should start");
        assert!(shared.stream_playing.load(Ordering::Acquire));

        shared.playing.store(true, Ordering::Release);
        shared.wake_sink();

        let deadline = Instant::now() + Duration::from_secs(2);
        while shared.played_frames.load(Ordering::Acquire) < 2048 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            shared.played_frames.load(Ordering::Acquire) >= 2048,
            "null sink should advance played_frames"
        );
        let level = f32::from_bits(shared.level_bits.load(Ordering::Relaxed));
        assert!(level > 0.05, "expected non-zero signal level, got {level}");

        // Pause and verify flush_requested clears promptly on wake_sink
        shared.playing.store(false, Ordering::Release);
        shared.flush_requested.store(true, Ordering::Release);
        shared.wake_sink();

        let flush_deadline = Instant::now() + Duration::from_secs(1);
        while shared.flush_requested.load(Ordering::Acquire) && Instant::now() < flush_deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!shared.flush_requested.load(Ordering::Acquire));

        let recovered = handle.stop_and_take_consumer();
        assert!(
            recovered.is_some(),
            "stop_and_take_consumer must return HeapCons<f32>"
        );
        assert!(!shared.stream_playing.load(Ordering::Acquire));
    }

    #[test]
    fn cpal_should_rebuild_matrix() {
        use super::should_rebuild_cpal_stream;

        // Default device changed -> rebuild
        assert!(should_rebuild_cpal_stream(
            false,
            true,
            false,
            Some("dev-a"),
            Some("dev-b")
        ));
        // Duplicate same-ID notification (e.g. eConsole + eMultimedia burst) -> skip
        assert!(!should_rebuild_cpal_stream(
            false,
            true,
            false,
            Some("dev-a"),
            Some("dev-a")
        ));
        // Stream error even with same default device ID -> rebuild
        assert!(should_rebuild_cpal_stream(
            false,
            true,
            true,
            Some("dev-a"),
            Some("dev-a")
        ));
        // Missing/inactive stream -> rebuild
        assert!(should_rebuild_cpal_stream(
            false,
            false,
            false,
            Some("dev-a"),
            Some("dev-a")
        ));
        // Unknown latest default ID -> rebuild defensively
        assert!(should_rebuild_cpal_stream(
            false,
            true,
            false,
            Some("dev-a"),
            None
        ));
        // Explicit selector ignores default-device change, honors StreamError and inactive stream
        assert!(!should_rebuild_cpal_stream(
            true,
            true,
            false,
            Some("dev-a"),
            Some("dev-b")
        ));
        assert!(should_rebuild_cpal_stream(
            true,
            true,
            true,
            Some("dev-a"),
            Some("dev-a")
        ));
        assert!(should_rebuild_cpal_stream(
            true,
            false,
            false,
            Some("dev-a"),
            Some("dev-b")
        ));
    }

    #[test]
    fn cpal_retry_backoff_doubles_and_caps_at_2s() {
        use super::next_cpal_retry_backoff;
        use std::time::Duration;

        let d1 = next_cpal_retry_backoff(None);
        let d2 = next_cpal_retry_backoff(Some(d1));
        let d3 = next_cpal_retry_backoff(Some(d2));
        let d4 = next_cpal_retry_backoff(Some(d3));
        let d5 = next_cpal_retry_backoff(Some(d4));
        assert_eq!(d1, Duration::from_millis(250));
        assert_eq!(d2, Duration::from_millis(500));
        assert_eq!(d3, Duration::from_millis(1000));
        assert_eq!(d4, Duration::from_millis(2000));
        assert_eq!(d5, Duration::from_millis(2000));
    }

    #[test]
    fn cpal_coalesce_events_merges_bursts_upgrades_force_and_stops_immediately() {
        use super::{coalesce_cpal_events, CoalesceOutcome, CpalControl};
        use std::time::{Duration, Instant};

        let debounce = Duration::from_millis(80);

        // Multiple DefaultDeviceChanged coalesce into one non-forced Rebuild
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(CpalControl::DefaultDeviceChanged).unwrap();
        tx.send(CpalControl::DefaultDeviceChanged).unwrap();
        assert_eq!(
            coalesce_cpal_events(CpalControl::DefaultDeviceChanged, &rx, debounce),
            CoalesceOutcome::Rebuild { force: false }
        );

        // DefaultDeviceChanged followed by StreamError upgrades to force=true
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(CpalControl::StreamError).unwrap();
        assert_eq!(
            coalesce_cpal_events(CpalControl::DefaultDeviceChanged, &rx, debounce),
            CoalesceOutcome::Rebuild { force: true }
        );

        // Stop during debounce exits immediately without waiting full 80 ms
        let (tx, rx) = std::sync::mpsc::channel();
        let start = Instant::now();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(5));
            let _ = tx.send(CpalControl::Stop);
        });
        assert_eq!(
            coalesce_cpal_events(CpalControl::DefaultDeviceChanged, &rx, debounce),
            CoalesceOutcome::Stop
        );
        assert!(
            start.elapsed() < Duration::from_millis(45),
            "expected prompt stop during debounce, took {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn cons_return_guard_returns_consumer_across_simulated_reopen() {
        use super::ConsReturnGuard;
        use parking_lot::Mutex;
        use ringbuf::traits::Split;
        use std::sync::Arc;

        let (_prod, cons) = ringbuf::HeapRb::<f32>::new(16).split();
        let slot = Arc::new(Mutex::new(Some(cons)));

        // Simulate two consecutive open -> drop cycles
        for _ in 0..2 {
            let taken = slot.lock().take();
            assert!(taken.is_some());
            let guard = taken.map(|c| ConsReturnGuard::new(c, slot.clone()));
            assert!(slot.lock().is_none());
            drop(guard);
            assert!(slot.lock().is_some());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cpal_low_latency_buffer_size_clamps_to_device_range() {
        use super::select_low_latency_cpal_buffer_size;
        assert_eq!(
            select_low_latency_cpal_buffer_size(
                &cpal::SupportedBufferSize::Range {
                    min: 128,
                    max: 65536
                },
                48_000
            ),
            cpal::BufferSize::Fixed(1152)
        );
        assert_eq!(
            select_low_latency_cpal_buffer_size(
                &cpal::SupportedBufferSize::Range {
                    min: 2048,
                    max: 8192
                },
                48_000
            ),
            cpal::BufferSize::Fixed(2048)
        );
        assert_eq!(
            select_low_latency_cpal_buffer_size(&cpal::SupportedBufferSize::Unknown, 48_000),
            cpal::BufferSize::Default
        );
    }

    #[test]
    fn ios_audio_session_keepalive_stays_active_during_track_transitions() {
        use super::{should_keep_ios_audio_session, OutputShared};
        use std::sync::atomic::Ordering;

        assert!(!should_keep_ios_audio_session(false, false));
        assert!(should_keep_ios_audio_session(true, false));
        assert!(should_keep_ios_audio_session(false, true));
        assert!(should_keep_ios_audio_session(true, true));

        let shared = OutputShared::new(1.0);
        assert!(!shared.should_keep_audio_session_active());
        shared.keep_session_alive.store(true, Ordering::Release);
        assert!(shared.should_keep_audio_session_active());
        shared.keep_session_alive.store(false, Ordering::Release);
        shared.playing.store(true, Ordering::Release);
        assert!(shared.should_keep_audio_session_active());
        shared.playing.store(false, Ordering::Release);
        assert!(!shared.should_keep_audio_session_active());
    }
}
