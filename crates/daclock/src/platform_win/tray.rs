use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use daclock_ipc::{GainConfig, OperatingMode, SignalPathState};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, CreateFontW, DeleteObject, FONT_CHARSET, FONT_CLIP_PRECISION,
    FONT_OUTPUT_PRECISION, FONT_QUALITY, FW_NORMAL, HBRUSH, HFONT, HGDIOBJ,
};
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TBM_SETPOS, TBM_SETRANGE,
    TBS_AUTOTICKS, TRACKBAR_CLASSW,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_GROUPBOX,
    BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL, CBS_DROPDOWNLIST,
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW, GWLP_USERDATA,
    GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HMENU, IDI_APPLICATION,
    KillTimer, LoadIconW, MB_ICONINFORMATION, MB_OK, MF_STRING, MSG, MessageBoxW, PostQuitMessage,
    RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SendMessageW, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowTextW, ShowWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND,
    WM_DESTROY, WM_HSCROLL, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WM_SETFONT, WM_TIMER,
    WNDCLASSW, WS_CAPTION, WS_CHILD, WS_GROUP, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::PCWSTR;

use crate::host_config::HostConfig;
use crate::platform_win::wasapi::{
    EndpointInfo, enumerate_render_endpoints, probe_device_exclusive_rates,
};

const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const TIMER_REFRESH_ID: usize = 1;
const TIMER_REFRESH_MS: u32 = 300;
const TRAY_UID: u32 = 1;

const ID_STATUS_TEXT: usize = 2001;
const ID_COMBO_PHYSICAL: usize = 2002;
const ID_COMBO_VIRTUAL: usize = 2003;
const ID_COMBO_RATE: usize = 2008;
const ID_CHECK_AUTO_ROUTE: usize = 2004;
const ID_BTN_REFRESH: usize = 2005;
const ID_BTN_APPLY: usize = 2006;
const ID_BTN_DOWNLOAD_VBCABLE: usize = 2007;
const ID_RADIO_AUTO: usize = 2010;
const ID_RADIO_FOCUS: usize = 2011;
const ID_RADIO_GAMING: usize = 2012;
const ID_SLIDER_PRIMARY: usize = 2020;
const ID_LABEL_PRIMARY: usize = 2021;
const ID_SLIDER_SYSTEM: usize = 2022;
const ID_LABEL_SYSTEM: usize = 2023;
const ID_CHECK_DUCKING: usize = 2024;

const CMD_TRAY_SHOW: usize = 1000;
const CMD_MODE_AUTO: usize = 1001;
const CMD_MODE_FOCUS: usize = 1002;
const CMD_MODE_GAMING: usize = 1003;
const CMD_EXIT: usize = 1099;

const WINDOW_W: i32 = 560;
const WINDOW_H: i32 = 500;
const BST_CHECKED_VAL: usize = 1;
const CBN_SELCHANGE_CODE: usize = 1;
const TBM_GETPOS: u32 = 0x0400;
const VBCABLE_URL: &str = "https://vb-audio.com/Cable/";

pub enum UiCommand {
    ApplyDevices {
        physical_id: String,
        virtual_id: Option<String>,
        default_rate_hz: u32,
        auto_route: bool,
    },
    SetMode(OperatingMode),
    SetGain(GainConfig),
}

pub struct UiSnapshot {
    pub signal_path: SignalPathState,
    pub virtual_connected: bool,
    pub status_note: String,
}

struct PanelState {
    cmd_tx: mpsc::Sender<UiCommand>,
    snapshot: Arc<Mutex<UiSnapshot>>,
    shutdown_requested: Arc<AtomicBool>,
    config: HostConfig,
    endpoints: Vec<EndpointInfo>,
    supported_rates: Vec<u32>,
    font: HFONT,
    status_hwnd: HWND,
    physical_combo: HWND,
    virtual_combo: HWND,
    rate_combo: HWND,
    auto_route_check: HWND,
    radio_auto: HWND,
    radio_focus: HWND,
    radio_gaming: HWND,
    primary_slider: HWND,
    primary_label: HWND,
    system_slider: HWND,
    system_label: HWND,
    ducking_check: HWND,
}

fn to_wide_null(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

fn fill_tip(buf: &mut [u16; 128], text: &str) {
    let encoded: Vec<u16> = OsStr::new(text).encode_wide().collect();
    let count = encoded.len().min(buf.len() - 1);
    buf[..count].copy_from_slice(&encoded[..count]);
    buf[count] = 0;
}

fn set_window_text(hwnd: HWND, text: &str) {
    let wide = to_wide_null(text);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

fn apply_font(hwnd: HWND, font: HFONT) {
    unsafe {
        SendMessageW(
            hwnd,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
    }
}

struct Rect(i32, i32, i32, i32);

fn create_control(
    parent: HWND,
    class_name: &str,
    text: &str,
    style: WINDOW_STYLE,
    rect: Rect,
    id: usize,
    font: HFONT,
) -> HWND {
    let wide_class = to_wide_null(class_name);
    let wide_text = to_wide_null(text);
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(wide_class.as_ptr()),
            PCWSTR(wide_text.as_ptr()),
            WS_CHILD | WS_VISIBLE | style,
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            Some(parent),
            Some(HMENU(id as *mut _)),
            None,
            None,
        )
        .unwrap_or_default()
    };
    apply_font(hwnd, font);
    hwnd
}

fn mode_label(mode: OperatingMode, virtual_connected: bool) -> &'static str {
    match mode {
        OperatingMode::SilentBypassBitPerfect => "静音旁路直通（原码无损）",
        OperatingMode::SoftLimitedMixing => "防削波软限幅混音",
        OperatingMode::FocusExclusive => "专注免打扰模式（屏蔽系统声）",
        OperatingMode::GamingBypass => {
            if virtual_connected {
                "游戏直通模式（已释放独占）"
            } else {
                "安全待机（未接管独占，电脑正常出声）"
            }
        }
    }
}

fn format_status_text(snap: &UiSnapshot) -> String {
    let sp = &snap.signal_path;
    let source_desc = match sp.source_format {
        Some(fmt) => format!(
            "{} Hz / {:?} / {}ch",
            fmt.sample_rate_hz, fmt.bit_depth, fmt.channels
        ),
        None => "无活跃音乐客户端".to_string(),
    };
    let downsample = if sp.integer_downsampled {
        " [整数分频降级]"
    } else {
        ""
    };
    format!(
        "运行状态：{}   |   硬件独占：{} Hz{}\r\n音源实测：{}   |   虚拟声卡：{}\r\n提示：{}",
        mode_label(sp.operating_mode, snap.virtual_connected),
        sp.hardware_sample_rate_hz,
        downsample,
        source_desc,
        if snap.virtual_connected {
            "已就绪"
        } else {
            "未检测到（请先安装或选择）"
        },
        snap.status_note
    )
}

fn populate_device_combos(state: &mut PanelState) {
    state.endpoints = enumerate_render_endpoints().unwrap_or_default();
    unsafe {
        SendMessageW(state.physical_combo, CB_RESETCONTENT, None, None);
        SendMessageW(state.virtual_combo, CB_RESETCONTENT, None, None);
    }

    let none_label = to_wide_null("（未选择 / 安全待机，不拦截系统声音）");
    unsafe {
        SendMessageW(
            state.virtual_combo,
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
                state.physical_combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide_name.as_ptr() as isize)),
            );
            SendMessageW(
                state.virtual_combo,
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
                state.physical_combo,
                CB_SETCURSEL,
                Some(WPARAM(physical_idx)),
                None,
            );
        }
        SendMessageW(
            state.virtual_combo,
            CB_SETCURSEL,
            Some(WPARAM(virtual_idx)),
            None,
        );
    }
    populate_rate_combo(state);
}

fn populate_rate_combo(state: &mut PanelState) {
    unsafe {
        SendMessageW(state.rate_combo, CB_RESETCONTENT, None, None);
    }
    state.supported_rates.clear();
    let p_sel = unsafe { SendMessageW(state.physical_combo, CB_GETCURSEL, None, None).0 };
    if p_sel < 0 || (p_sel as usize) >= state.endpoints.len() {
        return;
    }
    let rates = probe_device_exclusive_rates(&state.endpoints[p_sel as usize].id);
    state.supported_rates = if rates.is_empty() {
        vec![48_000]
    } else {
        rates
    };
    let mut selected_idx = 0usize;
    for (idx, &rate) in state.supported_rates.iter().enumerate() {
        let label = to_wide_null(&format!("{rate} Hz"));
        unsafe {
            SendMessageW(
                state.rate_combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(label.as_ptr() as isize)),
            );
        }
        if rate == state.config.default_hardware_rate_hz {
            selected_idx = idx;
        }
    }
    unsafe {
        SendMessageW(
            state.rate_combo,
            CB_SETCURSEL,
            Some(WPARAM(selected_idx)),
            None,
        );
    }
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
        SendMessageW(state.radio_auto, BM_SETCHECK, Some(WPARAM(a)), None);
        SendMessageW(state.radio_focus, BM_SETCHECK, Some(WPARAM(f)), None);
        SendMessageW(state.radio_gaming, BM_SETCHECK, Some(WPARAM(g)), None);
    }
}

fn is_checked(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, BM_GETCHECK, None, None).0 as usize == BST_CHECKED_VAL }
}

fn send_gain_update(state: &mut PanelState) {
    let primary_pos =
        unsafe { SendMessageW(state.primary_slider, TBM_GETPOS, None, None).0 as i32 };
    let system_pos = unsafe { SendMessageW(state.system_slider, TBM_GETPOS, None, None).0 as i32 };
    let primary_db = (primary_pos - 24) as f32;
    let system_db = (system_pos - 36) as f32;
    let ducking = is_checked(state.ducking_check);

    state.config.primary_gain_db = primary_db;
    state.config.system_gain_db = system_db;
    state.config.ducking_enabled = ducking;
    let _ = state.config.save_default();

    set_window_text(
        state.primary_label,
        &format!("音乐主音量：{primary_db:.0} dB"),
    );
    set_window_text(
        state.system_label,
        &format!("系统副流音量：{system_db:.0} dB"),
    );
    let _ = state
        .cmd_tx
        .send(UiCommand::SetGain(state.config.to_gain_config()));
}

fn apply_selected_devices(state: &mut PanelState) {
    let p_sel = unsafe { SendMessageW(state.physical_combo, CB_GETCURSEL, None, None).0 };
    let v_sel = unsafe { SendMessageW(state.virtual_combo, CB_GETCURSEL, None, None).0 };
    if p_sel < 0 || (p_sel as usize) >= state.endpoints.len() {
        return;
    }
    let physical_id = state.endpoints[p_sel as usize].id.clone();
    let virtual_id = if v_sel > 0 && ((v_sel - 1) as usize) < state.endpoints.len() {
        Some(state.endpoints[(v_sel - 1) as usize].id.clone())
    } else {
        None
    };
    let r_sel = unsafe { SendMessageW(state.rate_combo, CB_GETCURSEL, None, None).0 };
    let default_rate_hz = if r_sel >= 0 && (r_sel as usize) < state.supported_rates.len() {
        state.supported_rates[r_sel as usize]
    } else {
        state.config.default_hardware_rate_hz
    };
    let auto_route = is_checked(state.auto_route_check);

    state.config.physical_device_id = Some(physical_id.clone());
    state.config.virtual_device_id = virtual_id.clone();
    state.config.default_hardware_rate_hz = default_rate_hz;
    state.config.auto_route_default_device = auto_route;
    let _ = state.config.save_default();

    let _ = state.cmd_tx.send(UiCommand::ApplyDevices {
        physical_id,
        virtual_id,
        default_rate_hz,
        auto_route,
    });
}

fn open_vbcable_download(hwnd: HWND) {
    let verb = to_wide_null("open");
    let url = to_wide_null(VBCABLE_URL);
    unsafe {
        ShellExecuteW(
            Some(hwnd),
            PCWSTR(verb.as_ptr()),
            PCWSTR(url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
    let title = to_wide_null("安装固定采样率虚拟声卡（VB-CABLE）");
    let msg = to_wide_null(
        "已在浏览器打开 VB-Audio 官方下载页（https://vb-audio.com/Cable/）。\n\n\
         安装步骤：\n\
         1. 下载并解压 VBCABLE_Driver_Pack 压缩包；\n\
         2. 右键以管理员身份运行 VBCABLE_Setup_x64.exe 完成安装；\n\
         3. 返回本窗口点击【刷新设备】，在虚拟声卡下拉框选中 CABLE Input；\n\
         4. 点击【应用并接管】即可享受音乐动态原码切频与系统声音共存。",
    );
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(msg.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    let items = [
        (CMD_TRAY_SHOW, "打开 DacLock 控制面板"),
        (CMD_MODE_AUTO, "自动静音旁路 / 软限幅混音"),
        (CMD_MODE_FOCUS, "专注免打扰模式"),
        (CMD_MODE_GAMING, "游戏直通 / 安全待机模式"),
        (CMD_EXIT, "退出 DacLock（自动还原默认设备）"),
    ];
    for (id, label) in items {
        let wide = to_wide_null(label);
        unsafe {
            let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(wide.as_ptr()));
        }
    }
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
    }
}

fn handle_command(hwnd: HWND, state: &mut PanelState, cmd_id: usize) {
    match cmd_id {
        CMD_TRAY_SHOW => unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        },
        ID_BTN_REFRESH => populate_device_combos(state),
        ID_BTN_APPLY => apply_selected_devices(state),
        ID_BTN_DOWNLOAD_VBCABLE => open_vbcable_download(hwnd),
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
        CMD_EXIT => {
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
        WM_TRAY_CALLBACK => {
            let event = lparam.0 as u32;
            if event == WM_RBUTTONUP {
                unsafe { show_tray_menu(hwnd) };
            } else if event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOW);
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
                    populate_rate_combo(state);
                } else {
                    handle_command(hwnd, state, cmd_id);
                }
            }
            LRESULT(0)
        }
        WM_HSCROLL => {
            if !state_ptr.is_null() {
                let state = unsafe { &mut *state_ptr };
                send_gain_update(state);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if !state_ptr.is_null() {
                let state = unsafe { &mut *state_ptr };
                if let Ok(snap) = state.snapshot.try_lock() {
                    set_window_text(state.status_hwnd, &format_status_text(&snap));
                }
            }
            LRESULT(0)
        }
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
) -> windows::core::Result<()> {
    let icc = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES,
    };
    unsafe {
        let _ = InitCommonControlsEx(&icc);
    }

    let class_name = to_wide_null("DacLockControlPanelClass");
    let window_title = to_wide_null("DacLock 控制面板 — 动态采样率音频宿主");
    let font_face = to_wide_null("Microsoft YaHei UI");
    let trackbar_class = "msctls_trackbar32";
    let _ = TRACKBAR_CLASSW;

    unsafe {
        let wnd_class = WNDCLASSW {
            lpfnWndProc: Some(panel_wnd_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as *mut _),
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
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_VISIBLE,
            pos_x,
            pos_y,
            WINDOW_W,
            WINDOW_H,
            None,
            Some(HMENU::default()),
            None,
            None,
        )?;

        let font = CreateFontW(
            -14,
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

        let _ = create_control(
            hwnd,
            "BUTTON",
            "实时音频链路状态",
            WINDOW_STYLE(BS_GROUPBOX as u32),
            Rect(14, 10, 516, 84),
            0,
            font,
        );
        let status_hwnd = create_control(
            hwnd,
            "STATIC",
            "正在初始化音频链路...",
            WINDOW_STYLE(0),
            Rect(26, 30, 492, 56),
            ID_STATUS_TEXT,
            font,
        );

        let _ = create_control(
            hwnd,
            "BUTTON",
            "音频设备与虚拟声卡路由",
            WINDOW_STYLE(BS_GROUPBOX as u32),
            Rect(14, 102, 516, 164),
            0,
            font,
        );
        let _ = create_control(
            hwnd,
            "STATIC",
            "物理 DAC：",
            WINDOW_STYLE(0),
            Rect(26, 128, 92, 22),
            0,
            font,
        );
        let physical_combo = create_control(
            hwnd,
            "COMBOBOX",
            "",
            WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_VSCROLL | WS_TABSTOP,
            Rect(120, 124, 396, 180),
            ID_COMBO_PHYSICAL,
            font,
        );
        let _ = create_control(
            hwnd,
            "STATIC",
            "虚拟声卡：",
            WINDOW_STYLE(0),
            Rect(26, 158, 92, 22),
            0,
            font,
        );
        let virtual_combo = create_control(
            hwnd,
            "COMBOBOX",
            "",
            WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_VSCROLL | WS_TABSTOP,
            Rect(120, 154, 396, 180),
            ID_COMBO_VIRTUAL,
            font,
        );
        let _ = create_control(
            hwnd,
            "STATIC",
            "默认采样率：",
            WINDOW_STYLE(0),
            Rect(26, 188, 92, 22),
            0,
            font,
        );
        let rate_combo = create_control(
            hwnd,
            "COMBOBOX",
            "",
            WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_VSCROLL | WS_TABSTOP,
            Rect(120, 184, 180, 180),
            ID_COMBO_RATE,
            font,
        );
        let auto_route_check = create_control(
            hwnd,
            "BUTTON",
            "接管时自动将 Windows 默认播放设备切至虚拟声卡",
            WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP,
            Rect(26, 214, 480, 20),
            ID_CHECK_AUTO_ROUTE,
            font,
        );
        let _ = create_control(
            hwnd,
            "BUTTON",
            "刷新设备",
            WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
            Rect(26, 236, 100, 24),
            ID_BTN_REFRESH,
            font,
        );
        let _ = create_control(
            hwnd,
            "BUTTON",
            "应用并接管",
            WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
            Rect(136, 236, 120, 24),
            ID_BTN_APPLY,
            font,
        );
        let _ = create_control(
            hwnd,
            "BUTTON",
            "下载虚拟声卡 (VB-CABLE)...",
            WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
            Rect(266, 236, 250, 24),
            ID_BTN_DOWNLOAD_VBCABLE,
            font,
        );

        let _ = create_control(
            hwnd,
            "BUTTON",
            "运行模式（关闭窗口将最小化至系统托盘）",
            WINDOW_STYLE(BS_GROUPBOX as u32),
            Rect(14, 274, 516, 94),
            0,
            font,
        );
        let radio_auto = create_control(
            hwnd,
            "BUTTON",
            "自动（系统无声时静音旁路直通 / 发声时防削波软限幅混音）",
            WINDOW_STYLE(BS_AUTORADIOBUTTON as u32) | WS_GROUP | WS_TABSTOP,
            Rect(26, 296, 490, 20),
            ID_RADIO_AUTO,
            font,
        );
        let radio_focus = create_control(
            hwnd,
            "BUTTON",
            "专注免打扰模式（强制屏蔽系统声，锁死音乐原码直通）",
            WINDOW_STYLE(BS_AUTORADIOBUTTON as u32),
            Rect(26, 319, 490, 20),
            ID_RADIO_FOCUS,
            font,
        );
        let radio_gaming = create_control(
            hwnd,
            "BUTTON",
            "游戏直通 / 安全待机（释放物理 DAC 独占并还原系统默认设备）",
            WINDOW_STYLE(BS_AUTORADIOBUTTON as u32),
            Rect(26, 342, 490, 20),
            ID_RADIO_GAMING,
            font,
        );

        let _ = create_control(
            hwnd,
            "BUTTON",
            "混音增益与闪避",
            WINDOW_STYLE(BS_GROUPBOX as u32),
            Rect(14, 374, 516, 86),
            0,
            font,
        );
        let primary_label = create_control(
            hwnd,
            "STATIC",
            &format!("音乐主音量：{:.0} dB", config.primary_gain_db),
            WINDOW_STYLE(0),
            Rect(26, 396, 150, 20),
            ID_LABEL_PRIMARY,
            font,
        );
        let primary_slider = create_control(
            hwnd,
            trackbar_class,
            "",
            WINDOW_STYLE(TBS_AUTOTICKS) | WS_TABSTOP,
            Rect(176, 392, 160, 24),
            ID_SLIDER_PRIMARY,
            font,
        );
        let system_label = create_control(
            hwnd,
            "STATIC",
            &format!("系统副流音量：{:.0} dB", config.system_gain_db),
            WINDOW_STYLE(0),
            Rect(26, 424, 150, 20),
            ID_LABEL_SYSTEM,
            font,
        );
        let system_slider = create_control(
            hwnd,
            trackbar_class,
            "",
            WINDOW_STYLE(TBS_AUTOTICKS) | WS_TABSTOP,
            Rect(176, 420, 160, 24),
            ID_SLIDER_SYSTEM,
            font,
        );
        let ducking_check = create_control(
            hwnd,
            "BUTTON",
            "系统发声闪避 (-12 dB)",
            WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP,
            Rect(352, 406, 170, 22),
            ID_CHECK_DUCKING,
            font,
        );

        SendMessageW(
            primary_slider,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(24 << 16)),
        );
        SendMessageW(
            primary_slider,
            TBM_SETPOS,
            Some(WPARAM(1)),
            Some(LPARAM(
                (config.primary_gain_db.round() as i32 + 24).clamp(0, 24) as isize,
            )),
        );
        SendMessageW(
            system_slider,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(36 << 16)),
        );
        SendMessageW(
            system_slider,
            TBM_SETPOS,
            Some(WPARAM(1)),
            Some(LPARAM(
                (config.system_gain_db.round() as i32 + 36).clamp(0, 36) as isize,
            )),
        );
        if config.auto_route_default_device {
            SendMessageW(
                auto_route_check,
                BM_SETCHECK,
                Some(WPARAM(BST_CHECKED_VAL)),
                None,
            );
        }
        if config.ducking_enabled {
            SendMessageW(
                ducking_check,
                BM_SETCHECK,
                Some(WPARAM(BST_CHECKED_VAL)),
                None,
            );
        }

        let initial_mode = snapshot
            .lock()
            .map(|s| s.signal_path.operating_mode)
            .unwrap_or(OperatingMode::GamingBypass);

        let mut panel_state = Box::new(PanelState {
            cmd_tx,
            snapshot,
            shutdown_requested,
            config,
            endpoints: Vec::new(),
            supported_rates: Vec::new(),
            font,
            status_hwnd,
            physical_combo,
            virtual_combo,
            rate_combo,
            auto_route_check,
            radio_auto,
            radio_focus,
            radio_gaming,
            primary_slider,
            primary_label,
            system_slider,
            system_label,
            ducking_check,
        });
        populate_device_combos(&mut panel_state);
        sync_mode_radios(&panel_state, initial_mode);
        if let Ok(snap) = panel_state.snapshot.try_lock() {
            set_window_text(panel_state.status_hwnd, &format_status_text(&snap));
        }

        let raw_state = Box::into_raw(panel_state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_state as isize);

        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            ..Default::default()
        };
        fill_tip(&mut nid.szTip, "DacLock 动态采样率音频宿主");
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        let _ = SetTimer(Some(hwnd), TIMER_REFRESH_ID, TIMER_REFRESH_MS, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let recovered = Box::from_raw(raw_state);
        let _ = DeleteObject(HGDIOBJ(recovered.font.0));
    }
    Ok(())
}
