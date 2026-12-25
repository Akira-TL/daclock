use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use daclock_ipc::{GainConfig, OperatingMode, SignalPathState};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_WINDOW, CreateFontW, DeleteObject, FONT_CHARSET, FONT_CLIP_PRECISION,
    FONT_OUTPUT_PRECISION, FONT_QUALITY, FW_NORMAL, GetStockObject, HBRUSH, HDC, HFONT, HGDIOBJ,
    SetBkMode, TRANSPARENT, WHITE_BRUSH,
};
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TBM_SETPOS, TBM_SETRANGE,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_SETCHECK, CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL,
    ChangeWindowMessageFilterEx, CreateWindowExW, MSGFLT_ALLOW,
    DefWindowProcW, DispatchMessageW, GWLP_USERDATA, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, HICON, HMENU, ICON_BIG, ICON_SMALL, KillTimer, MSG, PostQuitMessage,
    RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_RESTORE, SW_SHOW, SendMessageW,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, ShowWindow, TranslateMessage,
    WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_HSCROLL, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WM_SETICON, WM_TIMER, WNDCLASSW,
    WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};
use windows::core::PCWSTR;

use crate::host_config::HostConfig;
use crate::i18n::{ResolvedLang, UiLanguage, mode_label, strings};
use crate::loudness::{LoudnessEqConfig, LoudnessPreset};
use crate::platform_win::panel_layout::{
    ID_BTN_APPLY, ID_BTN_CHECK_UPDATE, ID_BTN_DOWNLOAD_VBCABLE, ID_BTN_HIDE_TO_BG, ID_BTN_QUIT_APP,
    ID_BTN_REFRESH, ID_CHECK_DUCKING, ID_CHECK_HIDE_TRAY, ID_CHECK_START_MINIMIZED,
    ID_COMBO_LANGUAGE, ID_COMBO_LOUDNESS, ID_COMBO_PHYSICAL, ID_RADIO_AUTO, ID_RADIO_FOCUS,
    ID_RADIO_GAMING, PanelControls, create_panel_controls,
};
use crate::platform_win::wasapi::{
    EndpointInfo, ExclusiveFormatOption, enumerate_render_endpoints, probe_device_exclusive_formats,
};
use crate::platform_win::win32_ui::{
    TrayMenuItem, confirm_yes_no, fill_tip, is_checked, load_app_icon, open_url,
    open_vbcable_download, set_window_text, show_info_dialog, show_tray_menu, to_wide_null,
};
use crate::updater::{APP_VERSION, UpdateCheckOutcome, check_latest_release};

pub const PANEL_CLASS_NAME: &str = "DacLockControlPanelClass";
pub const WM_SHOW_PANEL: u32 = WM_APP + 2;
pub const WM_QUIT_HOST: u32 = WM_APP + 3;

const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const TIMER_REFRESH_ID: usize = 1;
const TIMER_REFRESH_MS: u32 = 300;
const TRAY_UID: u32 = 1;

const CMD_TRAY_SHOW: usize = 1000;
const CMD_MODE_AUTO: usize = 1001;
const CMD_MODE_FOCUS: usize = 1002;
const CMD_MODE_GAMING: usize = 1003;
const CMD_TRAY_HIDE_ICON: usize = 1010;
const CMD_TRAY_CHECK_UPDATE: usize = 1012;
const CMD_TRAY_SWITCH_LANG: usize = 1011;
const CMD_EXIT: usize = 1099;

const WINDOW_W: i32 = 640;
const WINDOW_H: i32 = 772;
const BST_CHECKED_VAL: usize = 1;
const CBN_SELCHANGE_CODE: usize = 1;
const TBM_GETPOS: u32 = 0x0400;

pub enum UiCommand {
    ApplyDevices {
        physical_id: String,
        virtual_id: Option<String>,
        default_rate_hz: u32,
        default_bit_depth: u16,
        auto_route: bool,
    },
    SetMode(OperatingMode),
    SetGain(GainConfig),
    SetSystemLoudnessEq(LoudnessEqConfig),
    SetLanguage(ResolvedLang),
}

pub struct UiSnapshot {
    pub signal_path: SignalPathState,
    pub hardware_bit_depth: u16,
    pub virtual_connected: bool,
    pub status_note: String,
}

struct PanelState {
    cmd_tx: mpsc::Sender<UiCommand>,
    snapshot: Arc<Mutex<UiSnapshot>>,
    shutdown_requested: Arc<AtomicBool>,
    config: HostConfig,
    lang: ResolvedLang,
    tray_icon_visible: bool,
    tray_icon: HICON,
    endpoints: Vec<EndpointInfo>,
    supported_formats: Vec<ExclusiveFormatOption>,
    font: HFONT,
    ui: PanelControls,
}

fn build_notify_icon_data(hwnd: HWND, icon: HICON, lang: ResolvedLang) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: icon,
        ..Default::default()
    };
    fill_tip(&mut nid.szTip, strings(lang).tray_tooltip);
    nid
}

fn sync_tray_icon(hwnd: HWND, state: &mut PanelState, show_icon: bool) {
    let nid = build_notify_icon_data(hwnd, state.tray_icon, state.lang);
    unsafe {
        if show_icon && !state.tray_icon_visible {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
            state.tray_icon_visible = true;
        } else if !show_icon && state.tray_icon_visible {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            state.tray_icon_visible = false;
        } else if show_icon && state.tray_icon_visible {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

fn render_status_fields(state: &PanelState, snap: &UiSnapshot) {
    let s = strings(state.lang);
    let sp = &snap.signal_path;
    let downsample = if sp.integer_downsampled {
        s.status_integer_downsample
    } else {
        ""
    };
    let source_desc = match sp.source_format {
        Some(fmt) => format!(
            "{} Hz / {:?} / {} {}",
            fmt.sample_rate_hz, fmt.bit_depth, fmt.channels, s.status_channels_unit
        ),
        None => s.status_standby_src.to_string(),
    };
    let virtual_tag = if snap.virtual_connected {
        s.status_virtual_ready
    } else {
        s.status_virtual_missing
    };
    set_window_text(
        state.ui.status_mode_hwnd,
        &format!(
            "{}{}  |  {}",
            s.status_mode_prefix,
            mode_label(state.lang, sp.operating_mode, snap.virtual_connected),
            virtual_tag
        ),
    );
    set_window_text(
        state.ui.status_hw_hwnd,
        &format!(
            "{}{} Hz / {}-bit{}",
            s.status_hw_prefix, sp.hardware_sample_rate_hz, snap.hardware_bit_depth, downsample
        ),
    );
    set_window_text(
        state.ui.status_src_hwnd,
        &format!("{}{source_desc}", s.status_src_prefix),
    );
    set_window_text(
        state.ui.status_note_hwnd,
        &format!("{}{}", s.status_note_prefix, snap.status_note),
    );
}

fn populate_language_combo(state: &PanelState) {
    let s = strings(state.lang);
    unsafe {
        SendMessageW(state.ui.language_combo, CB_RESETCONTENT, None, None);
    }
    for label in [s.lang_auto, s.lang_zh, s.lang_en] {
        let wide = to_wide_null(label);
        unsafe {
            SendMessageW(
                state.ui.language_combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide.as_ptr() as isize)),
            );
        }
    }
    let idx = match state.config.language {
        UiLanguage::Auto => 0usize,
        UiLanguage::ZhCn => 1usize,
        UiLanguage::EnUs => 2usize,
    };
    unsafe {
        SendMessageW(
            state.ui.language_combo,
            CB_SETCURSEL,
            Some(WPARAM(idx)),
            None,
        );
    }
}

fn sync_loudness_sliders(ui: &PanelControls, cfg: LoudnessEqConfig) {
    let target_pos = (cfg.target_lufs.round() as i32 + 28).clamp(0, 20);
    let boost_pos = (cfg.max_boost_db.round() as i32).clamp(0, 24);
    let comp_pos = ((cfg.compression_ratio * 10.0).round() as i32 - 10).clamp(0, 50);
    let rel_pos = (((cfg.release_ms - 50.0) / 10.0).round() as i32).clamp(0, 75);
    unsafe {
        SendMessageW(
            ui.loud_target_slider,
            TBM_SETPOS,
            Some(WPARAM(1)),
            Some(LPARAM(target_pos as isize)),
        );
        SendMessageW(
            ui.loud_boost_slider,
            TBM_SETPOS,
            Some(WPARAM(1)),
            Some(LPARAM(boost_pos as isize)),
        );
        SendMessageW(
            ui.loud_comp_slider,
            TBM_SETPOS,
            Some(WPARAM(1)),
            Some(LPARAM(comp_pos as isize)),
        );
        SendMessageW(
            ui.loud_release_slider,
            TBM_SETPOS,
            Some(WPARAM(1)),
            Some(LPARAM(rel_pos as isize)),
        );
    }
    set_window_text(ui.loud_target_val, &format!("{:.0} LUFS", cfg.target_lufs));
    set_window_text(ui.loud_boost_val, &format!("+{:.0} dB", cfg.max_boost_db));
    set_window_text(ui.loud_comp_val, &format!("{:.1}:1", cfg.compression_ratio));
    set_window_text(ui.loud_release_val, &format!("{:.0} ms", cfg.release_ms));
}

fn send_loudness_slider_update(state: &mut PanelState) {
    let target_pos =
        unsafe { SendMessageW(state.ui.loud_target_slider, TBM_GETPOS, None, None).0 as i32 };
    let boost_pos =
        unsafe { SendMessageW(state.ui.loud_boost_slider, TBM_GETPOS, None, None).0 as i32 };
    let comp_pos =
        unsafe { SendMessageW(state.ui.loud_comp_slider, TBM_GETPOS, None, None).0 as i32 };
    let rel_pos =
        unsafe { SendMessageW(state.ui.loud_release_slider, TBM_GETPOS, None, None).0 as i32 };
    let next = LoudnessEqConfig {
        enabled: true,
        preset: LoudnessPreset::Custom,
        target_lufs: (target_pos - 28) as f32,
        max_boost_db: boost_pos as f32,
        compression_ratio: (comp_pos + 10) as f32 / 10.0,
        release_ms: 50.0 + (rel_pos as f32) * 10.0,
        ceiling_dbfs: state.config.system_loudness_eq.ceiling_dbfs,
    }
    .sanitized();
    state.config.system_loudness_eq = next;
    set_window_text(
        state.ui.loud_target_val,
        &format!("{:.0} LUFS", next.target_lufs),
    );
    set_window_text(
        state.ui.loud_boost_val,
        &format!("+{:.0} dB", next.max_boost_db),
    );
    set_window_text(
        state.ui.loud_comp_val,
        &format!("{:.1}:1", next.compression_ratio),
    );
    set_window_text(
        state.ui.loud_release_val,
        &format!("{:.0} ms", next.release_ms),
    );
    unsafe {
        SendMessageW(
            state.ui.loudness_combo,
            CB_SETCURSEL,
            Some(WPARAM(LoudnessPreset::Custom.to_index())),
            None,
        );
    }
    let _ = state.config.save_default();
    let _ = state.cmd_tx.send(UiCommand::SetSystemLoudnessEq(next));
}

fn populate_loudness_combo(state: &PanelState) {
    let s = strings(state.lang);
    unsafe {
        SendMessageW(state.ui.loudness_combo, CB_RESETCONTENT, None, None);
    }
    for label in [
        s.loudness_off,
        s.loudness_media,
        s.loudness_gaming,
        s.loudness_night,
        s.loudness_custom,
    ] {
        let wide = to_wide_null(label);
        unsafe {
            SendMessageW(
                state.ui.loudness_combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide.as_ptr() as isize)),
            );
        }
    }
    let idx = if state.config.system_loudness_eq.enabled {
        state.config.system_loudness_eq.preset.to_index()
    } else {
        0
    };
    unsafe {
        SendMessageW(
            state.ui.loudness_combo,
            CB_SETCURSEL,
            Some(WPARAM(idx)),
            None,
        );
    }
}

fn apply_language_texts(hwnd: HWND, state: &mut PanelState) {
    let s = strings(state.lang);
    let ui = &state.ui;
    set_window_text(hwnd, &format!("{} (v{APP_VERSION})", s.window_title));
    set_window_text(ui.group_status, s.group_status);
    set_window_text(ui.group_devices, s.group_devices);
    set_window_text(ui.lbl_physical, s.label_physical_dac);
    set_window_text(ui.lbl_virtual, s.label_virtual_cable);
    set_window_text(ui.lbl_format, s.label_default_format);
    set_window_text(ui.auto_route_check, s.check_auto_route);
    set_window_text(ui.btn_refresh, s.btn_refresh);
    set_window_text(ui.btn_apply, s.btn_apply);
    set_window_text(ui.btn_vbcable, s.btn_download_vbcable);
    set_window_text(ui.group_mode, s.group_mode);
    set_window_text(ui.radio_auto, s.radio_auto);
    set_window_text(ui.radio_focus, s.radio_focus);
    set_window_text(ui.radio_gaming, s.radio_gaming);
    set_window_text(ui.group_mixer, s.group_mixer);
    set_window_text(ui.lbl_primary_gain, s.label_primary_gain);
    set_window_text(ui.lbl_system_gain, s.label_system_gain);
    set_window_text(ui.ducking_check, s.check_ducking);
    set_window_text(ui.lbl_loudness, s.label_loudness_eq);
    set_window_text(ui.lbl_loud_target, s.label_loudness_target);
    set_window_text(ui.lbl_loud_boost, s.label_loudness_boost);
    set_window_text(ui.lbl_loud_comp, s.label_loudness_comp);
    set_window_text(ui.lbl_loud_release, s.label_loudness_release);
    set_window_text(ui.group_bg, s.group_background);
    set_window_text(ui.hide_tray_check, s.check_hide_tray);
    set_window_text(ui.start_min_check, s.check_start_minimized);
    set_window_text(ui.lbl_language, s.label_language);
    set_window_text(ui.btn_check_update, s.btn_check_update);
    set_window_text(ui.btn_hide_to_bg, s.btn_hide_to_bg);
    set_window_text(ui.btn_quit_app, s.btn_quit_app);
    populate_loudness_combo(state);
    populate_language_combo(state);
    populate_device_combos(state);
    sync_tray_icon(hwnd, state, !state.config.hide_tray_icon);
    if let Ok(snap) = state.snapshot.try_lock() {
        render_status_fields(state, &snap);
    }
}

fn populate_format_combo(state: &mut PanelState) {
    unsafe {
        SendMessageW(state.ui.format_combo, CB_RESETCONTENT, None, None);
    }
    state.supported_formats.clear();
    let p_sel = unsafe { SendMessageW(state.ui.physical_combo, CB_GETCURSEL, None, None).0 };
    if p_sel < 0 || (p_sel as usize) >= state.endpoints.len() {
        return;
    }
    let formats = probe_device_exclusive_formats(&state.endpoints[p_sel as usize].id);
    state.supported_formats = if formats.is_empty() {
        vec![ExclusiveFormatOption {
            sample_rate_hz: 48_000,
            bit_depth: 32,
        }]
    } else {
        formats
    };
    let mut exact_idx: Option<usize> = None;
    let mut rate_idx: Option<usize> = None;
    for (idx, fmt) in state.supported_formats.iter().enumerate() {
        let label = to_wide_null(&format!(
            "{} Hz / {}-bit",
            fmt.sample_rate_hz, fmt.bit_depth
        ));
        unsafe {
            SendMessageW(
                state.ui.format_combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(label.as_ptr() as isize)),
            );
        }
        if fmt.sample_rate_hz == state.config.default_hardware_rate_hz {
            if fmt.bit_depth == state.config.default_hardware_bit_depth {
                exact_idx = Some(idx);
            } else if rate_idx.is_none() {
                rate_idx = Some(idx);
            }
        }
    }
    let selected_idx = exact_idx.or(rate_idx).unwrap_or(0);
    unsafe {
        SendMessageW(
            state.ui.format_combo,
            CB_SETCURSEL,
            Some(WPARAM(selected_idx)),
            None,
        );
    }
}

fn populate_device_combos(state: &mut PanelState) {
    state.endpoints = enumerate_render_endpoints().unwrap_or_default();
    unsafe {
        SendMessageW(state.ui.physical_combo, CB_RESETCONTENT, None, None);
        SendMessageW(state.ui.virtual_combo, CB_RESETCONTENT, None, None);
    }

    let none_label = to_wide_null(strings(state.lang).virtual_none_option);
    unsafe {
        SendMessageW(
            state.ui.virtual_combo,
            CB_ADDSTRING,
            None,
            Some(LPARAM(none_label.as_ptr() as isize)),
        );
    }

    let mut physical_idx: usize = 0;
    let mut virtual_idx: usize = 0;
    let hint_lower = state.config.virtual_device_hint.to_lowercase();

    for (idx, ep) in state.endpoints.iter().enumerate() {
        let wide_name = to_wide_null(&ep.friendly_name);
        unsafe {
            SendMessageW(
                state.ui.physical_combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide_name.as_ptr() as isize)),
            );
            SendMessageW(
                state.ui.virtual_combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide_name.as_ptr() as isize)),
            );
        }
        if state.config.physical_device_id.as_deref() == Some(ep.id.as_str()) {
            physical_idx = idx;
        }
        if state.config.virtual_device_id.as_deref() == Some(ep.id.as_str())
            || (virtual_idx == 0 && ep.friendly_name.to_lowercase().contains(&hint_lower))
        {
            virtual_idx = idx + 1;
        }
    }

    unsafe {
        if !state.endpoints.is_empty() {
            SendMessageW(
                state.ui.physical_combo,
                CB_SETCURSEL,
                Some(WPARAM(physical_idx)),
                None,
            );
        }
        SendMessageW(
            state.ui.virtual_combo,
            CB_SETCURSEL,
            Some(WPARAM(virtual_idx)),
            None,
        );
    }
    populate_format_combo(state);
}

fn sync_mode_radios(state: &PanelState, mode: OperatingMode) {
    let (a, f, g) = match mode {
        OperatingMode::FocusExclusive => (0, BST_CHECKED_VAL, 0),
        OperatingMode::GamingBypass => (0, 0, BST_CHECKED_VAL),
        OperatingMode::SilentBypassBitPerfect | OperatingMode::SoftLimitedMixing => {
            (BST_CHECKED_VAL, 0, 0)
        }
    };
    unsafe {
        SendMessageW(state.ui.radio_auto, BM_SETCHECK, Some(WPARAM(a)), None);
        SendMessageW(state.ui.radio_focus, BM_SETCHECK, Some(WPARAM(f)), None);
        SendMessageW(state.ui.radio_gaming, BM_SETCHECK, Some(WPARAM(g)), None);
    }
}

fn send_gain_update(state: &mut PanelState) {
    let primary_pos =
        unsafe { SendMessageW(state.ui.primary_slider, TBM_GETPOS, None, None).0 as i32 };
    let system_pos =
        unsafe { SendMessageW(state.ui.system_slider, TBM_GETPOS, None, None).0 as i32 };
    let primary_db = (primary_pos - 24) as f32;
    let system_db = (system_pos - 36) as f32;
    let ducking = is_checked(state.ui.ducking_check);

    state.config.primary_gain_db = primary_db;
    state.config.system_gain_db = system_db;
    state.config.ducking_enabled = ducking;
    let _ = state.config.save_default();

    set_window_text(state.ui.primary_label, &format!("{primary_db:>3.0} dB"));
    set_window_text(state.ui.system_label, &format!("{system_db:>3.0} dB"));
    let _ = state
        .cmd_tx
        .send(UiCommand::SetGain(state.config.to_gain_config()));
}

fn apply_selected_devices(state: &mut PanelState) {
    let p_sel = unsafe { SendMessageW(state.ui.physical_combo, CB_GETCURSEL, None, None).0 };
    let v_sel = unsafe { SendMessageW(state.ui.virtual_combo, CB_GETCURSEL, None, None).0 };
    if p_sel < 0 || (p_sel as usize) >= state.endpoints.len() {
        return;
    }
    let physical_id = state.endpoints[p_sel as usize].id.clone();
    let virtual_id = if v_sel > 0 && ((v_sel - 1) as usize) < state.endpoints.len() {
        Some(state.endpoints[(v_sel - 1) as usize].id.clone())
    } else {
        None
    };
    let f_sel = unsafe { SendMessageW(state.ui.format_combo, CB_GETCURSEL, None, None).0 };
    let (default_rate_hz, default_bit_depth) =
        if f_sel >= 0 && (f_sel as usize) < state.supported_formats.len() {
            let fmt = state.supported_formats[f_sel as usize];
            (fmt.sample_rate_hz, fmt.bit_depth)
        } else {
            (
                state.config.default_hardware_rate_hz,
                state.config.default_hardware_bit_depth,
            )
        };
    let auto_route = is_checked(state.ui.auto_route_check);

    state.config.physical_device_id = Some(physical_id.clone());
    state.config.virtual_device_id = virtual_id.clone();
    state.config.default_hardware_rate_hz = default_rate_hz;
    state.config.default_hardware_bit_depth = default_bit_depth;
    state.config.auto_route_default_device = auto_route;
    let _ = state.config.save_default();

    let _ = state.cmd_tx.send(UiCommand::ApplyDevices {
        physical_id,
        virtual_id,
        default_rate_hz,
        default_bit_depth,
        auto_route,
    });
}

fn set_hide_tray_icon(hwnd: HWND, state: &mut PanelState, hide: bool, from_tray_menu: bool) {
    state.config.hide_tray_icon = hide;
    let _ = state.config.save_default();
    let check_val = if hide { BST_CHECKED_VAL } else { 0 };
    unsafe {
        SendMessageW(
            state.ui.hide_tray_check,
            BM_SETCHECK,
            Some(WPARAM(check_val)),
            None,
        );
    }
    sync_tray_icon(hwnd, state, !hide);
    if hide {
        let s = strings(state.lang);
        if let Ok(mut snap) = state.snapshot.try_lock() {
            snap.status_note = s.note_hidden_tray_hint.to_string();
        }
        if from_tray_menu {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            show_info_dialog(hwnd, s.hide_tray_dialog_title, s.hide_tray_dialog_body);
        }
    }
}

fn switch_language(hwnd: HWND, state: &mut PanelState, next_pref: UiLanguage) {
    state.config.language = next_pref;
    state.lang = next_pref.resolve();
    let _ = state.config.save_default();
    let _ = state.cmd_tx.send(UiCommand::SetLanguage(state.lang));
    apply_language_texts(hwnd, state);
}

unsafe fn open_tray_context_menu(hwnd: HWND, state: &PanelState) {
    let s = strings(state.lang);
    let (mode, rate_hz, bits, virtual_ok) = state
        .snapshot
        .try_lock()
        .map(|snap| {
            (
                snap.signal_path.operating_mode,
                snap.signal_path.hardware_sample_rate_hz,
                snap.hardware_bit_depth,
                snap.virtual_connected,
            )
        })
        .unwrap_or((
            OperatingMode::SilentBypassBitPerfect,
            state.config.default_hardware_rate_hz,
            state.config.default_hardware_bit_depth,
            state.config.virtual_device_id.is_some(),
        ));
    let is_auto = matches!(
        mode,
        OperatingMode::SilentBypassBitPerfect | OperatingMode::SoftLimitedMixing
    );
    let header = format!(
        "DacLock v{APP_VERSION} · {} Hz / {}-bit · {}",
        rate_hz,
        bits,
        mode_label(state.lang, mode, virtual_ok)
    );
    let items = [
        TrayMenuItem::Header(header),
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            id: CMD_TRAY_SHOW,
            label: s.tray_open_panel.to_string(),
            checked: false,
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            id: CMD_MODE_AUTO,
            label: s.tray_mode_auto.to_string(),
            checked: is_auto,
        },
        TrayMenuItem::Action {
            id: CMD_MODE_FOCUS,
            label: s.tray_mode_focus.to_string(),
            checked: mode == OperatingMode::FocusExclusive,
        },
        TrayMenuItem::Action {
            id: CMD_MODE_GAMING,
            label: s.tray_mode_gaming.to_string(),
            checked: mode == OperatingMode::GamingBypass,
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            id: CMD_TRAY_HIDE_ICON,
            label: s.tray_hide_icon.to_string(),
            checked: state.config.hide_tray_icon,
        },
        TrayMenuItem::Action {
            id: CMD_TRAY_CHECK_UPDATE,
            label: s.tray_check_update.to_string(),
            checked: false,
        },
        TrayMenuItem::Action {
            id: CMD_TRAY_SWITCH_LANG,
            label: s.tray_switch_lang.to_string(),
            checked: false,
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            id: CMD_EXIT,
            label: s.tray_exit.to_string(),
            checked: false,
        },
    ];
    unsafe { show_tray_menu(hwnd, &items) };
}

fn run_update_check_dialog(hwnd: HWND, lang: ResolvedLang) {
    let s = strings(lang);
    match check_latest_release() {
        Ok(UpdateCheckOutcome::UpdateAvailable(info)) => {
            let body = format!(
                "{}\n\nv{APP_VERSION} -> v{}",
                s.update_available_fmt, info.version
            );
            if confirm_yes_no(hwnd, s.update_dialog_title, &body) {
                open_url(hwnd, &info.download_url);
            }
        }
        Ok(UpdateCheckOutcome::UpToDate { current, .. }) => {
            let body = format!("{} (v{current})", s.update_up_to_date);
            show_info_dialog(hwnd, s.update_dialog_title, &body);
        }
        Err(err) => {
            let body = format!("{}{err}", s.update_failed_prefix);
            show_info_dialog(hwnd, s.update_dialog_title, &body);
        }
    }
}

fn handle_command(hwnd: HWND, state: &mut PanelState, cmd_id: usize) {
    match cmd_id {
        CMD_TRAY_SHOW => unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        },
        ID_BTN_REFRESH => populate_device_combos(state),
        ID_BTN_APPLY => apply_selected_devices(state),
        ID_BTN_DOWNLOAD_VBCABLE => open_vbcable_download(hwnd, state.lang),
        ID_BTN_CHECK_UPDATE | CMD_TRAY_CHECK_UPDATE => run_update_check_dialog(hwnd, state.lang),
        ID_BTN_HIDE_TO_BG => unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        },
        ID_RADIO_AUTO | CMD_MODE_AUTO => {
            sync_mode_radios(state, OperatingMode::SilentBypassBitPerfect);
            let _ = state
                .cmd_tx
                .send(UiCommand::SetMode(OperatingMode::SilentBypassBitPerfect));
        }
        ID_RADIO_FOCUS | CMD_MODE_FOCUS => {
            sync_mode_radios(state, OperatingMode::FocusExclusive);
            let _ = state
                .cmd_tx
                .send(UiCommand::SetMode(OperatingMode::FocusExclusive));
        }
        ID_RADIO_GAMING | CMD_MODE_GAMING => {
            sync_mode_radios(state, OperatingMode::GamingBypass);
            let _ = state
                .cmd_tx
                .send(UiCommand::SetMode(OperatingMode::GamingBypass));
        }
        ID_CHECK_DUCKING => send_gain_update(state),
        ID_CHECK_HIDE_TRAY => {
            let hide = is_checked(state.ui.hide_tray_check);
            set_hide_tray_icon(hwnd, state, hide, false);
        }
        CMD_TRAY_HIDE_ICON => {
            set_hide_tray_icon(hwnd, state, true, true);
        }
        ID_CHECK_START_MINIMIZED => {
            state.config.start_minimized = is_checked(state.ui.start_min_check);
            let _ = state.config.save_default();
        }
        CMD_TRAY_SWITCH_LANG => {
            let next = match state.lang {
                ResolvedLang::ZhCn => UiLanguage::EnUs,
                ResolvedLang::EnUs => UiLanguage::ZhCn,
            };
            switch_language(hwnd, state, next);
        }
        CMD_EXIT | ID_BTN_QUIT_APP => {
            state.shutdown_requested.store(true, Ordering::Release);
            unsafe { PostQuitMessage(0) };
        }
        _ => {}
    }
}

unsafe extern "system" fn panel_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PanelState;
    match msg {
        WM_SHOW_PANEL => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_QUIT_HOST => {
            if !state_ptr.is_null() {
                let state = unsafe { &mut *state_ptr };
                state.shutdown_requested.store(true, Ordering::Release);
            }
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_TRAY_CALLBACK => {
            let event = lparam.0 as u32;
            if event == WM_RBUTTONUP {
                if !state_ptr.is_null() {
                    let state = unsafe { &*state_ptr };
                    unsafe { open_tray_context_menu(hwnd, state) };
                }
            } else if event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            if !state_ptr.is_null() {
                let state = unsafe { &mut *state_ptr };
                let cmd_id = wparam.0 & 0xFFFF;
                let notify_code = (wparam.0 >> 16) & 0xFFFF;
                if cmd_id == ID_COMBO_PHYSICAL && notify_code == CBN_SELCHANGE_CODE {
                    populate_format_combo(state);
                } else if cmd_id == ID_COMBO_LOUDNESS && notify_code == CBN_SELCHANGE_CODE {
                    let sel = unsafe {
                        SendMessageW(state.ui.loudness_combo, CB_GETCURSEL, None, None).0
                    };
                    if sel >= 0 {
                        let preset = LoudnessPreset::from_index(sel as usize);
                        let next = if preset == LoudnessPreset::Custom {
                            LoudnessEqConfig {
                                enabled: true,
                                preset: LoudnessPreset::Custom,
                                ..state.config.system_loudness_eq
                            }
                            .sanitized()
                        } else {
                            LoudnessEqConfig::from_preset(preset)
                        };
                        state.config.system_loudness_eq = next;
                        sync_loudness_sliders(&state.ui, next);
                        let _ = state.config.save_default();
                        let _ = state.cmd_tx.send(UiCommand::SetSystemLoudnessEq(next));
                    }
                } else if cmd_id == ID_COMBO_LANGUAGE && notify_code == CBN_SELCHANGE_CODE {
                    let sel = unsafe {
                        SendMessageW(state.ui.language_combo, CB_GETCURSEL, None, None).0
                    };
                    let next = match sel {
                        1 => UiLanguage::ZhCn,
                        2 => UiLanguage::EnUs,
                        _ => UiLanguage::Auto,
                    };
                    switch_language(hwnd, state, next);
                } else {
                    handle_command(hwnd, state, cmd_id);
                }
            }
            LRESULT(0)
        }
        WM_HSCROLL => {
            if !state_ptr.is_null() {
                let state = unsafe { &mut *state_ptr };
                let src = HWND(lparam.0 as *mut std::ffi::c_void);
                if src == state.ui.loud_target_slider
                    || src == state.ui.loud_boost_slider
                    || src == state.ui.loud_comp_slider
                    || src == state.ui.loud_release_slider
                {
                    send_loudness_slider_update(state);
                } else {
                    send_gain_update(state);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if !state_ptr.is_null() {
                let state = unsafe { &mut *state_ptr };
                if let Ok(snap) = state.snapshot.try_lock() {
                    render_status_fields(state, &snap);
                }
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => unsafe {
            let hdc = HDC(wparam.0 as *mut _);
            SetBkMode(hdc, TRANSPARENT);
            let brush = GetStockObject(WHITE_BRUSH);
            LRESULT(brush.0 as isize)
        },
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_REFRESH_ID);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn run_control_panel(
    config: HostConfig,
    cmd_tx: mpsc::Sender<UiCommand>,
    snapshot: Arc<Mutex<UiSnapshot>>,
    shutdown_requested: Arc<AtomicBool>,
    show_panel_on_start: bool,
) -> windows::core::Result<()> {
    let icc = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES,
    };
    unsafe {
        let _ = InitCommonControlsEx(&icc);
    }

    let lang = config.language.resolve();
    let s = strings(lang);
    let class_name = to_wide_null(PANEL_CLASS_NAME);
    let window_title = to_wide_null(&format!("{} (v{APP_VERSION})", s.window_title));
    let font_face = to_wide_null("Microsoft YaHei UI");

    unsafe {
        let big_icon = load_app_icon(32);
        let small_icon = load_app_icon(16);
        let wnd_class = WNDCLASSW {
            lpfnWndProc: Some(panel_wnd_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hIcon: big_icon,
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as *mut _),
            ..Default::default()
        };
        RegisterClassW(&wnd_class);

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let pos_x = ((screen_w - WINDOW_W) / 2).max(40);
        let pos_y = ((screen_h - WINDOW_H) / 2).max(40);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(window_title.as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            pos_x,
            pos_y,
            WINDOW_W,
            WINDOW_H,
            None,
            Some(HMENU::default()),
            None,
            None,
        )?;

        let _ = ChangeWindowMessageFilterEx(hwnd, WM_SHOW_PANEL, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_QUIT_HOST, MSGFLT_ALLOW, None);

        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(big_icon.0 as isize)),
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(small_icon.0 as isize)),
        );

        let font = CreateFontW(
            -15,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            FONT_CHARSET(1),
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            FONT_QUALITY(0),
            0,
            PCWSTR(font_face.as_ptr()),
        );

        let ui = create_panel_controls(hwnd, font, s, &config);

        SendMessageW(
            ui.primary_slider,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(24 << 16)),
        );
        SendMessageW(
            ui.primary_slider,
            TBM_SETPOS,
            Some(WPARAM(1)),
            Some(LPARAM(
                (config.primary_gain_db.round() as i32 + 24).clamp(0, 24) as isize,
            )),
        );
        SendMessageW(
            ui.system_slider,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(36 << 16)),
        );
        SendMessageW(
            ui.system_slider,
            TBM_SETPOS,
            Some(WPARAM(1)),
            Some(LPARAM(
                (config.system_gain_db.round() as i32 + 36).clamp(0, 36) as isize,
            )),
        );
        SendMessageW(
            ui.loud_target_slider,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(20 << 16)),
        );
        SendMessageW(
            ui.loud_boost_slider,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(24 << 16)),
        );
        SendMessageW(
            ui.loud_comp_slider,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(50 << 16)),
        );
        SendMessageW(
            ui.loud_release_slider,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(75 << 16)),
        );
        sync_loudness_sliders(&ui, config.system_loudness_eq);
        if config.auto_route_default_device {
            SendMessageW(
                ui.auto_route_check,
                BM_SETCHECK,
                Some(WPARAM(BST_CHECKED_VAL)),
                None,
            );
        }
        if config.ducking_enabled {
            SendMessageW(
                ui.ducking_check,
                BM_SETCHECK,
                Some(WPARAM(BST_CHECKED_VAL)),
                None,
            );
        }
        if config.hide_tray_icon {
            SendMessageW(
                ui.hide_tray_check,
                BM_SETCHECK,
                Some(WPARAM(BST_CHECKED_VAL)),
                None,
            );
        }
        if config.start_minimized {
            SendMessageW(
                ui.start_min_check,
                BM_SETCHECK,
                Some(WPARAM(BST_CHECKED_VAL)),
                None,
            );
        }

        let initial_mode = snapshot
            .lock()
            .map(|snap| snap.signal_path.operating_mode)
            .unwrap_or(OperatingMode::SilentBypassBitPerfect);
        let start_hidden = !show_panel_on_start;
        let show_tray_initially = !config.hide_tray_icon;

        let mut panel_state = Box::new(PanelState {
            cmd_tx,
            snapshot,
            shutdown_requested,
            config,
            lang,
            tray_icon_visible: false,
            tray_icon: small_icon,
            endpoints: Vec::new(),
            supported_formats: Vec::new(),
            font,
            ui,
        });
        populate_loudness_combo(&panel_state);
        populate_language_combo(&panel_state);
        populate_device_combos(&mut panel_state);
        sync_mode_radios(&panel_state, initial_mode);
        if let Ok(snap) = panel_state.snapshot.try_lock() {
            render_status_fields(&panel_state, &snap);
        }
        sync_tray_icon(hwnd, &mut panel_state, show_tray_initially);

        let raw_state = Box::into_raw(panel_state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_state as isize);

        if !start_hidden {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        let _ = SetTimer(Some(hwnd), TIMER_REFRESH_ID, TIMER_REFRESH_MS, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let state_ref = &mut *raw_state;
        sync_tray_icon(hwnd, state_ref, false);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let recovered = Box::from_raw(raw_state);
        let _ = DeleteObject(HGDIOBJ(recovered.font.0));
    }
    Ok(())
}
