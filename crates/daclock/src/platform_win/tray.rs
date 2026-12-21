use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GWLP_USERDATA, GetCursorPos, GetMessageW, GetWindowLongPtrW, HMENU, IDI_APPLICATION, LoadIconW,
    MF_STRING, MSG, PostQuitMessage, RegisterClassW, SetForegroundWindow, SetWindowLongPtrW,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WM_APP,
    WM_COMMAND, WM_DESTROY, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use windows::core::PCWSTR;

const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const TRAY_UID: u32 = 1;
const CMD_MODE_AUTO: usize = 1001;
const CMD_MODE_FOCUS: usize = 1002;
const CMD_MODE_GAMING: usize = 1003;
const CMD_EXIT: usize = 1099;

pub const TRAY_MODE_NONE: u8 = 0;
pub const TRAY_MODE_AUTO: u8 = 1;
pub const TRAY_MODE_FOCUS: u8 = 2;
pub const TRAY_MODE_GAMING: u8 = 3;

pub struct TraySignals {
    pub requested_mode: AtomicU8,
    pub shutdown_requested: AtomicBool,
}

impl Default for TraySignals {
    fn default() -> Self {
        Self {
            requested_mode: AtomicU8::new(TRAY_MODE_NONE),
            shutdown_requested: AtomicBool::new(false),
        }
    }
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

unsafe fn show_context_menu(hwnd: HWND) {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    let items = [
        (CMD_MODE_AUTO, "Auto Silent-Bypass / Soft-Limited Mixing"),
        (CMD_MODE_FOCUS, "Focus Exclusive Mode"),
        (CMD_MODE_GAMING, "Gaming Bypass Mode"),
        (CMD_EXIT, "Exit DacLock"),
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

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY_CALLBACK => {
            if lparam.0 as u32 == WM_RBUTTONUP {
                unsafe { show_context_menu(hwnd) };
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const TraySignals;
            if !ptr.is_null() {
                let signals = unsafe { &*ptr };
                match wparam.0 & 0xFFFF {
                    CMD_MODE_AUTO => signals
                        .requested_mode
                        .store(TRAY_MODE_AUTO, Ordering::Release),
                    CMD_MODE_FOCUS => signals
                        .requested_mode
                        .store(TRAY_MODE_FOCUS, Ordering::Release),
                    CMD_MODE_GAMING => signals
                        .requested_mode
                        .store(TRAY_MODE_GAMING, Ordering::Release),
                    CMD_EXIT => {
                        signals.shutdown_requested.store(true, Ordering::Release);
                        unsafe { PostQuitMessage(0) };
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn run_tray_loop(signals: Arc<TraySignals>) -> windows::core::Result<()> {
    let class_name = to_wide_null("DacLockTrayWindowClass");
    let window_title = to_wide_null("DacLock");
    unsafe {
        let wnd_class = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wnd_class);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(window_title.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            None,
            Some(HMENU::default()),
            None,
            None,
        )?;
        let raw_signals = Arc::into_raw(signals);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_signals as isize);

        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            ..Default::default()
        };
        fill_tip(&mut nid.szTip, "DacLock Audio Host");
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = Arc::from_raw(raw_signals);
    }
    Ok(())
}
