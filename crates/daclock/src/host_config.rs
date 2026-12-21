use serde::{Deserialize, Serialize};

use crate::engine::EngineConfig;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostConfig {
    pub physical_device_hint: Option<String>,
    pub virtual_device_hint: String,
    pub auto_route_default_device: bool,
    pub default_hardware_rate_hz: u32,
    pub silence_threshold: i32,
    pub silence_hysteresis_blocks: u32,
    pub ring_capacity_samples: usize,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            physical_device_hint: None,
            virtual_device_hint: "CABLE Input".to_string(),
            auto_route_default_device: true,
            default_hardware_rate_hz: 48_000,
            silence_threshold: 16,
            silence_hysteresis_blocks: 3,
            ring_capacity_samples: 65_536,
        }
    }
}

impl HostConfig {
    pub fn to_engine_config(&self) -> EngineConfig {
        EngineConfig {
            default_hardware_rate_hz: self.default_hardware_rate_hz,
            silence_threshold: self.silence_threshold,
            silence_hysteresis_blocks: self.silence_hysteresis_blocks,
            auto_route_default_device: self.auto_route_default_device,
        }
    }
}
