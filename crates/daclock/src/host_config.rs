use std::fs;
use std::path::{Path, PathBuf};

use daclock_ipc::GainConfig;
use serde::{Deserialize, Serialize};

use crate::engine::EngineConfig;
use crate::i18n::UiLanguage;
use crate::loudness::{LoudnessEqConfig, LoudnessPreset};

fn deserialize_loudness_eq_compat<'de, D>(deserializer: D) -> Result<LoudnessEqConfig, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::String(s) => {
            let preset = match s.as_str() {
                "standard" | "media" => LoudnessPreset::Media,
                "gaming" => LoudnessPreset::Gaming,
                "night" => LoudnessPreset::Night,
                _ => LoudnessPreset::Off,
            };
            Ok(LoudnessEqConfig::from_preset(preset))
        }
        serde_json::Value::Object(_) => Ok(serde_json::from_value::<LoudnessEqConfig>(val)
            .unwrap_or_default()
            .sanitized()),
        _ => Ok(LoudnessEqConfig::default()),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostConfig {
    pub physical_device_id: Option<String>,
    pub physical_device_hint: Option<String>,
    pub virtual_device_id: Option<String>,
    pub virtual_device_hint: String,
    pub auto_route_default_device: bool,
    pub default_hardware_rate_hz: u32,
    pub default_hardware_bit_depth: u16,
    pub silence_threshold: i32,
    pub silence_hysteresis_blocks: u32,
    pub ring_capacity_samples: usize,
    pub primary_gain_db: f32,
    pub system_gain_db: f32,
    pub ducking_enabled: bool,
    pub ducking_attenuation_db: f32,
    #[serde(default, deserialize_with = "deserialize_loudness_eq_compat")]
    pub system_loudness_eq: LoudnessEqConfig,
    pub hide_tray_icon: bool,
    pub start_minimized: bool,
    pub language: UiLanguage,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            physical_device_id: None,
            physical_device_hint: None,
            virtual_device_id: None,
            virtual_device_hint: "CABLE Input".to_string(),
            auto_route_default_device: true,
            default_hardware_rate_hz: 48_000,
            default_hardware_bit_depth: 32,
            silence_threshold: 16,
            silence_hysteresis_blocks: 3,
            ring_capacity_samples: 65_536,
            primary_gain_db: 0.0,
            system_gain_db: 0.0,
            ducking_enabled: false,
            ducking_attenuation_db: -12.0,
            system_loudness_eq: LoudnessEqConfig::default(),
            hide_tray_icon: false,
            start_minimized: false,
            language: UiLanguage::Auto,
        }
    }
}

impl HostConfig {
    pub fn default_config_path() -> Option<PathBuf> {
        std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
            .map(|base| PathBuf::from(base).join("DacLock").join("config.json"))
    }

    pub fn load_from_path(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn load_or_default() -> Self {
        match Self::default_config_path() {
            Some(path) => Self::load_from_path(&path),
            None => Self::default(),
        }
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        let body = serde_json::to_string_pretty(self).map_err(|err| err.to_string())?;
        fs::write(path, body).map_err(|err| err.to_string())
    }

    pub fn save_default(&self) -> Result<(), String> {
        let Some(path) = Self::default_config_path() else {
            return Ok(());
        };
        self.save_to_path(&path)
    }

    pub fn to_engine_config(&self) -> EngineConfig {
        EngineConfig {
            default_hardware_rate_hz: self.default_hardware_rate_hz,
            silence_threshold: self.silence_threshold,
            silence_hysteresis_blocks: self.silence_hysteresis_blocks,
            auto_route_default_device: self.auto_route_default_device,
            system_loudness_eq: self.system_loudness_eq,
        }
    }

    pub fn to_gain_config(&self) -> GainConfig {
        GainConfig {
            primary_gain_db: 0.0,
            system_gain_db: self.system_gain_db.clamp(-36.0, 12.0),
            ducking_enabled: self.ducking_enabled,
            ducking_attenuation_db: self.ducking_attenuation_db,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_legacy_string_loudness_eq_without_losing_physical_device() {
        let raw = r#"{
            "physical_device_id": "dac-usb-01",
            "virtual_device_id": "vb-cable-01",
            "system_loudness_eq": "gaming"
        }"#;
        let parsed: HostConfig = serde_json::from_str(raw).expect("legacy config must parse");
        assert_eq!(parsed.physical_device_id.as_deref(), Some("dac-usb-01"));
        assert_eq!(parsed.virtual_device_id.as_deref(), Some("vb-cable-01"));
        assert!(parsed.system_loudness_eq.enabled);
        assert_eq!(parsed.system_loudness_eq.preset, LoudnessPreset::Gaming);
    }
}
