use serde::{Deserialize, Serialize};

use crate::dsp::{scale_to_unit_f64, unit_f64_to_i32};

const MAX_CHANNELS: usize = 8;
const NOISE_GATE_LUFS: f64 = -55.0;
const SILENCE_DECAY_HOLD_SEC: f64 = 1.5;
const SILENCE_RETURN_TAU_SEC: f64 = 2.0;
const LOOKAHEAD_MS: f64 = 2.0;
const LIMITER_RELEASE_MS: f64 = 65.0;
const MIN_ENERGY: f64 = 1e-12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LoudnessEqMode {
    #[default]
    Off,
    Standard,
    Gaming,
    Night,
}

#[derive(Debug, Clone, Copy)]
struct LoudnessProfile {
    target_lufs: f64,
    max_boost_db: f64,
    max_cut_db: f64,
    agc_attack_ms: f64,
    agc_release_ms: f64,
    ceiling_dbfs: f64,
    short_term_weight: f64,
}

impl LoudnessEqMode {
    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Standard,
            2 => Self::Gaming,
            3 => Self::Night,
            _ => Self::Off,
        }
    }

    pub fn to_index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Standard => 1,
            Self::Gaming => 2,
            Self::Night => 3,
        }
    }

    fn profile(self) -> Option<LoudnessProfile> {
        match self {
            Self::Off => None,
            Self::Standard => Some(LoudnessProfile {
                target_lufs: -16.0,
                max_boost_db: 12.0,
                max_cut_db: -18.0,
                agc_attack_ms: 180.0,
                agc_release_ms: 450.0,
                ceiling_dbfs: -1.0,
                short_term_weight: 0.45,
            }),
            Self::Gaming => Some(LoudnessProfile {
                target_lufs: -16.0,
                max_boost_db: 14.0,
                max_cut_db: -20.0,
                agc_attack_ms: 75.0,
                agc_release_ms: 140.0,
                ceiling_dbfs: -1.0,
                short_term_weight: 0.2,
            }),
            Self::Night => Some(LoudnessProfile {
                target_lufs: -20.0,
                max_boost_db: 10.0,
                max_cut_db: -24.0,
                agc_attack_ms: 120.0,
                agc_release_ms: 550.0,
                ceiling_dbfs: -3.0,
                short_term_weight: 0.35,
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct BiquadState {
    z1: f64,
    z2: f64,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, x: f64, c: &BiquadCoeffs) -> f64 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

fn design_k_pre_shelf(sample_rate: f64) -> BiquadCoeffs {
    let f0 = 1681.974_450_955_533;
    let g_db = 3.999_843_853_973_347;
    let q = 0.707_175_236_955_419_6;
    let k = (std::f64::consts::PI * f0 / sample_rate).tan();
    let vh = 10.0_f64.powf(g_db / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    BiquadCoeffs {
        b0: (vh + vb * k / q + k * k) / a0,
        b1: 2.0 * (k * k - vh) / a0,
        b2: (vh - vb * k / q + k * k) / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
    }
}

fn design_k_rlb_highpass(sample_rate: f64) -> BiquadCoeffs {
    let f0 = 38.135_470_876_024_44;
    let q = 0.500_327_037_323_877_3;
    let k = (std::f64::consts::PI * f0 / sample_rate).tan();
    let a0 = 1.0 + k / q + k * k;
    BiquadCoeffs {
        b0: 1.0 / a0,
        b1: -2.0 / a0,
        b2: 1.0 / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
    }
}

#[inline]
fn alpha_from_ms(sample_rate: f64, tau_ms: f64) -> f64 {
    1.0 - (-1.0 / (sample_rate * (tau_ms.max(0.5) / 1000.0))).exp()
}

#[inline]
fn db_to_lin_f64(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

pub struct SystemLoudnessEqualizer {
    mode: LoudnessEqMode,
    sample_rate_hz: u32,
    channels: usize,
    pre_coeffs: BiquadCoeffs,
    rlb_coeffs: BiquadCoeffs,
    pre_state: [BiquadState; MAX_CHANNELS],
    rlb_state: [BiquadState; MAX_CHANNELS],
    momentary_energy: f64,
    short_term_energy: f64,
    agc_gain_db: f64,
    silent_frames: usize,
    lookahead_frames: usize,
    delay_buf: Box<[f64]>,
    peak_ring: Box<[f64]>,
    ring_pos: usize,
    limiter_gain: f64,
}

impl SystemLoudnessEqualizer {
    pub fn new(sample_rate_hz: u32, channels: usize, mode: LoudnessEqMode) -> Self {
        let rate = sample_rate_hz.max(8_000);
        let ch = channels.clamp(1, MAX_CHANNELS);
        let lookahead_frames = ((f64::from(rate) * LOOKAHEAD_MS / 1000.0).round() as usize)
            .clamp(16, 1024);
        Self {
            mode,
            sample_rate_hz: rate,
            channels: ch,
            pre_coeffs: design_k_pre_shelf(f64::from(rate)),
            rlb_coeffs: design_k_rlb_highpass(f64::from(rate)),
            pre_state: [BiquadState::default(); MAX_CHANNELS],
            rlb_state: [BiquadState::default(); MAX_CHANNELS],
            momentary_energy: 0.0,
            short_term_energy: 0.0,
            agc_gain_db: 0.0,
            silent_frames: 0,
            lookahead_frames,
            delay_buf: vec![0.0; lookahead_frames * ch].into_boxed_slice(),
            peak_ring: vec![0.0; lookahead_frames].into_boxed_slice(),
            ring_pos: 0,
            limiter_gain: 1.0,
        }
    }

    pub fn mode(&self) -> LoudnessEqMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: LoudnessEqMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.reset();
    }

    pub fn reconfigure(&mut self, sample_rate_hz: u32, channels: usize) {
        let rate = sample_rate_hz.max(8_000);
        let ch = channels.clamp(1, MAX_CHANNELS);
        if self.sample_rate_hz == rate && self.channels == ch {
            return;
        }
        *self = Self::new(rate, ch, self.mode);
    }

    pub fn reset(&mut self) {
        for s in &mut self.pre_state {
            s.reset();
        }
        for s in &mut self.rlb_state {
            s.reset();
        }
        self.momentary_energy = 0.0;
        self.short_term_energy = 0.0;
        self.agc_gain_db = 0.0;
        self.silent_frames = 0;
        self.delay_buf.fill(0.0);
        self.peak_ring.fill(0.0);
        self.ring_pos = 0;
        self.limiter_gain = 1.0;
    }

    pub fn current_agc_gain_db(&self) -> f64 {
        self.agc_gain_db
    }

    pub fn process_in_place(&mut self, interleaved: &mut [i32]) {
        let Some(profile) = self.mode.profile() else {
            return;
        };
        let ch = self.channels;
        let frames = interleaved.len() / ch;
        if frames == 0 {
            return;
        }

        let sr = f64::from(self.sample_rate_hz);
        let alpha_mom = alpha_from_ms(sr, 400.0);
        let alpha_short = alpha_from_ms(sr, 1500.0);
        let alpha_agc_atk = alpha_from_ms(sr, profile.agc_attack_ms);
        let alpha_agc_rel = alpha_from_ms(sr, profile.agc_release_ms);
        let alpha_lim_atk = alpha_from_ms(sr, LOOKAHEAD_MS * 0.5);
        let alpha_lim_rel = alpha_from_ms(sr, LIMITER_RELEASE_MS);
        let alpha_silence_ret = alpha_from_ms(sr, SILENCE_RETURN_TAU_SEC * 1000.0);
        let silence_hold_frames = (sr * SILENCE_DECAY_HOLD_SEC) as usize;
        let ceiling = db_to_lin_f64(profile.ceiling_dbfs);

        for frame in 0..frames {
            let base = frame * ch;
            let mut k_energy_sum = 0.0;
            let mut raw_peak = 0.0_f64;

            for c in 0..ch {
                let x = scale_to_unit_f64(interleaved[base + c]);
                raw_peak = raw_peak.max(x.abs());
                let pre = self.pre_state[c].process(x, &self.pre_coeffs);
                let rlb = self.rlb_state[c].process(pre, &self.rlb_coeffs);
                k_energy_sum += rlb * rlb;
            }

            let mean_sq = k_energy_sum / (ch as f64);
            self.momentary_energy += (mean_sq - self.momentary_energy) * alpha_mom;
            self.short_term_energy += (mean_sq - self.short_term_energy) * alpha_short;

            let mom_lufs = -0.691 + 10.0 * self.momentary_energy.max(MIN_ENERGY).log10();
            let short_lufs = -0.691 + 10.0 * self.short_term_energy.max(MIN_ENERGY).log10();

            if mom_lufs > NOISE_GATE_LUFS {
                self.silent_frames = 0;
                let blended = short_lufs * profile.short_term_weight
                    + mom_lufs * (1.0 - profile.short_term_weight);
                let desired_db = (profile.target_lufs - blended)
                    .clamp(profile.max_cut_db, profile.max_boost_db);
                let alpha = if desired_db < self.agc_gain_db {
                    alpha_agc_atk
                } else {
                    alpha_agc_rel
                };
                self.agc_gain_db += (desired_db - self.agc_gain_db) * alpha;
            } else {
                self.silent_frames = self.silent_frames.saturating_add(1);
                if self.silent_frames > silence_hold_frames && self.agc_gain_db > 0.0 {
                    self.agc_gain_db += (0.0 - self.agc_gain_db) * alpha_silence_ret;
                }
            }

            let agc_lin = db_to_lin_f64(self.agc_gain_db);
            self.peak_ring[self.ring_pos] = raw_peak;

            let mut window_peak = 0.0_f64;
            for &p in self.peak_ring.iter() {
                if p > window_peak {
                    window_peak = p;
                }
            }

            let predicted = window_peak * agc_lin;
            let target_lim = if predicted > ceiling {
                ceiling / predicted
            } else {
                1.0
            };
            let lim_alpha = if target_lim < self.limiter_gain {
                alpha_lim_atk
            } else {
                alpha_lim_rel
            };
            self.limiter_gain += (target_lim - self.limiter_gain) * lim_alpha;

            let total_gain = agc_lin * self.limiter_gain;
            let delay_base = self.ring_pos * ch;
            for c in 0..ch {
                let delayed = self.delay_buf[delay_base + c];
                self.delay_buf[delay_base + c] = scale_to_unit_f64(interleaved[base + c]);
                let out = (delayed * total_gain).clamp(-ceiling, ceiling);
                interleaved[base + c] = unit_f64_to_i32(out);
            }

            self.ring_pos += 1;
            if self.ring_pos >= self.lookahead_frames {
                self.ring_pos = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_sine_stereo(rate: u32, secs: f64, amp: f64, freq_hz: f64) -> Vec<i32> {
        let frames = (f64::from(rate) * secs) as usize;
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f64 / f64::from(rate);
            let s = (2.0 * std::f64::consts::PI * freq_hz * t).sin() * amp;
            let v = unit_f64_to_i32(s);
            out.push(v);
            out.push(v);
        }
        out
    }

    fn rms_dbfs(samples: &[i32]) -> f64 {
        let sum_sq: f64 = samples
            .iter()
            .map(|&s| {
                let x = scale_to_unit_f64(s);
                x * x
            })
            .sum();
        let mean = (sum_sq / samples.len().max(1) as f64).max(MIN_ENERGY);
        10.0 * mean.log10()
    }

    #[test]
    fn off_mode_is_bit_exact_passthrough() {
        let mut eq = SystemLoudnessEqualizer::new(48_000, 2, LoudnessEqMode::Off);
        let original = make_sine_stereo(48_000, 0.2, 0.25, 1000.0);
        let mut buf = original.clone();
        eq.process_in_place(&mut buf);
        assert_eq!(buf, original);
    }

    #[test]
    fn quiet_signal_is_boosted_toward_target_loudness() {
        let mut eq = SystemLoudnessEqualizer::new(48_000, 2, LoudnessEqMode::Standard);
        let mut buf = make_sine_stereo(48_000, 2.0, 0.03, 1000.0);
        let before_db = rms_dbfs(&buf[buf.len() / 2..]);
        eq.process_in_place(&mut buf);
        let after_db = rms_dbfs(&buf[buf.len() / 2..]);
        assert!(
            after_db > before_db + 6.0,
            "expected boost: before={before_db:.2} dB, after={after_db:.2} dB"
        );
        assert!(eq.current_agc_gain_db() <= 12.1);
    }

    #[test]
    fn noise_gate_prevents_boosting_silence_floor() {
        let mut eq = SystemLoudnessEqualizer::new(48_000, 2, LoudnessEqMode::Standard);
        let mut buf = make_sine_stereo(48_000, 1.0, 0.0002, 1000.0);
        eq.process_in_place(&mut buf);
        assert!(
            eq.current_agc_gain_db().abs() < 0.1,
            "silence floor must not be boosted, got {:.2} dB",
            eq.current_agc_gain_db()
        );
    }

    #[test]
    fn lookahead_limiter_clamps_sudden_transient_below_ceiling() {
        let mut eq = SystemLoudnessEqualizer::new(48_000, 2, LoudnessEqMode::Night);
        let mut buf = make_sine_stereo(48_000, 1.0, 0.04, 1000.0);
        let loud = make_sine_stereo(48_000, 0.2, 0.98, 1000.0);
        buf.extend_from_slice(&loud);
        eq.process_in_place(&mut buf);
        let ceiling_lin = db_to_lin_f64(-3.0) + 0.01;
        let max_out = buf
            .iter()
            .map(|&s| scale_to_unit_f64(s).abs())
            .fold(0.0_f64, f64::max);
        assert!(
            max_out <= ceiling_lin,
            "transient exceeded ceiling: max={max_out:.4}, ceiling={ceiling_lin:.4}"
        );
    }
}
