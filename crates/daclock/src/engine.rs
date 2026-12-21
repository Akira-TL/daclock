use daclock_ipc::{GainConfig, OperatingMode, SignalPathState, StreamFormat};
use thiserror::Error;

use crate::backend::{AudioBackend, BackendError};
use crate::dsp::{LoopbackResampler, ResamplerError, SoftLimiterMixer};

const DEFAULT_SCRATCH_SAMPLES: usize = 4096;
const DEFAULT_CHANNELS: u16 = 2;
const SYSTEM_LOOPBACK_RATE_HZ: u32 = 48_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineConfig {
    pub default_hardware_rate_hz: u32,
    pub silence_threshold: i32,
    pub silence_hysteresis_blocks: u32,
    pub auto_route_default_device: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            default_hardware_rate_hz: SYSTEM_LOOPBACK_RATE_HZ,
            silence_threshold: 16,
            silence_hysteresis_blocks: 3,
            auto_route_default_device: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NegotiatedRate {
    pub hardware_sample_rate_hz: u32,
    pub integer_downsampled: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EngineError {
    #[error("backend error: {0}")]
    Backend(#[from] BackendError),
    #[error("resampler error: {0}")]
    Resampler(#[from] ResamplerError),
    #[error("invalid stream format")]
    InvalidStreamFormat,
    #[error("invalid gain configuration")]
    InvalidGainConfig,
    #[error("no compatible hardware sample rate for source {0} Hz")]
    IncompatibleSampleRate(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModeOverride {
    Auto,
    FocusExclusive,
    GamingBypass,
}

struct ScratchBuffers {
    loopback: Box<[i32]>,
    resampled: Box<[i32]>,
    mixed: Box<[i32]>,
}

impl ScratchBuffers {
    fn new(size: usize) -> Self {
        Self {
            loopback: vec![0; size].into_boxed_slice(),
            resampled: vec![0; size].into_boxed_slice(),
            mixed: vec![0; size].into_boxed_slice(),
        }
    }

    fn capacity(&self) -> usize {
        self.loopback.len()
    }
}

pub struct DacLockEngine<B: AudioBackend> {
    backend: B,
    config: EngineConfig,
    source_format: Option<StreamFormat>,
    hardware_sample_rate_hz: u32,
    hardware_channels: u16,
    integer_downsampled: bool,
    operating_mode: OperatingMode,
    mode_override: ModeOverride,
    client_connected: bool,
    paused: bool,
    generation: u64,
    consecutive_silent_blocks: u32,
    system_is_silent: bool,
    resampler: LoopbackResampler,
    mixer: SoftLimiterMixer,
    scratch: ScratchBuffers,
}

impl<B: AudioBackend> DacLockEngine<B> {
    pub fn new(mut backend: B, config: EngineConfig) -> Result<Self, EngineError> {
        let supported = backend.supported_sample_rates();
        if supported.is_empty() {
            return Err(EngineError::Backend(BackendError::NoSupportedRates));
        }
        let initial_rate = if supported.contains(&config.default_hardware_rate_hz) {
            config.default_hardware_rate_hz
        } else {
            supported[0]
        };
        if config.auto_route_default_device {
            backend.set_default_playback_to_virtual()?;
        }
        backend.open_exclusive(initial_rate, DEFAULT_CHANNELS)?;
        let loopback_rate = backend.loopback_sample_rate_hz();
        let resampler =
            LoopbackResampler::new(loopback_rate, initial_rate, usize::from(DEFAULT_CHANNELS))?;
        Ok(Self {
            backend,
            config,
            source_format: None,
            hardware_sample_rate_hz: initial_rate,
            hardware_channels: DEFAULT_CHANNELS,
            integer_downsampled: false,
            operating_mode: OperatingMode::SilentBypassBitPerfect,
            mode_override: ModeOverride::Auto,
            client_connected: false,
            paused: false,
            generation: 0,
            consecutive_silent_blocks: config.silence_hysteresis_blocks,
            system_is_silent: true,
            resampler,
            mixer: SoftLimiterMixer::default(),
            scratch: ScratchBuffers::new(DEFAULT_SCRATCH_SAMPLES),
        })
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn set_auto_route_default_device(&mut self, enabled: bool) {
        self.config.auto_route_default_device = enabled;
    }

    pub fn set_default_hardware_rate(
        &mut self,
        rate_hz: u32,
    ) -> Result<SignalPathState, EngineError> {
        let negotiated = self.negotiate_sample_rate(rate_hz)?;
        self.config.default_hardware_rate_hz = negotiated.hardware_sample_rate_hz;
        if !self.client_connected
            && (self.hardware_sample_rate_hz != negotiated.hardware_sample_rate_hz
                || self.resampler.source_rate_hz() != self.backend.loopback_sample_rate_hz())
        {
            let loopback_rate = self.backend.loopback_sample_rate_hz();
            let next_resampler = LoopbackResampler::new(
                loopback_rate,
                negotiated.hardware_sample_rate_hz,
                usize::from(self.hardware_channels),
            )?;
            if self.mode_override != ModeOverride::GamingBypass {
                self.backend
                    .open_exclusive(negotiated.hardware_sample_rate_hz, self.hardware_channels)?;
            }
            self.hardware_sample_rate_hz = negotiated.hardware_sample_rate_hz;
            self.resampler = next_resampler;
        }
        Ok(self.signal_path())
    }

    pub fn ducking_envelope(&self) -> f64 {
        self.mixer.ducking_envelope()
    }

    pub fn negotiate_sample_rate(
        &self,
        source_rate_hz: u32,
    ) -> Result<NegotiatedRate, EngineError> {
        if source_rate_hz == 0 {
            return Err(EngineError::InvalidStreamFormat);
        }
        let supported = self.backend.supported_sample_rates();
        if supported.is_empty() {
            return Err(EngineError::Backend(BackendError::NoSupportedRates));
        }
        if supported.contains(&source_rate_hz) {
            return Ok(NegotiatedRate {
                hardware_sample_rate_hz: source_rate_hz,
                integer_downsampled: false,
            });
        }
        let best_divisor = supported
            .iter()
            .copied()
            .filter(|&rate| {
                rate > 0 && rate < source_rate_hz && source_rate_hz.is_multiple_of(rate)
            })
            .max();
        match best_divisor {
            Some(rate) => Ok(NegotiatedRate {
                hardware_sample_rate_hz: rate,
                integer_downsampled: true,
            }),
            None => Err(EngineError::IncompatibleSampleRate(source_rate_hz)),
        }
    }

    pub fn configure_stream(
        &mut self,
        format: StreamFormat,
        generation: u64,
    ) -> Result<SignalPathState, EngineError> {
        format
            .validate()
            .map_err(|_| EngineError::InvalidStreamFormat)?;
        let negotiated = self.negotiate_sample_rate(format.sample_rate_hz)?;
        let need_reopen = self.hardware_sample_rate_hz != negotiated.hardware_sample_rate_hz
            || self.hardware_channels != format.channels;
        if need_reopen {
            let loopback_rate = self.backend.loopback_sample_rate_hz();
            let next_resampler = LoopbackResampler::new(
                loopback_rate,
                negotiated.hardware_sample_rate_hz,
                usize::from(format.channels),
            )?;
            if self.mode_override != ModeOverride::GamingBypass {
                self.backend
                    .open_exclusive(negotiated.hardware_sample_rate_hz, format.channels)?;
            }
            self.hardware_sample_rate_hz = negotiated.hardware_sample_rate_hz;
            self.hardware_channels = format.channels;
            self.resampler = next_resampler;
        }
        self.source_format = Some(format);
        self.integer_downsampled = negotiated.integer_downsampled;
        self.client_connected = true;
        self.paused = false;
        self.generation = generation;
        Ok(self.signal_path())
    }

    pub fn set_mode(&mut self, mode: OperatingMode) -> Result<SignalPathState, EngineError> {
        let was_gaming = self.mode_override == ModeOverride::GamingBypass;
        match mode {
            OperatingMode::GamingBypass => {
                if !was_gaming {
                    self.backend.release_exclusive()?;
                    if self.config.auto_route_default_device {
                        self.backend.restore_default_playback_to_physical()?;
                    }
                }
                self.mode_override = ModeOverride::GamingBypass;
                self.operating_mode = OperatingMode::GamingBypass;
            }
            OperatingMode::FocusExclusive => {
                if was_gaming {
                    self.resume_from_gaming_bypass()?;
                }
                self.mode_override = ModeOverride::FocusExclusive;
                self.operating_mode = OperatingMode::FocusExclusive;
            }
            OperatingMode::SilentBypassBitPerfect | OperatingMode::SoftLimitedMixing => {
                if was_gaming {
                    self.resume_from_gaming_bypass()?;
                }
                self.mode_override = ModeOverride::Auto;
                self.operating_mode = if self.system_is_silent && self.mixer.is_ducking_recovered()
                {
                    OperatingMode::SilentBypassBitPerfect
                } else {
                    OperatingMode::SoftLimitedMixing
                };
            }
        }
        Ok(self.signal_path())
    }

    fn resume_from_gaming_bypass(&mut self) -> Result<(), EngineError> {
        if self.config.auto_route_default_device {
            self.backend.set_default_playback_to_virtual()?;
        }
        self.backend
            .open_exclusive(self.hardware_sample_rate_hz, self.hardware_channels)?;
        Ok(())
    }

    pub fn set_gain_and_ducking(&mut self, gain: GainConfig) -> Result<(), EngineError> {
        gain.validate()
            .map_err(|_| EngineError::InvalidGainConfig)?;
        self.mixer.set_gain(gain);
        Ok(())
    }

    pub fn pause(&mut self) -> SignalPathState {
        self.paused = true;
        self.signal_path()
    }

    pub fn on_client_disconnected(&mut self) -> SignalPathState {
        self.source_format = None;
        self.integer_downsampled = false;
        self.client_connected = false;
        self.paused = false;
        if self.mode_override == ModeOverride::FocusExclusive {
            self.mode_override = ModeOverride::Auto;
        }
        if self.mode_override != ModeOverride::GamingBypass {
            self.operating_mode = OperatingMode::SoftLimitedMixing;
        }
        self.signal_path()
    }

    pub fn shutdown(&mut self) -> Result<(), EngineError> {
        let _ = self.backend.release_exclusive();
        if self.config.auto_route_default_device {
            self.backend.restore_default_playback_to_physical()?;
        }
        Ok(())
    }

    fn update_silence_state(&mut self, active: bool) {
        if active {
            self.consecutive_silent_blocks = 0;
            self.system_is_silent = false;
        } else {
            self.consecutive_silent_blocks = self.consecutive_silent_blocks.saturating_add(1);
            if self.consecutive_silent_blocks >= self.config.silence_hysteresis_blocks {
                self.system_is_silent = true;
            }
        }
    }

    fn pull_resampled_loopback(&mut self, chunk_len: usize) -> Result<(), EngineError> {
        let threshold = self.config.silence_threshold.unsigned_abs();
        if self.resampler.is_passthrough() {
            let want = chunk_len.min(self.scratch.capacity());
            let read = self
                .backend
                .read_system_loopback(&mut self.scratch.loopback[..want]);
            let active = self.scratch.loopback[..read]
                .iter()
                .any(|&sample| sample.unsigned_abs() > threshold);
            self.update_silence_state(active);
            self.scratch.resampled[..read].copy_from_slice(&self.scratch.loopback[..read]);
            self.scratch.resampled[read..chunk_len].fill(0);
            return Ok(());
        }

        let mut any_active = false;
        let mut iterations = 0usize;
        while self.resampler.pending_output_samples() < chunk_len && iterations < 16 {
            iterations += 1;
            let want = self
                .resampler
                .next_input_chunk_samples()
                .min(self.scratch.capacity());
            let read = self
                .backend
                .read_system_loopback(&mut self.scratch.loopback[..want]);
            if read == 0 {
                break;
            }
            if self.scratch.loopback[..read]
                .iter()
                .any(|&sample| sample.unsigned_abs() > threshold)
            {
                any_active = true;
            }
            self.resampler.push_input(&self.scratch.loopback[..read])?;
        }
        self.resampler
            .pull_output(&mut self.scratch.resampled[..chunk_len]);
        if !any_active {
            any_active = self.scratch.resampled[..chunk_len]
                .iter()
                .any(|&sample| sample.unsigned_abs() > threshold);
        }
        self.update_silence_state(any_active);
        Ok(())
    }

    fn process_chunk(&mut self, chunk: &[i32]) -> Result<(), EngineError> {
        let chunk_len = chunk.len();
        if self.mode_override == ModeOverride::FocusExclusive {
            self.operating_mode = OperatingMode::FocusExclusive;
            if self.client_connected && !self.paused {
                self.backend.write_exclusive_samples(chunk)?;
            } else {
                self.scratch.mixed[..chunk_len].fill(0);
                self.backend
                    .write_exclusive_samples(&self.scratch.mixed[..chunk_len])?;
            }
            return Ok(());
        }

        self.pull_resampled_loopback(chunk_len)?;

        if !self.client_connected || self.paused {
            self.operating_mode = OperatingMode::SoftLimitedMixing;
            self.backend
                .write_exclusive_samples(&self.scratch.resampled[..chunk_len])?;
            return Ok(());
        }

        if self.system_is_silent && self.mixer.is_ducking_recovered() {
            self.operating_mode = OperatingMode::SilentBypassBitPerfect;
            self.backend.write_exclusive_samples(chunk)?;
            return Ok(());
        }

        self.operating_mode = OperatingMode::SoftLimitedMixing;
        self.mixer.mix_block(
            chunk,
            &self.scratch.resampled[..chunk_len],
            !self.system_is_silent,
            &mut self.scratch.mixed[..chunk_len],
        );
        self.backend
            .write_exclusive_samples(&self.scratch.mixed[..chunk_len])?;
        Ok(())
    }

    pub fn process_block(
        &mut self,
        primary_samples: &[i32],
    ) -> Result<SignalPathState, EngineError> {
        if self.mode_override == ModeOverride::GamingBypass {
            self.operating_mode = OperatingMode::GamingBypass;
            return Ok(self.signal_path());
        }
        let scratch_cap = self.scratch.capacity();
        for chunk in primary_samples.chunks(scratch_cap) {
            self.process_chunk(chunk)?;
        }
        Ok(self.signal_path())
    }

    pub fn signal_path(&self) -> SignalPathState {
        SignalPathState {
            source_format: self.source_format,
            hardware_sample_rate_hz: self.hardware_sample_rate_hz,
            integer_downsampled: self.integer_downsampled,
            operating_mode: self.operating_mode,
            client_connected: self.client_connected,
            generation: self.generation,
        }
    }
}
