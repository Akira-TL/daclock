use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use daclock_ipc::{
    BitDepth, ControlRequest, ControlResponse, DEFAULT_CONTROL_PIPE_NAME,
    DEFAULT_RING_MAPPING_NAME, OperatingMode, StreamFormat, TransportError,
    WindowsControlPipeServer, WindowsSharedRingHost,
};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::core::BOOL;

use crate::engine::DacLockEngine;
use crate::host_config::HostConfig;
use crate::host_service::handle_control_request;
use crate::platform_win::policy_config;
use crate::platform_win::tray::{
    TRAY_MODE_AUTO, TRAY_MODE_FOCUS, TRAY_MODE_GAMING, TRAY_MODE_NONE, TraySignals, run_tray_loop,
};
use crate::platform_win::wasapi::{
    MmcssGuard, WasapiAudioBackend, default_render_endpoint_id, enumerate_render_endpoints,
};

static CTRL_SHUTDOWN: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> BOOL {
    CTRL_SHUTDOWN.store(true, Ordering::Release);
    BOOL(1)
}

enum EngineCommand {
    Control {
        request: ControlRequest,
        reply: mpsc::SyncSender<ControlResponse>,
    },
    ClientDisconnected,
}

struct SelectedEndpoints {
    physical_id: String,
    physical_name: String,
    virtual_id: Option<String>,
    virtual_name: Option<String>,
}

fn select_endpoints(config: &HostConfig) -> Result<SelectedEndpoints, String> {
    let endpoints = enumerate_render_endpoints().map_err(|err| err.to_string())?;
    let default_id = default_render_endpoint_id().map_err(|err| err.to_string())?;

    let virtual_ep = endpoints
        .iter()
        .find(|ep| {
            ep.friendly_name
                .to_lowercase()
                .contains(&config.virtual_device_hint.to_lowercase())
        })
        .map(|ep| (ep.id.clone(), ep.friendly_name.clone()));

    let virtual_id_ref = virtual_ep.as_ref().map(|(id, _)| id.as_str());
    let physical_ep = if let Some(hint) = config.physical_device_hint.as_deref() {
        endpoints
            .iter()
            .find(|ep| {
                ep.friendly_name
                    .to_lowercase()
                    .contains(&hint.to_lowercase())
            })
            .map(|ep| (ep.id.clone(), ep.friendly_name.clone()))
            .ok_or_else(|| format!("physical endpoint matching '{hint}' not found"))?
    } else {
        endpoints
            .iter()
            .find(|ep| Some(ep.id.as_str()) != virtual_id_ref && ep.id == default_id)
            .or_else(|| {
                endpoints
                    .iter()
                    .find(|ep| Some(ep.id.as_str()) != virtual_id_ref)
            })
            .map(|ep| (ep.id.clone(), ep.friendly_name.clone()))
            .ok_or_else(|| "no physical DAC render endpoint available".to_string())?
    };

    Ok(SelectedEndpoints {
        physical_id: physical_ep.0,
        physical_name: physical_ep.1,
        virtual_id: virtual_ep.as_ref().map(|(id, _)| id.clone()),
        virtual_name: virtual_ep.map(|(_, name)| name),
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

pub fn run_host(config: HostConfig) -> Result<(), String> {
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
    }
    let selected = select_endpoints(&config)?;
    let physical_id = selected.physical_id;
    let virtual_id = selected.virtual_id;
    println!("DacLock Audio Host starting...");
    println!("  Physical DAC: {}", selected.physical_name);
    match &selected.virtual_name {
        Some(vname) => println!("  Virtual Loopback: {vname}"),
        None => println!(
            "  Virtual Loopback: not found (hint '{}'); running without system loopback",
            config.virtual_device_hint
        ),
    }
    println!(
        "  Tray icon added to Windows notification area (right-click to switch mode or exit)."
    );
    install_panic_restore_hook(physical_id.clone(), config.auto_route_default_device);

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

    let signals = Arc::new(TraySignals::default());
    let (cmd_tx, cmd_rx) = mpsc::channel::<EngineCommand>();

    let pipe_signals = Arc::clone(&signals);
    let pipe_tx = cmd_tx.clone();
    let _pipe_thread = thread::spawn(move || {
        let server = WindowsControlPipeServer::new(DEFAULT_CONTROL_PIPE_NAME);
        while !pipe_signals.shutdown_requested.load(Ordering::Acquire)
            && !CTRL_SHUTDOWN.load(Ordering::Acquire)
        {
            let Ok(mut conn) = server.accept() else {
                thread::sleep(Duration::from_millis(50));
                continue;
            };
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
                            break;
                        }
                        if let Ok(response) = reply_rx.recv()
                            && conn.send_response(&response).is_err()
                        {
                            break;
                        }
                    }
                    Err(TransportError::Disconnected) | Err(_) => {
                        let _ = pipe_tx.send(EngineCommand::ClientDisconnected);
                        break;
                    }
                }
            }
        }
    });

    let audio_signals = Arc::clone(&signals);
    let engine_config = config.to_engine_config();
    let audio_thread = thread::spawn(move || -> Result<(), String> {
        let _mmcss = MmcssGuard::enter_pro_audio();
        let backend =
            WasapiAudioBackend::new(physical_id, virtual_id).map_err(|err| err.to_string())?;
        let mut engine =
            DacLockEngine::new(backend, engine_config).map_err(|err| err.to_string())?;
        let mut pcm_buf = vec![0i32; 960].into_boxed_slice();

        while !audio_signals.shutdown_requested.load(Ordering::Acquire)
            && !CTRL_SHUTDOWN.load(Ordering::Acquire)
        {
            let tray_mode = audio_signals
                .requested_mode
                .swap(TRAY_MODE_NONE, Ordering::AcqRel);
            match tray_mode {
                TRAY_MODE_AUTO => {
                    let _ = engine.set_mode(OperatingMode::SilentBypassBitPerfect);
                }
                TRAY_MODE_FOCUS => {
                    let _ = engine.set_mode(OperatingMode::FocusExclusive);
                }
                TRAY_MODE_GAMING => {
                    let _ = engine.set_mode(OperatingMode::GamingBypass);
                }
                _ => {}
            }

            while let Ok(cmd) = cmd_rx.try_recv() {
                match cmd {
                    EngineCommand::Control { request, reply } => {
                        let resp = handle_control_request(&mut engine, request);
                        let _ = reply.send(resp);
                    }
                    EngineCommand::ClientDisconnected => {
                        let _ = engine.on_client_disconnected();
                    }
                }
            }

            let outcome = ring_consumer.read(&mut pcm_buf);
            if outcome.read < pcm_buf.len() {
                pcm_buf[outcome.read..].fill(0);
            }
            let _ = engine.process_block(&pcm_buf);
        }

        let _ = engine.shutdown();
        Ok(())
    });

    let tray_result = run_tray_loop(Arc::clone(&signals));
    signals.shutdown_requested.store(true, Ordering::Release);
    let audio_result = audio_thread
        .join()
        .map_err(|_| "audio host thread panicked".to_string())?;

    drop(ring_host);
    tray_result.map_err(|err| err.to_string())?;
    audio_result
}
