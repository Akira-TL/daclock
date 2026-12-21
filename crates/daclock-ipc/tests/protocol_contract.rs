use daclock_ipc::{
    BitDepth, ControlError, ControlRequest, ControlResponse, GainConfig, OperatingMode,
    ProtocolError, SignalPathState, StreamFormat, decode_request_line, decode_response_line,
    encode_request_line, encode_response_line,
};

#[test]
fn request_frames_round_trip_with_newline_delimiter() {
    let requests = [
        ControlRequest::Hello {
            protocol_version: 1,
            client_name: "cli-probe".to_string(),
        },
        ControlRequest::ConfigureStream {
            format: StreamFormat {
                sample_rate_hz: 192_000,
                bit_depth: BitDepth::Pcm24,
                channels: 2,
            },
            generation: 7,
        },
        ControlRequest::Pause,
        ControlRequest::Flush { generation: 8 },
        ControlRequest::SetMode {
            mode: OperatingMode::FocusExclusive,
        },
        ControlRequest::SetGainAndDucking {
            config: GainConfig {
                primary_gain_db: 0.0,
                system_gain_db: -6.0,
                ducking_enabled: true,
                ducking_attenuation_db: -12.0,
            },
        },
        ControlRequest::GetSignalPath,
    ];

    for expected in requests {
        let encoded = encode_request_line(&expected).expect("request should encode");
        assert!(encoded.ends_with('\n'));
        assert_eq!(encoded.matches('\n').count(), 1);
        let decoded = decode_request_line(&encoded).expect("request should decode");
        assert_eq!(decoded, expected);
    }
}

#[test]
fn response_frames_round_trip_signal_path_and_error() {
    let responses = [
        ControlResponse::Ack {
            protocol_version: 1,
        },
        ControlResponse::SignalPath {
            state: SignalPathState {
                source_format: Some(StreamFormat {
                    sample_rate_hz: 384_000,
                    bit_depth: BitDepth::Pcm32,
                    channels: 2,
                }),
                hardware_sample_rate_hz: 192_000,
                integer_downsampled: true,
                operating_mode: OperatingMode::SilentBypassBitPerfect,
                client_connected: true,
                generation: 3,
            },
        },
        ControlResponse::Error {
            error: ControlError {
                code: "unsupported_format".to_string(),
                message: "zero sample rate".to_string(),
            },
        },
    ];

    for expected in responses {
        let encoded = encode_response_line(&expected).expect("response should encode");
        assert!(encoded.ends_with('\n'));
        let decoded = decode_response_line(&encoded).expect("response should decode");
        assert_eq!(decoded, expected);
    }
}

#[test]
fn rejects_empty_malformed_and_zero_rate_frames() {
    assert!(matches!(
        decode_request_line("   \n"),
        Err(ProtocolError::EmptyFrame)
    ));
    assert!(matches!(
        decode_request_line("{\"type\":\"unknown\"}\n"),
        Err(ProtocolError::Json(_))
    ));
    let invalid = ControlRequest::ConfigureStream {
        format: StreamFormat {
            sample_rate_hz: 0,
            bit_depth: BitDepth::Pcm16,
            channels: 2,
        },
        generation: 1,
    };
    assert!(matches!(
        encode_request_line(&invalid),
        Err(ProtocolError::InvalidStreamFormat { .. })
    ));
    let raw_zero_channels = concat!(
        r#"{"type":"configure_stream","#,
        r#""format":{"sample_rate_hz":48000,"bit_depth":"pcm24","channels":0},"#,
        r#""generation":1}"#
    );
    assert!(matches!(
        decode_request_line(raw_zero_channels),
        Err(ProtocolError::InvalidStreamFormat { .. })
    ));
}
