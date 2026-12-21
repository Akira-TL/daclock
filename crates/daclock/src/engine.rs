use daclock_ipc::{OperatingMode, SignalPathState, StreamFormat};
use thiserror::Error;

use crate::backend::{AudioBackend, BackendError};

const DEFAULT_SCRATCH_SAMPLES: usize = 4096;
const DEFAULT_CHANNELS: u16 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineConfig {
    pub default_hardware_rate_hz: u32,
    pub silence_threshold: i32,
    pub silence_hysteresis_blocks: u32,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            default_hardware_rate_hz: 48_000,
            silence_threshold: 16,
            silence_hysteresis_blocks: 3,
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
    #[error("invalid stream format")]
    InvalidStreamFormat,
    #[error("no compatible hardware sample rate for source {0} Hz")]
    IncompatibleSampleRate(u32),
}

pub struct DacLockEngine<B: AudioBackend> {
    backend: B,
    config: EngineConfig,
    source_format: Option<StreamFormat>,
    hardware_sample_rate_hz: u32,
    hardware_channels: u16,
    integer_downsampled: bool,
    operating_mode: OperatingMode,
    client_connected: bool,
    paused: bool,
    generation: u64,
    consecutive_silent_blocks: u32,
    system_is_silent: bool,
    loopback_scratch: Vec<i32>,
    mix_scratch: Vec<i32>,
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
        backend.open_exclusive(initial_rate, DEFAULT_CHANNELS)?;
        Ok(Self {
            backend,
            config,
            source_format: None,
            hardware_sample_rate_hz: initial_rate,
            hardware_channels: DEFAULT_CHANNELS,
            integer_downsampled: false,
            operating_mode: OperatingMode::SilentBypassBitPerfect,
            client_connected: false,
            paused: false,
            generation: 0,
            consecutive_silent_blocks: config.silence_hysteresis_blocks,
            system_is_silent: true,
            loopback_scratch: vec![0; DEFAULT_SCRATCH_SAMPLES],
            mix_scratch: vec![0; DEFAULT_SCRATCH_SAMPLES],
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
            self.backend
                .open_exclusive(negotiated.hardware_sample_rate_hz, format.channels)?;
            self.hardware_sample_rate_hz = negotiated.hardware_sample_rate_hz;
            self.hardware_channels = format.channels;
        }
        self.source_format = Some(format);
        self.integer_downsampled = negotiated.integer_downsampled;
        self.client_connected = true;
        self.paused = false;
        self.generation = generation;
        Ok(self.signal_path())
    }

    pub fn pause(&mut self) -> SignalPathState {
        self.paused = true;
        self.signal_path()
    }

    fn update_silence_state(&mut self, loopback_len: usize) {
        let threshold = self.config.silence_threshold.unsigned_abs();
        let active = self.loopback_scratch[..loopback_len]
            .iter()
            .any(|&sample| sample.unsigned_abs() > threshold);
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

    pub fn process_block(
        &mut self,
        primary_samples: &[i32],
    ) -> Result<SignalPathState, EngineError> {
        let scratch_cap = self.loopback_scratch.len();
        for chunk in primary_samples.chunks(scratch_cap) {
            let chunk_len = chunk.len();
            self.loopback_scratch[..chunk_len].fill(0);
            let read = self
                .backend
                .read_system_loopback(&mut self.loopback_scratch[..chunk_len]);
            self.update_silence_state(read);

            if self.paused {
                self.operating_mode = OperatingMode::SoftLimitedMixing;
                self.backend
                    .write_exclusive_samples(&self.loopback_scratch[..chunk_len])?;
                continue;
            }

            if self.system_is_silent {
                self.operating_mode = OperatingMode::SilentBypassBitPerfect;
                self.backend.write_exclusive_samples(chunk)?;
                continue;
            }

            self.operating_mode = OperatingMode::SoftLimitedMixing;
            for ((dst, &primary), &loopback) in self.mix_scratch[..chunk_len]
                .iter_mut()
                .zip(chunk.iter())
                .zip(self.loopback_scratch[..chunk_len].iter())
            {
                *dst = primary.saturating_add(loopback);
            }
            self.backend
                .write_exclusive_samples(&self.mix_scratch[..chunk_len])?;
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
