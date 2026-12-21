use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::HFONT;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BM_GETCHECK, CreatePopupMenu, CreateWindowExW, DestroyMenu, GetCursorPos, HMENU,
    MB_ICONINFORMATION, MB_OK, MF_STRING, MessageBoxW, SW_SHOW, SendMessageW, SetForegroundWindow,
    SetWindowTextW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_SETFONT, WS_CHILD, WS_VISIBLE,
};
use windows::core::PCWSTR;

const BST_CHECKED_VAL: usize = 1;
const VBCABLE_URL: &str = "https://vb-audio.com/Cable/";

pub(crate) struct Rect(
    pub(crate) i32,
    pub(crate) i32,
    pub(crate) i32,
    pub(crate) i32,
);

pub(crate) fn to_wide_null(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

pub(crate) fn fill_tip(buf: &mut [u16; 128], text: &str) {
    let encoded: Vec<u16> = OsStr::new(text).encode_wide().collect();
    let count = encoded.len().min(buf.len() - 1);
    buf[..count].copy_from_slice(&encoded[..count]);
    buf[count] = 0;
}

pub(crate) fn set_window_text(hwnd: HWND, text: &str) {
    let wide = to_wide_null(text);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

pub(crate) fn apply_font(hwnd: HWND, font: HFONT) {
    unsafe {
        SendMessageW(
            hwnd,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
    }
}

pub(crate) fn create_control(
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

pub(crate) fn is_checked(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, BM_GETCHECK, None, None).0 as usize == BST_CHECKED_VAL }
}

pub(crate) fn open_vbcable_download(hwnd: HWND) {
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

pub(crate) unsafe fn show_tray_menu(hwnd: HWND, items: &[(usize, &str)]) {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    for &(id, label) in items {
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
