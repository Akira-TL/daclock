use std::collections::VecDeque;

use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum BackendError {
    #[error("no supported hardware sample rates available")]
    NoSupportedRates,
    #[error("hardware sample rate {0} Hz is not supported")]
    UnsupportedSampleRate(u32),
    #[error("exclusive audio device is currently released")]
    ExclusiveReleased,
    #[error("platform audio error: {0}")]
    Platform(String),
}

pub trait AudioBackend {
    fn supported_sample_rates(&self) -> &[u32];
    fn loopback_sample_rate_hz(&self) -> u32 {
        48_000
    }
    fn open_exclusive(&mut self, sample_rate_hz: u32, channels: u16) -> Result<(), BackendError>;
    fn release_exclusive(&mut self) -> Result<(), BackendError>;
    fn write_exclusive_samples(&mut self, samples: &[i32]) -> Result<(), BackendError>;
    fn read_system_loopback(&mut self, output: &mut [i32]) -> usize;
    fn set_default_playback_to_virtual(&mut self) -> Result<(), BackendError>;
    fn restore_default_playback_to_physical(&mut self) -> Result<(), BackendError>;
}

#[derive(Debug, Clone)]
pub struct MemoryAudioBackend {
    supported_rates: Vec<u32>,
    active_rate: Option<u32>,
    open_history: Vec<u32>,
    rendered_samples: Vec<i32>,
    loopback_queue: VecDeque<i32>,
    default_on_virtual: bool,
    exclusive_held: bool,
}

impl MemoryAudioBackend {
    pub fn new(supported_rates: Vec<u32>) -> Self {
        Self {
            supported_rates,
            active_rate: None,
            open_history: Vec::new(),
            rendered_samples: Vec::new(),
            loopback_queue: VecDeque::new(),
            default_on_virtual: false,
            exclusive_held: false,
        }
    }

    pub fn push_loopback_samples(&mut self, samples: &[i32]) {
        self.loopback_queue.extend(samples.iter().copied());
    }

    pub fn active_rate(&self) -> Option<u32> {
        self.active_rate
    }

    pub fn open_history(&self) -> &[u32] {
        &self.open_history
    }

    pub fn rendered_samples(&self) -> &[i32] {
        &self.rendered_samples
    }

    pub fn clear_rendered_samples(&mut self) {
        self.rendered_samples.clear();
    }

    pub fn is_default_on_virtual(&self) -> bool {
        self.default_on_virtual
    }

    pub fn is_exclusive_held(&self) -> bool {
        self.exclusive_held
    }
}

impl AudioBackend for MemoryAudioBackend {
    fn supported_sample_rates(&self) -> &[u32] {
        &self.supported_rates
    }

    fn open_exclusive(&mut self, sample_rate_hz: u32, _channels: u16) -> Result<(), BackendError> {
        if !self.supported_rates.contains(&sample_rate_hz) {
            return Err(BackendError::UnsupportedSampleRate(sample_rate_hz));
        }
        self.active_rate = Some(sample_rate_hz);
        self.exclusive_held = true;
        self.open_history.push(sample_rate_hz);
        Ok(())
    }

    fn release_exclusive(&mut self) -> Result<(), BackendError> {
        self.exclusive_held = false;
        Ok(())
    }

    fn write_exclusive_samples(&mut self, samples: &[i32]) -> Result<(), BackendError> {
        if !self.exclusive_held {
            return Err(BackendError::ExclusiveReleased);
        }
        self.rendered_samples.extend_from_slice(samples);
        Ok(())
    }

    fn read_system_loopback(&mut self, output: &mut [i32]) -> usize {
        let count = output.len().min(self.loopback_queue.len());
        for slot in &mut output[..count] {
            *slot = self.loopback_queue.pop_front().unwrap_or(0);
        }
        count
    }

    fn set_default_playback_to_virtual(&mut self) -> Result<(), BackendError> {
        self.default_on_virtual = true;
        Ok(())
    }

    fn restore_default_playback_to_physical(&mut self) -> Result<(), BackendError> {
        self.default_on_virtual = false;
        Ok(())
    }
}
