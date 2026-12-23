use daclock_ipc::GainConfig;
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use thiserror::Error;

const SOFT_LIMIT_KNEE: f64 = 0.85;
const FULL_SCALE_I32: f64 = 2_147_483_647.0;
const DUCKING_ATTACK_MS: f64 = 25.0;
const DUCKING_RELEASE_MS: f64 = 350.0;
const DUCKING_RECOVERED_EPSILON: f64 = 0.995;
const UNITY_GAIN_DB_EPSILON: f32 = 0.01;
const RESAMPLER_CHUNK_FRAMES: usize = 256;
const INPUT_RING_MULTIPLIER: usize = 8;
const OUTPUT_RING_MULTIPLIER: usize = 8;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ResamplerError {
    #[error(
        "invalid resampler parameters: source={source_rate_hz}, target={target_rate_hz}, channels={channels}"
    )]
    InvalidParameters {
        source_rate_hz: u32,
        target_rate_hz: u32,
        channels: usize,
    },
    #[error("resampler construction failed: {0}")]
    ConstructionFailed(String),
    #[error("resampler processing failed: {0}")]
    ProcessFailed(String),
}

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

struct FixedRing<T: Copy + Default> {
    buf: Box<[T]>,
    head: usize,
    len: usize,
}

impl<T: Copy + Default> FixedRing<T> {
    fn new(capacity: usize) -> Self {
        Self {
            buf: vec![T::default(); capacity.max(1)].into_boxed_slice(),
            head: 0,
            len: 0,
        }
    }

    fn len(&self) -> usize {
        self.len
    }

    fn push_overwrite_oldest(&mut self, value: T) {
        let cap = self.buf.len();
        if self.len == cap {
            self.buf[self.head] = value;
            self.head = (self.head + 1) % cap;
        } else {
            let tail = (self.head + self.len) % cap;
            self.buf[tail] = value;
            self.len += 1;
        }
    }

    fn pop_into(&mut self, dst: &mut [T]) -> usize {
        let cap = self.buf.len();
        let count = dst.len().min(self.len);
        for slot in &mut dst[..count] {
            *slot = self.buf[self.head];
            self.head = (self.head + 1) % cap;
        }
        self.len -= count;
        count
    }
}

pub struct LoopbackResampler {
    source_rate_hz: u32,
    target_rate_hz: u32,
    channels: usize,
    chunk_frames: usize,
    resampler: Option<SincFixedIn<f64>>,
    in_buffers: Box<[Box<[f64]>]>,
    out_buffers: Box<[Box<[f64]>]>,
    pending_in: Box<[FixedRing<f64>]>,
    pending_out: FixedRing<i32>,
}

impl LoopbackResampler {
    pub fn new(
        source_rate_hz: u32,
        target_rate_hz: u32,
        channels: usize,
    ) -> Result<Self, ResamplerError> {
        if source_rate_hz == 0 || target_rate_hz == 0 || channels == 0 {
            return Err(ResamplerError::InvalidParameters {
                source_rate_hz,
                target_rate_hz,
                channels,
            });
        }
        let chunk_frames = RESAMPLER_CHUNK_FRAMES;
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
            let built = SincFixedIn::<f64>::new(ratio, 2.0, params, chunk_frames, channels)
                .map_err(|err| ResamplerError::ConstructionFailed(err.to_string()))?;
            Some(built)
        };
        let out_max_frames = resampler
            .as_ref()
            .map_or(chunk_frames, Resampler::output_frames_max);
        let in_buffers = (0..channels)
            .map(|_| vec![0.0; chunk_frames].into_boxed_slice())
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let out_buffers = (0..channels)
            .map(|_| vec![0.0; out_max_frames].into_boxed_slice())
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let pending_in = (0..channels)
            .map(|_| FixedRing::new(chunk_frames * INPUT_RING_MULTIPLIER))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let pending_out = FixedRing::new(out_max_frames * channels * OUTPUT_RING_MULTIPLIER);
        Ok(Self {
            source_rate_hz,
            target_rate_hz,
            channels,
            chunk_frames,
            resampler,
            in_buffers,
            out_buffers,
            pending_in,
            pending_out,
        })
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

    pub fn is_passthrough(&self) -> bool {
        self.resampler.is_none()
    }

    pub fn pending_output_samples(&self) -> usize {
        self.pending_out.len()
    }

    pub fn next_input_chunk_samples(&self) -> usize {
        if self.resampler.is_none() {
            return 0;
        }
        let missing_frames = self.chunk_frames.saturating_sub(self.pending_in[0].len());
        missing_frames.max(1) * self.channels
    }

    pub fn push_input(&mut self, interleaved_in: &[i32]) -> Result<(), ResamplerError> {
        if self.resampler.is_none() {
            return Ok(());
        }
        let frames_in = interleaved_in.len() / self.channels;
        for frame in 0..frames_in {
            for ch in 0..self.channels {
                let sample = interleaved_in[frame * self.channels + ch];
                self.pending_in[ch].push_overwrite_oldest(scale_to_unit_f64(sample));
            }
        }
        while self.pending_in[0].len() >= self.chunk_frames {
            for ch in 0..self.channels {
                self.pending_in[ch].pop_into(&mut self.in_buffers[ch]);
            }
            if let Some(resampler) = self.resampler.as_mut() {
                let (_, out_frames) = resampler
                    .process_into_buffer(&self.in_buffers, &mut self.out_buffers, None)
                    .map_err(|err| ResamplerError::ProcessFailed(err.to_string()))?;
                for frame in 0..out_frames {
                    for ch in 0..self.channels {
                        let sample = unit_f64_to_i32(self.out_buffers[ch][frame]);
                        self.pending_out.push_overwrite_oldest(sample);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn pull_output(&mut self, interleaved_out: &mut [i32]) {
        let taken = self.pending_out.pop_into(interleaved_out);
        interleaved_out[taken..].fill(0);
    }

    pub fn drain_available_output(&mut self, dst: &mut [i32]) -> usize {
        let avail = self.pending_out.len().min(dst.len());
        let aligned = avail - (avail % self.channels);
        if aligned == 0 {
            return 0;
        }
        self.pending_out.pop_into(&mut dst[..aligned])
    }

    pub fn required_input_samples(&self, output_samples: usize) -> usize {
        let out_frames = output_samples / self.channels;
        if out_frames == 0 {
            return 0;
        }
        if self.resampler.is_none() {
            return out_frames * self.channels;
        }
        let scaled = (u64::try_from(out_frames).unwrap_or(0) * u64::from(self.source_rate_hz))
            .div_ceil(u64::from(self.target_rate_hz));
        let needed_frames = usize::try_from(scaled).unwrap_or(out_frames).max(1);
        needed_frames * self.channels
    }

    pub fn push_and_pull(
        &mut self,
        interleaved_in: &[i32],
        interleaved_out: &mut [i32],
    ) -> Result<(), ResamplerError> {
        if self.resampler.is_none() {
            let copy_len = interleaved_in.len().min(interleaved_out.len());
            interleaved_out[..copy_len].copy_from_slice(&interleaved_in[..copy_len]);
            interleaved_out[copy_len..].fill(0);
            return Ok(());
        }
        self.push_input(interleaved_in)?;
        self.pull_output(interleaved_out);
        Ok(())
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

    pub fn is_ducking_recovered(&self) -> bool {
        self.ducking_envelope >= DUCKING_RECOVERED_EPSILON
    }

    pub fn is_primary_unity(&self) -> bool {
        self.gain.primary_gain_db.abs() < UNITY_GAIN_DB_EPSILON
    }

    pub fn is_system_unity(&self) -> bool {
        self.gain.system_gain_db.abs() < UNITY_GAIN_DB_EPSILON
    }

    pub fn apply_primary_gain_only(&self, primary: &[i32], output: &mut [i32]) {
        let primary_lin = db_to_linear(self.gain.primary_gain_db);
        for (dst, &p) in output.iter_mut().zip(primary.iter()) {
            *dst = unit_f64_to_i32(soft_limit(scale_to_unit_f64(p) * primary_lin));
        }
    }

    pub fn apply_system_gain_only(&self, system_resampled: &[i32], output: &mut [i32]) {
        if self.is_system_unity() {
            let count = output.len().min(system_resampled.len());
            output[..count].copy_from_slice(&system_resampled[..count]);
            return;
        }
        let system_lin = db_to_linear(self.gain.system_gain_db);
        for (dst, &s) in output.iter_mut().zip(system_resampled.iter()) {
            *dst = unit_f64_to_i32(soft_limit(scale_to_unit_f64(s) * system_lin));
        }
    }

    pub fn mix_block(
        &mut self,
        primary: &[i32],
        system_resampled: &[i32],
        system_active: bool,
        sample_rate_hz: u32,
        channels: usize,
        output: &mut [i32],
    ) {
        let primary_lin = db_to_linear(self.gain.primary_gain_db);
        let system_lin = db_to_linear(self.gain.system_gain_db);
        let target_duck = if self.gain.ducking_enabled && system_active {
            db_to_linear(self.gain.ducking_attenuation_db)
        } else {
            1.0
        };
        let rate = f64::from(sample_rate_hz.max(8_000));
        let tau_ms = if target_duck < self.ducking_envelope {
            DUCKING_ATTACK_MS
        } else {
            DUCKING_RELEASE_MS
        };
        let alpha = 1.0 - (-1.0 / (rate * (tau_ms / 1000.0))).exp();
        let ch = channels.max(1);
        let frames = output.len().min(primary.len()).min(system_resampled.len()) / ch;
        for frame in 0..frames {
            self.ducking_envelope += (target_duck - self.ducking_envelope) * alpha;
            let effective_primary_gain = primary_lin * self.ducking_envelope;
            let base = frame * ch;
            for c in 0..ch {
                let idx = base + c;
                let mixed = scale_to_unit_f64(primary[idx]) * effective_primary_gain
                    + scale_to_unit_f64(system_resampled[idx]) * system_lin;
                output[idx] = unit_f64_to_i32(soft_limit(mixed));
            }
        }
        if !system_active && self.ducking_envelope >= DUCKING_RECOVERED_EPSILON {
            self.ducking_envelope = 1.0;
        }
    }
}
