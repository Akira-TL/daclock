use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use daclock_ipc::{
    BitDepth, ControlRequest, ControlResponse, DEFAULT_CONTROL_PIPE_NAME,
    DEFAULT_RING_MAPPING_NAME, OperatingMode, SignalPathState, StreamFormat, TransportError,
    WindowsControlPipeServer, WindowsSharedRingHost,
};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::core::BOOL;

use crate::engine::DacLockEngine;
use crate::host_config::HostConfig;
use crate::host_service::handle_control_request;
use crate::i18n::{ResolvedLang, strings};
use crate::platform_win::policy_config;
use crate::platform_win::tray::{UiCommand, UiSnapshot, run_control_panel};
use crate::platform_win::wasapi::{
    MmcssGuard, WasapiAudioBackend, default_render_endpoint_id, enumerate_render_endpoints,
};

static CTRL_SHUTDOWN: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> BOOL {
    CTRL_SHUTDOWN.store(true, Ordering::Release);
    BOOL(1)
}

const MAX_AUDIO_BLOCK_SAMPLES: usize = 3840;
const MIN_AUDIO_BLOCK_SAMPLES: usize = 256;
const RING_FILL_WAIT_BUDGET: Duration = Duration::from_millis(4);
const RING_FILL_POLL_STEP: Duration = Duration::from_micros(300);

fn select_block_samples(hw_block_samples: Option<usize>) -> usize {
    let raw = hw_block_samples.unwrap_or(960);
    let clamped = raw.clamp(MIN_AUDIO_BLOCK_SAMPLES, MAX_AUDIO_BLOCK_SAMPLES);
    (clamped & !1).max(2)
}

fn fade_out_tail_stereo(buf: &mut [i32], valid_len: usize) {
    let aligned = valid_len & !1;
    let fade_frames = (aligned / 2).min(32);
    if fade_frames <= 1 {
        return;
    }
    let start = aligned - fade_frames * 2;
    for frame in 0..fade_frames {
        let scale = f64::from((fade_frames - 1 - frame) as u32) / f64::from(fade_frames as u32);
        let idx = start + frame * 2;
        buf[idx] = (f64::from(buf[idx]) * scale) as i32;
        buf[idx + 1] = (f64::from(buf[idx + 1]) * scale) as i32;
    }
}

fn read_primary_block(
    ring_consumer: &mut daclock_ipc::RingConsumer,
    dst: &mut [i32],
    active_primary: bool,
) {
    if !active_primary {
        let _ = ring_consumer.read(dst);
        dst.fill(0);
        return;
    }
    let mut filled = 0usize;
    let deadline = Instant::now() + RING_FILL_WAIT_BUDGET;
    while filled < dst.len() {
        let outcome = ring_consumer.read(&mut dst[filled..]);
        if outcome.generation_changed {
            if outcome.read > 0 && filled > 0 {
                dst.copy_within(filled..filled + outcome.read, 0);
            }
            filled = outcome.read;
        } else {
            filled += outcome.read;
        }
        if filled >= dst.len() {
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(RING_FILL_POLL_STEP);
    }
    let aligned = filled & !1;
    if aligned < dst.len() {
        if aligned > 0 {
            fade_out_tail_stereo(dst, aligned);
        }
        dst[aligned..].fill(0);
    }
}

enum EngineCommand {
    Control {
        request: ControlRequest,
        reply: mpsc::SyncSender<ControlResponse>,
    },
    Ui(UiCommand),
    ClientDisconnected,
}

struct SelectedEndpoints {
    physical_id: String,
    virtual_id: Option<String>,
}

fn select_endpoints(config: &HostConfig, lang: ResolvedLang) -> Result<SelectedEndpoints, String> {
    let endpoints = enumerate_render_endpoints().map_err(|err| err.to_string())?;
    let default_id = default_render_endpoint_id().map_err(|err| err.to_string())?;

    let virtual_id = config
        .virtual_device_id
        .as_deref()
        .and_then(|saved| {
            endpoints
                .iter()
                .find(|ep| ep.id == saved)
                .map(|ep| ep.id.clone())
        })
        .or_else(|| {
            endpoints
                .iter()
                .find(|ep| {
                    ep.friendly_name
                        .to_lowercase()
                        .contains(&config.virtual_device_hint.to_lowercase())
                })
                .map(|ep| ep.id.clone())
        });

    let virtual_ref = virtual_id.as_deref();
    let physical_id = config
        .physical_device_id
        .as_deref()
        .and_then(|saved| {
            endpoints
                .iter()
                .find(|ep| ep.id == saved)
                .map(|ep| ep.id.clone())
        })
        .or_else(|| {
            config.physical_device_hint.as_deref().and_then(|hint| {
                endpoints
                    .iter()
                    .find(|ep| {
                        ep.friendly_name
                            .to_lowercase()
                            .contains(&hint.to_lowercase())
                    })
                    .map(|ep| ep.id.clone())
            })
        })
        .or_else(|| {
            endpoints
                .iter()
                .find(|ep| Some(ep.id.as_str()) != virtual_ref && ep.id == default_id)
                .or_else(|| {
                    endpoints
                        .iter()
                        .find(|ep| Some(ep.id.as_str()) != virtual_ref)
                })
                .map(|ep| ep.id.clone())
        })
        .ok_or_else(|| strings(lang).err_no_physical_dac.to_string())?;

    Ok(SelectedEndpoints {
        physical_id,
        virtual_id,
    })
}

fn install_panic_restore_hook(physical_device_id: String, auto_route: bool) {
    if !auto_route {
        return;
    }
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = policy_config::set_default_endpoint(&physical_device_id);
        prev_hook(info);
    }));
}

fn update_snapshot(
    snapshot: &Arc<Mutex<UiSnapshot>>,
    state: SignalPathState,
    hardware_bit_depth: u16,
    virtual_connected: bool,
    note: Option<&str>,
) {
    if let Ok(mut guard) = snapshot.try_lock() {
        guard.signal_path = state;
        guard.hardware_bit_depth = hardware_bit_depth;
        guard.virtual_connected = virtual_connected;
        if let Some(msg) = note {
            guard.status_note = msg.to_string();
        }
    }
}

fn append_host_log(message: &str) {
    let Some(cfg_path) = HostConfig::default_config_path() else {
        return;
    };
    let Some(dir) = cfg_path.parent() else {
        return;
    };
    let _ = fs::create_dir_all(dir);
    let log_path = dir.join("daclock.log");
    if let Ok(meta) = fs::metadata(&log_path)
        && meta.len() > 2 * 1024 * 1024
    {
        let _ = fs::write(&log_path, "");
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_path) {
        let _ = writeln!(file, "[{secs}] {message}");
    }
}

pub fn run_host(mut config: HostConfig, show_panel_on_start: bool) -> Result<(), String> {
    append_host_log(&format!(
        "host starting (show_panel_on_start={show_panel_on_start}, hide_tray={}, start_min={})",
        config.hide_tray_icon, config.start_minimized
    ));
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
    }
    let mut active_lang = config.language.resolve();
    let selected = select_endpoints(&config, active_lang)?;
    let has_virtual = selected.virtual_id.is_some();
    config.physical_device_id = Some(selected.physical_id.clone());
    config.virtual_device_id = selected.virtual_id.clone();

    install_panic_restore_hook(
        selected.physical_id.clone(),
        config.auto_route_default_device,
    );

    let initial_format = StreamFormat {
        sample_rate_hz: config.default_hardware_rate_hz,
        bit_depth: BitDepth::Pcm32,
        channels: 2,
    };
    let ring_host = WindowsSharedRingHost::create(
        DEFAULT_RING_MAPPING_NAME,
        config.ring_capacity_samples,
        initial_format,
    )
    .map_err(|err| err.to_string())?;
    let mut ring_consumer = ring_host.consumer().map_err(|err| err.to_string())?;

    let shutdown_requested = Arc::new(AtomicBool::new(false));
    let s_init = strings(active_lang);
    let initial_note = if has_virtual {
        s_init.note_ready_auto.to_string()
    } else {
        s_init.note_missing_virtual.to_string()
    };
    let snapshot = Arc::new(Mutex::new(UiSnapshot {
        signal_path: SignalPathState {
            source_format: None,
            hardware_sample_rate_hz: config.default_hardware_rate_hz,
            integer_downsampled: false,
            operating_mode: if has_virtual {
                OperatingMode::SilentBypassBitPerfect
            } else {
                OperatingMode::GamingBypass
            },
            client_connected: false,
            generation: 0,
        },
        hardware_bit_depth: config.default_hardware_bit_depth,
        virtual_connected: has_virtual,
        status_note: initial_note,
    }));

    let (cmd_tx, cmd_rx) = mpsc::channel::<EngineCommand>();

    let pipe_shutdown = Arc::clone(&shutdown_requested);
    let pipe_tx = cmd_tx.clone();
    let _pipe_thread = thread::spawn(move || {
        let server = WindowsControlPipeServer::new(DEFAULT_CONTROL_PIPE_NAME);
        while !pipe_shutdown.load(Ordering::Acquire) && !CTRL_SHUTDOWN.load(Ordering::Acquire) {
            let Ok(mut conn) = server.accept() else {
                thread::sleep(Duration::from_millis(50));
                continue;
            };
            append_host_log("ipc client connected");
            loop {
                match conn.recv_request() {
                    Ok(request) => {
                        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
                        if pipe_tx
                            .send(EngineCommand::Control {
                                request,
                                reply: reply_tx,
                            })
                            .is_err()
                        {
                            append_host_log("ipc control channel closed by audio thread");
                            break;
                        }
                        if let Ok(response) = reply_rx.recv()
                            && conn.send_response(&response).is_err()
                        {
                            append_host_log("ipc send_response failed");
                            break;
                        }
                    }
                    Err(TransportError::Disconnected) | Err(_) => {
                        append_host_log("ipc client disconnected");
                        let _ = pipe_tx.send(EngineCommand::ClientDisconnected);
                        break;
                    }
                }
            }
        }
    });

    let audio_shutdown = Arc::clone(&shutdown_requested);
    let audio_snapshot = Arc::clone(&snapshot);
    let engine_config = config.to_engine_config();
    let initial_gain = config.to_gain_config();
    let initial_bits = config.default_hardware_bit_depth;
    let physical_id = selected.physical_id;
    let virtual_id = selected.virtual_id;
    let audio_thread = thread::spawn(move || -> Result<(), String> {
        let _mmcss = MmcssGuard::enter_pro_audio();
        let backend = WasapiAudioBackend::new(physical_id, virtual_id, initial_bits)
            .map_err(|err| err.to_string())?;
        let mut engine =
            DacLockEngine::new(backend, engine_config).map_err(|err| err.to_string())?;
        let _ = engine.set_gain_and_ducking(initial_gain);
        if engine.backend().virtual_device_id().is_none() {
            let _ = engine.set_mode(OperatingMode::GamingBypass);
        }
        let mut pcm_buf = vec![0i32; MAX_AUDIO_BLOCK_SAMPLES].into_boxed_slice();
        let mut last_ui_sync = Instant::now();

        while !audio_shutdown.load(Ordering::Acquire) && !CTRL_SHUTDOWN.load(Ordering::Acquire) {
            while let Ok(cmd) = cmd_rx.try_recv() {
                match cmd {
                    EngineCommand::Control { request, reply } => {
                        let resp = handle_control_request(&mut engine, request);
                        let _ = reply.send(resp);
                    }
                    EngineCommand::Ui(ui_cmd) => match ui_cmd {
                        UiCommand::ApplyDevices {
                            physical_id,
                            virtual_id,
                            default_rate_hz,
                            default_bit_depth,
                            auto_route,
                        } => {
                            let has_v = virtual_id.is_some();
                            let _ = engine.set_mode(OperatingMode::GamingBypass);
                            engine.set_auto_route_default_device(auto_route);
                            engine
                                .backend_mut()
                                .set_preferred_bit_depth(default_bit_depth);
                            match engine
                                .backend_mut()
                                .reconfigure_devices(physical_id, virtual_id)
                            {
                                Ok(()) => {
                                    let active_bits = engine.backend().active_bit_depth();
                                    let s = strings(active_lang);
                                    if let Err(err) =
                                        engine.set_default_hardware_rate(default_rate_hz)
                                    {
                                        update_snapshot(
                                            &audio_snapshot,
                                            engine.signal_path(),
                                            active_bits,
                                            has_v,
                                            Some(&format!("{}{err}", s.note_rate_failed)),
                                        );
                                    } else if has_v {
                                        match engine.set_mode(OperatingMode::SilentBypassBitPerfect)
                                        {
                                            Ok(state) => update_snapshot(
                                                &audio_snapshot,
                                                state,
                                                engine.backend().active_bit_depth(),
                                                true,
                                                Some(s.note_applied_active),
                                            ),
                                            Err(err) => update_snapshot(
                                                &audio_snapshot,
                                                engine.signal_path(),
                                                active_bits,
                                                true,
                                                Some(&format!("{}{err}", s.note_exclusive_failed)),
                                            ),
                                        }
                                    } else {
                                        update_snapshot(
                                            &audio_snapshot,
                                            engine.signal_path(),
                                            active_bits,
                                            false,
                                            Some(s.note_applied_standby),
                                        );
                                    }
                                }
                                Err(err) => {
                                    let s = strings(active_lang);
                                    update_snapshot(
                                        &audio_snapshot,
                                        engine.signal_path(),
                                        engine.backend().active_bit_depth(),
                                        false,
                                        Some(&format!("{}{err}", s.note_device_switch_failed)),
                                    );
                                }
                            }
                        }
                        UiCommand::SetMode(mode) => {
                            let _ = engine.set_mode(mode);
                            let s = strings(active_lang);
                            update_snapshot(
                                &audio_snapshot,
                                engine.signal_path(),
                                engine.backend().active_bit_depth(),
                                engine.backend().virtual_device_id().is_some(),
                                Some(s.note_mode_updated),
                            );
                        }
                        UiCommand::SetGain(gain) => {
                            let _ = engine.set_gain_and_ducking(gain);
                        }
                        UiCommand::SetSystemLoudnessEq(mode) => {
                            engine.set_system_loudness_eq(mode);
                        }
                        UiCommand::SetLanguage(lang) => {
                            active_lang = lang;
                            let s = strings(active_lang);
                            let note = if engine.backend().virtual_device_id().is_some() {
                                s.note_ready_auto
                            } else {
                                s.note_missing_virtual
                            };
                            update_snapshot(
                                &audio_snapshot,
                                engine.signal_path(),
                                engine.backend().active_bit_depth(),
                                engine.backend().virtual_device_id().is_some(),
                                Some(note),
                            );
                        }
                    },
                    EngineCommand::ClientDisconnected => {
                        let _ = engine.on_client_disconnected();
                    }
                }
            }

            let sp = engine.signal_path();
            if sp.operating_mode == OperatingMode::GamingBypass {
                thread::sleep(Duration::from_millis(25));
            } else {
                let block_len = select_block_samples(engine.backend().exclusive_block_samples());
                let active_primary = sp.client_connected && !engine.is_paused();
                read_primary_block(
                    &mut ring_consumer,
                    &mut pcm_buf[..block_len],
                    active_primary,
                );
                if let Err(err) = engine.process_block(&pcm_buf[..block_len]) {
                    append_host_log(&format!("render error: {err}"));
                    let s = strings(active_lang);
                    update_snapshot(
                        &audio_snapshot,
                        engine.signal_path(),
                        engine.backend().active_bit_depth(),
                        engine.backend().virtual_device_id().is_some(),
                        Some(&format!("{}{err}", s.note_render_error)),
                    );
                    thread::sleep(Duration::from_millis(50));
                }
            }

            if last_ui_sync.elapsed() >= Duration::from_millis(250) {
                update_snapshot(
                    &audio_snapshot,
                    engine.signal_path(),
                    engine.backend().active_bit_depth(),
                    engine.backend().virtual_device_id().is_some(),
                    None,
                );
                last_ui_sync = Instant::now();
            }
        }

        let _ = engine.shutdown();
        Ok(())
    });

    let (ui_tx, ui_rx) = mpsc::channel::<UiCommand>();
    let forward_tx = cmd_tx.clone();
    let _ui_bridge = thread::spawn(move || {
        while let Ok(cmd) = ui_rx.recv() {
            if forward_tx.send(EngineCommand::Ui(cmd)).is_err() {
                break;
            }
        }
    });

    let ui_result = run_control_panel(
        config,
        ui_tx,
        snapshot,
        Arc::clone(&shutdown_requested),
        show_panel_on_start,
    );
    append_host_log("control panel loop exited, shutting down");
    shutdown_requested.store(true, Ordering::Release);
    let audio_result = audio_thread
        .join()
        .map_err(|_| "audio host thread panicked".to_string())?;
    if let Err(ref err) = audio_result {
        append_host_log(&format!("audio thread exited with error: {err}"));
    }

    drop(ring_host);
    ui_result.map_err(|err| err.to_string())?;
    audio_result
}
