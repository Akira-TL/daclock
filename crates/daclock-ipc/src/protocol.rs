use serde::{Deserialize, Serialize, de::DeserializeOwned};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BitDepth {
    Pcm16,
    Pcm24,
    Pcm32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamFormat {
    pub sample_rate_hz: u32,
    pub bit_depth: BitDepth,
    pub channels: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperatingMode {
    SilentBypassBitPerfect,
    SoftLimitedMixing,
    FocusExclusive,
    GamingBypass,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GainConfig {
    pub primary_gain_db: f32,
    pub system_gain_db: f32,
    pub ducking_enabled: bool,
    pub ducking_attenuation_db: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignalPathState {
    pub source_format: Option<StreamFormat>,
    pub hardware_sample_rate_hz: u32,
    pub integer_downsampled: bool,
    pub operating_mode: OperatingMode,
    pub client_connected: bool,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlRequest {
    Hello {
        protocol_version: u32,
        client_name: String,
    },
    ConfigureStream {
        format: StreamFormat,
        generation: u64,
    },
    Pause,
    Flush {
        generation: u64,
    },
    SetMode {
        mode: OperatingMode,
    },
    SetGainAndDucking {
        config: GainConfig,
    },
    GetSignalPath,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlResponse {
    Ack { protocol_version: u32 },
    SignalPath { state: SignalPathState },
    Error { error: ControlError },
}

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("empty protocol frame")]
    EmptyFrame,
    #[error("invalid protocol frame: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid stream format: sample_rate_hz={sample_rate_hz}, channels={channels}")]
    InvalidStreamFormat { sample_rate_hz: u32, channels: u16 },
    #[error("invalid gain configuration: values must be finite")]
    InvalidGainConfig,
}

impl StreamFormat {
    pub fn validate(self) -> Result<Self, ProtocolError> {
        if self.sample_rate_hz == 0 || self.channels == 0 {
            return Err(ProtocolError::InvalidStreamFormat {
                sample_rate_hz: self.sample_rate_hz,
                channels: self.channels,
            });
        }
        Ok(self)
    }
}

impl GainConfig {
    pub fn validate(self) -> Result<Self, ProtocolError> {
        let all_finite = self.primary_gain_db.is_finite()
            && self.system_gain_db.is_finite()
            && self.ducking_attenuation_db.is_finite();
        if !all_finite {
            return Err(ProtocolError::InvalidGainConfig);
        }
        Ok(self)
    }
}

fn validate_request(request: &ControlRequest) -> Result<(), ProtocolError> {
    match request {
        ControlRequest::ConfigureStream { format, .. } => {
            format.validate()?;
        }
        ControlRequest::SetGainAndDucking { config } => {
            config.validate()?;
        }
        _ => {}
    }
    Ok(())
}

fn validate_response(response: &ControlResponse) -> Result<(), ProtocolError> {
    if let ControlResponse::SignalPath { state } = response
        && let Some(format) = state.source_format
    {
        format.validate()?;
    }
    Ok(())
}

fn encode_line<T: Serialize>(
    value: &T,
    validate: fn(&T) -> Result<(), ProtocolError>,
) -> Result<String, ProtocolError> {
    validate(value)?;
    let mut line = serde_json::to_string(value)?;
    line.push('\n');
    Ok(line)
}

fn decode_line<T: DeserializeOwned>(
    line: &str,
    validate: fn(&T) -> Result<(), ProtocolError>,
) -> Result<T, ProtocolError> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err(ProtocolError::EmptyFrame);
    }
    let value: T = serde_json::from_str(trimmed)?;
    validate(&value)?;
    Ok(value)
}

pub fn encode_request_line(request: &ControlRequest) -> Result<String, ProtocolError> {
    encode_line(request, validate_request)
}

pub fn decode_request_line(line: &str) -> Result<ControlRequest, ProtocolError> {
    decode_line(line, validate_request)
}

pub fn encode_response_line(response: &ControlResponse) -> Result<String, ProtocolError> {
    encode_line(response, validate_response)
}

pub fn decode_response_line(line: &str) -> Result<ControlResponse, ProtocolError> {
    decode_line(line, validate_response)
}
