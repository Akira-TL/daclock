use daclock::{DacLockEngine, EngineConfig, MemoryAudioBackend, handle_control_request};
use daclock_ipc::{
    BitDepth, ControlRequest, ControlResponse, GainConfig, OperatingMode, RING_VERSION,
    StreamFormat,
};

#[test]
fn host_service_dispatches_control_requests_and_rejects_bad_version() {
    let backend = MemoryAudioBackend::new(vec![44_100, 48_000, 96_000, 192_000]);
    let mut engine =
        DacLockEngine::new(backend, EngineConfig::default()).expect("engine should initialize");

    let bad_hello = handle_control_request(
        &mut engine,
        ControlRequest::Hello {
            protocol_version: 99,
            client_name: "bad".to_string(),
        },
    );
    assert!(matches!(bad_hello, ControlResponse::Error { .. }));

    let ok_hello = handle_control_request(
        &mut engine,
        ControlRequest::Hello {
            protocol_version: RING_VERSION,
            client_name: "probe".to_string(),
        },
    );
    assert_eq!(
        ok_hello,
        ControlResponse::Ack {
            protocol_version: RING_VERSION
        }
    );

    let configured = handle_control_request(
        &mut engine,
        ControlRequest::ConfigureStream {
            format: StreamFormat {
                sample_rate_hz: 192_000,
                bit_depth: BitDepth::Pcm24,
                channels: 2,
            },
            generation: 1,
        },
    );
    assert!(matches!(
        configured,
        ControlResponse::SignalPath { ref state }
            if state.hardware_sample_rate_hz == 192_000 && !state.integer_downsampled
    ));

    let gain_ack = handle_control_request(
        &mut engine,
        ControlRequest::SetGainAndDucking {
            config: GainConfig {
                primary_gain_db: 0.0,
                system_gain_db: -6.0,
                ducking_enabled: true,
                ducking_attenuation_db: -12.0,
            },
        },
    );
    assert_eq!(
        gain_ack,
        ControlResponse::Ack {
            protocol_version: RING_VERSION
        }
    );

    let mode_resp = handle_control_request(
        &mut engine,
        ControlRequest::SetMode {
            mode: OperatingMode::FocusExclusive,
        },
    );
    assert!(matches!(
        mode_resp,
        ControlResponse::SignalPath { ref state }
            if state.operating_mode == OperatingMode::FocusExclusive
    ));
}
