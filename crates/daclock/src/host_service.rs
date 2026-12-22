use daclock_ipc::{ControlError, ControlRequest, ControlResponse, RING_VERSION};

use crate::backend::AudioBackend;
use crate::engine::DacLockEngine;

pub fn handle_control_request<B: AudioBackend>(
    engine: &mut DacLockEngine<B>,
    request: ControlRequest,
) -> ControlResponse {
    match request {
        ControlRequest::Hello {
            protocol_version, ..
        } => {
            if protocol_version != RING_VERSION {
                return ControlResponse::Error {
                    error: ControlError {
                        code: "unsupported_protocol".to_string(),
                        message: format!("expected protocol version {RING_VERSION}"),
                    },
                };
            }
            ControlResponse::Ack {
                protocol_version: RING_VERSION,
            }
        }
        ControlRequest::ConfigureStream { format, generation } => {
            match engine.configure_stream(format, generation) {
                Ok(state) => ControlResponse::SignalPath { state },
                Err(err) => ControlResponse::Error {
                    error: ControlError {
                        code: "configure_failed".to_string(),
                        message: err.to_string(),
                    },
                },
            }
        }
        ControlRequest::Pause => ControlResponse::SignalPath {
            state: engine.pause(),
        },
        ControlRequest::Flush { generation } => match engine.flush(generation) {
            Ok(state) => ControlResponse::SignalPath { state },
            Err(err) => ControlResponse::Error {
                error: ControlError {
                    code: "flush_failed".to_string(),
                    message: err.to_string(),
                },
            },
        },
        ControlRequest::GetSignalPath => ControlResponse::SignalPath {
            state: engine.signal_path(),
        },
        ControlRequest::SetMode { mode } => match engine.set_mode(mode) {
            Ok(state) => ControlResponse::SignalPath { state },
            Err(err) => ControlResponse::Error {
                error: ControlError {
                    code: "mode_switch_failed".to_string(),
                    message: err.to_string(),
                },
            },
        },
        ControlRequest::SetGainAndDucking { config } => match engine.set_gain_and_ducking(config) {
            Ok(()) => ControlResponse::Ack {
                protocol_version: RING_VERSION,
            },
            Err(err) => ControlResponse::Error {
                error: ControlError {
                    code: "invalid_gain".to_string(),
                    message: err.to_string(),
                },
            },
        },
    }
}
