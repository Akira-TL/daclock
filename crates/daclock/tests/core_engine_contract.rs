use daclock::{DacLockEngine, EngineConfig, MemoryAudioBackend};
use daclock_ipc::{BitDepth, OperatingMode, StreamFormat};

fn stereo(sample_rate_hz: u32, bit_depth: BitDepth) -> StreamFormat {
    StreamFormat {
        sample_rate_hz,
        bit_depth,
        channels: 2,
    }
}

#[test]
fn switches_hardware_rate_dynamically_and_holds_frequency_on_pause() {
    let backend = MemoryAudioBackend::new(vec![44_100, 48_000, 88_200, 96_000, 176_400, 192_000]);
    let mut engine = DacLockEngine::new(backend, EngineConfig::default())
        .expect("engine should initialize on default 48 kHz");

    assert_eq!(engine.backend().open_history(), &[48_000]);

    let state_96 = engine
        .configure_stream(stereo(96_000, BitDepth::Pcm24), 1)
        .expect("96 kHz should open natively");
    assert_eq!(state_96.hardware_sample_rate_hz, 96_000);
    assert!(!state_96.integer_downsampled);
    assert!(state_96.client_connected);
    assert_eq!(engine.backend().open_history(), &[48_000, 96_000]);

    let paused = engine.pause();
    assert_eq!(paused.hardware_sample_rate_hz, 96_000);
    assert_eq!(engine.backend().open_history(), &[48_000, 96_000]);

    let state_96_again = engine
        .configure_stream(stereo(96_000, BitDepth::Pcm24), 2)
        .expect("same rate should not reopen device");
    assert_eq!(state_96_again.hardware_sample_rate_hz, 96_000);
    assert_eq!(engine.backend().open_history(), &[48_000, 96_000]);

    let state_44 = engine
        .configure_stream(stereo(44_100, BitDepth::Pcm16), 3)
        .expect("44.1 kHz should switch natively");
    assert_eq!(state_44.hardware_sample_rate_hz, 44_100);
    assert_eq!(engine.backend().open_history(), &[48_000, 96_000, 44_100]);
}

#[test]
fn downsamples_by_integer_divisor_when_source_exceeds_hardware_limit() {
    let backend = MemoryAudioBackend::new(vec![44_100, 48_000, 88_200, 96_000, 176_400, 192_000]);
    let mut engine =
        DacLockEngine::new(backend, EngineConfig::default()).expect("engine should initialize");

    let state_384 = engine
        .configure_stream(stereo(384_000, BitDepth::Pcm32), 1)
        .expect("384 kHz should fall back to 192 kHz integer divisor");
    assert_eq!(state_384.hardware_sample_rate_hz, 192_000);
    assert!(state_384.integer_downsampled);

    let state_352 = engine
        .configure_stream(stereo(352_800, BitDepth::Pcm24), 2)
        .expect("352.8 kHz should fall back to 176.4 kHz integer divisor");
    assert_eq!(state_352.hardware_sample_rate_hz, 176_400);
    assert!(state_352.integer_downsampled);
}

#[test]
fn silent_bypass_passes_16_24_and_32_bit_samples_bit_exact_after_hysteresis() {
    let backend = MemoryAudioBackend::new(vec![44_100, 48_000, 96_000, 192_000]);
    let config = EngineConfig {
        default_hardware_rate_hz: 48_000,
        silence_threshold: 8,
        silence_hysteresis_blocks: 2,
        auto_route_default_device: false,
    };
    let mut engine = DacLockEngine::new(backend, config).expect("engine should initialize");
    engine
        .configure_stream(stereo(192_000, BitDepth::Pcm32), 1)
        .expect("192 kHz stream should configure");

    let primary = [
        i32::MIN,
        -8_388_608,
        -12345,
        0,
        12345,
        8_388_607,
        0x55AA_55AA,
        i32::MAX,
    ];

    engine.backend_mut().push_loopback_samples(&[5000; 2]);
    let mixing_state = engine
        .process_block(&primary)
        .expect("active loopback should mix");
    assert_eq!(
        mixing_state.operating_mode,
        OperatingMode::SoftLimitedMixing
    );

    engine.backend_mut().push_loopback_samples(&[0; 2]);
    let hysteresis_1 = engine
        .process_block(&primary)
        .expect("first silent block stays mixing");
    assert_eq!(
        hysteresis_1.operating_mode,
        OperatingMode::SoftLimitedMixing
    );

    engine.backend_mut().clear_rendered_samples();
    engine.backend_mut().push_loopback_samples(&[0; 2]);
    let bypass_state = engine
        .process_block(&primary)
        .expect("second silent block enters bypass");
    assert_eq!(
        bypass_state.operating_mode,
        OperatingMode::SilentBypassBitPerfect
    );
    assert_eq!(engine.backend().rendered_samples(), &primary);

    for (rate, depth, samples) in [
        (
            44_100,
            BitDepth::Pcm16,
            [i16::MIN as i32, -100, 0, i16::MAX as i32],
        ),
        (96_000, BitDepth::Pcm24, [-8_388_608, -1, 1, 8_388_607]),
    ] {
        engine
            .configure_stream(stereo(rate, depth), 2)
            .expect("stream should switch");
        engine.backend_mut().clear_rendered_samples();
        let st = engine
            .process_block(&samples)
            .expect("silent bypass should preserve samples");
        assert_eq!(st.operating_mode, OperatingMode::SilentBypassBitPerfect);
        assert_eq!(engine.backend().rendered_samples(), &samples);
    }
}
