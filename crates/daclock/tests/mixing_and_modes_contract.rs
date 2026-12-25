use daclock::{DacLockEngine, EngineConfig, MemoryAudioBackend};
use daclock_ipc::{BitDepth, GainConfig, OperatingMode, StreamFormat};

fn stereo(sample_rate_hz: u32, bit_depth: BitDepth) -> StreamFormat {
    StreamFormat {
        sample_rate_hz,
        bit_depth,
        channels: 2,
    }
}

#[test]
fn mixes_48khz_loopback_with_44_1_96_and_192khz_without_hard_clipping() {
    for target_rate in [44_100u32, 96_000, 192_000] {
        let backend = MemoryAudioBackend::new(vec![44_100, 48_000, 96_000, 192_000]);
        let mut engine =
            DacLockEngine::new(backend, EngineConfig::default()).expect("engine should initialize");
        engine
            .configure_stream(stereo(target_rate, BitDepth::Pcm24), 1)
            .expect("target rate should open");

        let loud_primary = vec![(i32::MAX / 10) * 9; 1024];
        let loud_system = vec![(i32::MAX / 10) * 9; 2048];
        engine.backend_mut().push_loopback_samples(&loud_system);
        engine.backend_mut().push_loopback_samples(&loud_system);

        let _ = engine
            .process_block(&loud_primary)
            .expect("first warm-up mix block should succeed");
        engine.backend_mut().clear_rendered_samples();
        let state = engine
            .process_block(&loud_primary)
            .expect("second mix block should succeed");

        assert_eq!(state.operating_mode, OperatingMode::SoftLimitedMixing);
        let rendered = engine.backend().rendered_samples();
        assert_eq!(rendered.len(), loud_primary.len());
        assert!(rendered.iter().all(|&s| s < i32::MAX && s > i32::MIN));
    }
}

#[test]
fn ducking_smoothly_attenuates_and_recovers_after_system_goes_silent() {
    let backend = MemoryAudioBackend::new(vec![48_000]);
    let config = EngineConfig {
        default_hardware_rate_hz: 48_000,
        silence_threshold: 8,
        silence_hysteresis_blocks: 2,
        auto_route_default_device: false,
        ..EngineConfig::default()
    };
    let mut engine = DacLockEngine::new(backend, config).expect("engine should initialize");
    engine
        .configure_stream(stereo(48_000, BitDepth::Pcm24), 1)
        .expect("48 kHz should open");
    engine
        .set_gain_and_ducking(GainConfig {
            primary_gain_db: 0.0,
            system_gain_db: -6.0,
            ducking_enabled: true,
            ducking_attenuation_db: -12.0,
        })
        .expect("gain config should apply");

    let primary = vec![100_000_000i32; 960];
    let active_system = vec![50_000_000i32; 960];

    for _ in 0..10 {
        engine.backend_mut().push_loopback_samples(&active_system);
        let _ = engine.process_block(&primary).expect("mix should succeed");
    }
    let ducked_env = engine.ducking_envelope();
    assert!(ducked_env < 0.35);

    let mut saw_gradual_recovery = false;
    let mut final_mode = OperatingMode::SoftLimitedMixing;
    for _ in 0..220 {
        engine.backend_mut().push_loopback_samples(&[0; 960]);
        let st = engine
            .process_block(&primary)
            .expect("silent recovery block should succeed");
        let env = engine.ducking_envelope();
        if env > ducked_env && env < 1.0 {
            saw_gradual_recovery = true;
            assert_eq!(st.operating_mode, OperatingMode::SoftLimitedMixing);
        }
        final_mode = st.operating_mode;
    }
    assert!(saw_gradual_recovery);
    assert_eq!(engine.ducking_envelope(), 1.0);
    assert_eq!(final_mode, OperatingMode::SilentBypassBitPerfect);
}

#[test]
fn primary_gain_applies_even_when_system_is_silent() {
    let backend = MemoryAudioBackend::new(vec![48_000]);
    let mut engine =
        DacLockEngine::new(backend, EngineConfig::default()).expect("engine should initialize");
    engine
        .configure_stream(stereo(48_000, BitDepth::Pcm24), 1)
        .expect("48 kHz should open");
    engine
        .set_gain_and_ducking(GainConfig {
            primary_gain_db: -6.0,
            system_gain_db: 0.0,
            ducking_enabled: false,
            ducking_attenuation_db: -12.0,
        })
        .expect("gain config should apply");

    let primary = vec![1_000_000_000i32; 64];
    engine.backend_mut().clear_rendered_samples();
    let _ = engine
        .process_block(&primary)
        .expect("primary gain block should succeed");
    let rendered = engine.backend().rendered_samples();
    assert_eq!(rendered.len(), primary.len());
    assert!(rendered[0] > 480_000_000 && rendered[0] < 520_000_000);
}

#[test]
fn system_gain_applies_even_when_no_primary_client_connected() {
    let backend = MemoryAudioBackend::new(vec![48_000]);
    let mut engine =
        DacLockEngine::new(backend, EngineConfig::default()).expect("engine should initialize");
    engine
        .set_gain_and_ducking(GainConfig {
            primary_gain_db: 0.0,
            system_gain_db: -12.0,
            ducking_enabled: false,
            ducking_attenuation_db: -12.0,
        })
        .expect("gain config should apply");

    let system_audio = vec![1_000_000_000i32; 64];
    engine.backend_mut().push_loopback_samples(&system_audio);
    engine.backend_mut().clear_rendered_samples();
    let _ = engine
        .process_block(&[0; 64])
        .expect("standby system gain block should succeed");
    let rendered = engine.backend().rendered_samples();
    assert_eq!(rendered.len(), system_audio.len());
    assert!(rendered[0] > 230_000_000 && rendered[0] < 270_000_000);
}

#[test]
fn focus_exclusive_mode_forces_bit_perfect_even_when_loopback_is_active() {
    let backend = MemoryAudioBackend::new(vec![48_000, 192_000]);
    let mut engine =
        DacLockEngine::new(backend, EngineConfig::default()).expect("engine should initialize");
    engine
        .configure_stream(stereo(192_000, BitDepth::Pcm32), 1)
        .expect("192 kHz should open");

    let mode_state = engine
        .set_mode(OperatingMode::FocusExclusive)
        .expect("focus mode should succeed");
    assert_eq!(mode_state.operating_mode, OperatingMode::FocusExclusive);

    let primary = [i32::MIN, -42, 0, 42, 123_456_789, i32::MAX];
    engine.backend_mut().push_loopback_samples(&[999_999; 6]);
    engine.backend_mut().clear_rendered_samples();
    let state = engine
        .process_block(&primary)
        .expect("focus exclusive should pass primary bit-exact");

    assert_eq!(state.operating_mode, OperatingMode::FocusExclusive);
    assert_eq!(engine.backend().rendered_samples(), &primary);
}

#[test]
fn gaming_bypass_releases_exclusive_and_restores_default_device() {
    let backend = MemoryAudioBackend::new(vec![48_000, 96_000]);
    let mut engine =
        DacLockEngine::new(backend, EngineConfig::default()).expect("engine should initialize");
    assert!(engine.backend().is_default_on_virtual());
    assert!(engine.backend().is_exclusive_held());

    let gaming = engine
        .set_mode(OperatingMode::GamingBypass)
        .expect("entering gaming bypass should succeed");
    assert_eq!(gaming.operating_mode, OperatingMode::GamingBypass);
    assert!(!engine.backend().is_exclusive_held());
    assert!(!engine.backend().is_default_on_virtual());

    let _ = engine
        .process_block(&[1000; 16])
        .expect("gaming bypass process block should be a safe no-op");

    let resumed = engine
        .set_mode(OperatingMode::SilentBypassBitPerfect)
        .expect("leaving gaming bypass should reclaim exclusive");
    assert_ne!(resumed.operating_mode, OperatingMode::GamingBypass);
    assert!(engine.backend().is_exclusive_held());
    assert!(engine.backend().is_default_on_virtual());
}

#[test]
fn client_disconnect_from_focus_mode_falls_back_to_system_loopback() {
    let backend = MemoryAudioBackend::new(vec![48_000]);
    let mut engine =
        DacLockEngine::new(backend, EngineConfig::default()).expect("engine should initialize");
    engine
        .configure_stream(stereo(48_000, BitDepth::Pcm24), 1)
        .expect("48 kHz should open");
    engine
        .set_mode(OperatingMode::FocusExclusive)
        .expect("focus mode should activate");

    let disconnected = engine.on_client_disconnected();
    assert!(!disconnected.client_connected);
    assert_eq!(disconnected.source_format, None);
    assert_eq!(
        disconnected.operating_mode,
        OperatingMode::SoftLimitedMixing
    );

    let system_audio = [10_000, -10_000, 20_000, -20_000];
    engine.backend_mut().push_loopback_samples(&system_audio);
    engine.backend_mut().clear_rendered_samples();
    let _ = engine
        .process_block(&[0; 4])
        .expect("disconnected engine must continue forwarding system loopback");
    assert_eq!(engine.backend().rendered_samples(), &system_audio);
}

#[test]
fn demand_driven_resampling_produces_continuous_192khz_output_without_zero_gaps() {
    let backend = MemoryAudioBackend::new(vec![48_000, 192_000]);
    let config = EngineConfig {
        default_hardware_rate_hz: 192_000,
        ..EngineConfig::default()
    };
    let mut engine = DacLockEngine::new(backend, config).expect("192 kHz engine should init");
    let loopback: Vec<i32> = (0..12_000)
        .flat_map(|idx| {
            let phase = 2.0 * std::f64::consts::PI * 1000.0 * (idx as f64) / 48_000.0;
            let sample = (phase.sin() * 0.5 * 2_147_483_647.0) as i32;
            [sample, sample]
        })
        .collect();
    engine.backend_mut().push_loopback_samples(&loopback);

    let silence = [0i32; 960];
    for block_idx in 0..20 {
        engine.backend_mut().clear_rendered_samples();
        engine
            .process_block(&silence)
            .expect("192 kHz resampling block should succeed");
        let rendered = engine.backend().rendered_samples();
        assert_eq!(rendered.len(), silence.len());
        if block_idx >= 1 {
            let peak = rendered.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            assert!(
                peak > 100_000_000,
                "block {block_idx} had unexpected dropout peak={peak}"
            );
        }
    }
}
