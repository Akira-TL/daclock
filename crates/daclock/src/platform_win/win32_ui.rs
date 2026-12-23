use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::HFONT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BM_GETCHECK, CreatePopupMenu, CreateWindowExW, DestroyMenu, GetCursorPos, HICON,
    HMENU, IDI_APPLICATION, IDYES, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadIconW, LoadImageW,
    MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MF_CHECKED, MF_DISABLED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MessageBoxW, SW_SHOW, SendMessageW, SetForegroundWindow,
    SetWindowTextW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_SETFONT, WS_CHILD, WS_VISIBLE,
};
use windows::core::PCWSTR;

use crate::i18n::{ResolvedLang, strings};

const BST_CHECKED_VAL: usize = 1;
const VBCABLE_URL: &str = "https://vb-audio.com/Cable/";
const APP_ICON_RESOURCE_ID: usize = 1;

pub(crate) struct Rect(
    pub(crate) i32,
    pub(crate) i32,
    pub(crate) i32,
    pub(crate) i32,
);

pub(crate) enum TrayMenuItem {
    Header(String),
    Action {
        id: usize,
        label: String,
        checked: bool,
    },
    Separator,
}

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

pub(crate) fn load_app_icon(size_px: i32) -> HICON {
    unsafe {
        let module = GetModuleHandleW(PCWSTR::null()).ok();
        let hinst = module.map(|m| HINSTANCE(m.0));
        let flags = if size_px == 0 {
            LR_DEFAULTSIZE | LR_SHARED
        } else {
            LR_SHARED
        };
        if let Ok(handle) = LoadImageW(
            hinst,
            PCWSTR(APP_ICON_RESOURCE_ID as *const u16),
            IMAGE_ICON,
            size_px,
            size_px,
            flags,
        ) && !handle.0.is_null()
        {
            return HICON(handle.0);
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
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

pub(crate) fn show_info_dialog(hwnd: HWND, title: &str, body: &str) {
    let wide_title = to_wide_null(title);
    let wide_body = to_wide_null(body);
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(wide_body.as_ptr()),
            PCWSTR(wide_title.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

pub(crate) fn confirm_yes_no(hwnd: HWND, title: &str, body: &str) -> bool {
    let wide_title = to_wide_null(title);
    let wide_body = to_wide_null(body);
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(wide_body.as_ptr()),
            PCWSTR(wide_title.as_ptr()),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES
    }
}

pub(crate) fn open_url(hwnd: HWND, url: &str) {
    let verb = to_wide_null("open");
    let wide_url = to_wide_null(url);
    unsafe {
        ShellExecuteW(
            Some(hwnd),
            PCWSTR(verb.as_ptr()),
            PCWSTR(wide_url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
}

pub(crate) fn open_vbcable_download(hwnd: HWND, lang: ResolvedLang) {
    let s = strings(lang);
    open_url(hwnd, VBCABLE_URL);
    show_info_dialog(hwnd, s.vbcable_dialog_title, s.vbcable_dialog_body);
}

pub(crate) unsafe fn show_tray_menu(hwnd: HWND, items: &[TrayMenuItem]) {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    for item in items {
        match item {
            TrayMenuItem::Separator => unsafe {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            },
            TrayMenuItem::Header(label) => {
                let wide = to_wide_null(label);
                unsafe {
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING | MF_GRAYED | MF_DISABLED,
                        0,
                        PCWSTR(wide.as_ptr()),
                    );
                }
            }
            TrayMenuItem::Action { id, label, checked } => {
                let wide = to_wide_null(label);
                let flags = if *checked {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                unsafe {
                    let _ = AppendMenuW(menu, flags, *id, PCWSTR(wide.as_ptr()));
                }
            }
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
