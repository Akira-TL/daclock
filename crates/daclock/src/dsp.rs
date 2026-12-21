use daclock_ipc::GainConfig;
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

const SOFT_LIMIT_KNEE: f64 = 0.85;
const FULL_SCALE_I32: f64 = 2_147_483_647.0;
const DUCKING_ATTACK_STEP: f64 = 0.25;
const DUCKING_RELEASE_STEP: f64 = 0.05;

pub fn db_to_linear(db: f32) -> f64 {
    10.0_f64.powf(f64::from(db) / 20.0)
}

pub fn soft_limit(sample: f64) -> f64 {
    let abs = sample.abs();
    if abs <= SOFT_LIMIT_KNEE {
        return sample;
    }
    let headroom = 1.0 - SOFT_LIMIT_KNEE;
    let compressed = SOFT_LIMIT_KNEE + headroom * ((abs - SOFT_LIMIT_KNEE) / headroom).tanh();
    compressed.copysign(sample)
}

pub fn scale_to_unit_f64(sample: i32) -> f64 {
    (f64::from(sample) / FULL_SCALE_I32).clamp(-1.0, 1.0)
}

pub fn unit_f64_to_i32(sample: f64) -> i32 {
    let clamped = sample.clamp(-1.0, 1.0);
    (clamped * FULL_SCALE_I32).round() as i32
}

pub struct LoopbackResampler {
    source_rate_hz: u32,
    target_rate_hz: u32,
    channels: usize,
    chunk_frames: usize,
    resampler: Option<SincFixedIn<f64>>,
    in_buffers: Vec<Vec<f64>>,
    out_buffers: Vec<Vec<f64>>,
    pending_in: Vec<Vec<f64>>,
    pending_out: Vec<i32>,
    pending_out_offset: usize,
}

impl LoopbackResampler {
    pub fn new(source_rate_hz: u32, target_rate_hz: u32, channels: usize) -> Self {
        let ch = channels.max(1);
        let chunk_frames = 256;
        let resampler = if source_rate_hz == target_rate_hz {
            None
        } else {
            let ratio = f64::from(target_rate_hz) / f64::from(source_rate_hz);
            let params = SincInterpolationParameters {
                sinc_len: 64,
                f_cutoff: 0.95,
                interpolation: SincInterpolationType::Linear,
                oversampling_factor: 128,
                window: WindowFunction::BlackmanHarris2,
            };
            Some(
                SincFixedIn::<f64>::new(ratio, 2.0, params, chunk_frames, ch)
                    .expect("valid sample rates must construct rubato resampler"),
            )
        };
        let out_max_frames = resampler
            .as_ref()
            .map_or(chunk_frames, Resampler::output_frames_max);
        Self {
            source_rate_hz,
            target_rate_hz,
            channels: ch,
            chunk_frames,
            resampler,
            in_buffers: vec![vec![0.0; chunk_frames]; ch],
            out_buffers: vec![vec![0.0; out_max_frames]; ch],
            pending_in: vec![Vec::with_capacity(chunk_frames * 4); ch],
            pending_out: Vec::with_capacity(out_max_frames * ch * 4),
            pending_out_offset: 0,
        }
    }

    pub fn source_rate_hz(&self) -> u32 {
        self.source_rate_hz
    }

    pub fn target_rate_hz(&self) -> u32 {
        self.target_rate_hz
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn push_and_pull(&mut self, interleaved_in: &[i32], interleaved_out: &mut [i32]) {
        if self.resampler.is_none() {
            let copy_len = interleaved_in.len().min(interleaved_out.len());
            interleaved_out[..copy_len].copy_from_slice(&interleaved_in[..copy_len]);
            interleaved_out[copy_len..].fill(0);
            return;
        }

        let frames_in = interleaved_in.len() / self.channels;
        for frame in 0..frames_in {
            for ch in 0..self.channels {
                let sample = interleaved_in[frame * self.channels + ch];
                self.pending_in[ch].push(scale_to_unit_f64(sample));
            }
        }

        while self.pending_in[0].len() >= self.chunk_frames {
            for ch in 0..self.channels {
                self.in_buffers[ch].copy_from_slice(&self.pending_in[ch][..self.chunk_frames]);
                self.pending_in[ch].drain(..self.chunk_frames);
            }
            if let Some(resampler) = self.resampler.as_mut()
                && let Ok((_, out_frames)) =
                    resampler.process_into_buffer(&self.in_buffers, &mut self.out_buffers, None)
            {
                for frame in 0..out_frames {
                    for ch in 0..self.channels {
                        self.pending_out
                            .push(unit_f64_to_i32(self.out_buffers[ch][frame]));
                    }
                }
            }
        }

        let avail = self
            .pending_out
            .len()
            .saturating_sub(self.pending_out_offset);
        let take = avail.min(interleaved_out.len());
        if take > 0 {
            let end = self.pending_out_offset + take;
            interleaved_out[..take]
                .copy_from_slice(&self.pending_out[self.pending_out_offset..end]);
            self.pending_out_offset = end;
        }
        interleaved_out[take..].fill(0);

        if self.pending_out_offset >= self.pending_out.len() {
            self.pending_out.clear();
            self.pending_out_offset = 0;
        } else if self.pending_out_offset >= 4096 {
            self.pending_out.drain(..self.pending_out_offset);
            self.pending_out_offset = 0;
        }
    }
}

pub struct SoftLimiterMixer {
    gain: GainConfig,
    ducking_envelope: f64,
}

impl Default for SoftLimiterMixer {
    fn default() -> Self {
        Self::new(GainConfig {
            primary_gain_db: 0.0,
            system_gain_db: 0.0,
            ducking_enabled: false,
            ducking_attenuation_db: -12.0,
        })
    }
}

impl SoftLimiterMixer {
    pub fn new(gain: GainConfig) -> Self {
        Self {
            gain,
            ducking_envelope: 1.0,
        }
    }

    pub fn set_gain(&mut self, gain: GainConfig) {
        self.gain = gain;
    }

    pub fn gain(&self) -> GainConfig {
        self.gain
    }

    pub fn ducking_envelope(&self) -> f64 {
        self.ducking_envelope
    }

    pub fn mix_block(
        &mut self,
        primary: &[i32],
        system_resampled: &[i32],
        system_active: bool,
        output: &mut [i32],
    ) {
        let primary_lin = db_to_linear(self.gain.primary_gain_db);
        let system_lin = db_to_linear(self.gain.system_gain_db);
        let target_duck = if self.gain.ducking_enabled && system_active {
            db_to_linear(self.gain.ducking_attenuation_db)
        } else {
            1.0
        };
        let step = if target_duck < self.ducking_envelope {
            DUCKING_ATTACK_STEP
        } else {
            DUCKING_RELEASE_STEP
        };
        self.ducking_envelope += (target_duck - self.ducking_envelope) * step;

        let effective_primary_gain = primary_lin * self.ducking_envelope;
        for ((dst, &p), &s) in output
            .iter_mut()
            .zip(primary.iter())
            .zip(system_resampled.iter())
        {
            let mixed =
                scale_to_unit_f64(p) * effective_primary_gain + scale_to_unit_f64(s) * system_lin;
            *dst = unit_f64_to_i32(soft_limit(mixed));
        }
    }
}
