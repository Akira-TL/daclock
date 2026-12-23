#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use daclock::APP_VERSION;
    use daclock::i18n::strings;
    use daclock::platform_win::tray::{PANEL_CLASS_NAME, WM_QUIT_HOST, WM_SHOW_PANEL};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, MB_ICONERROR, MB_OK, MessageBoxW, PostMessageW,
    };
    use windows::core::PCWSTR;

    if std::env::args().any(|arg| arg == "--version" || arg == "-V") {
        println!("daclock {APP_VERSION}");
        return;
    }
    if std::env::args().any(|arg| arg == "--config-path") {
        if let Some(path) = daclock::HostConfig::default_config_path() {
            println!("{}", path.display());
        }
        return;
    }
    if std::env::args().any(|arg| arg == "--update") {
        match daclock::updater::run_silent_cli_update() {
            Ok(_) => return,
            Err(_) => std::process::exit(1),
        }
    }

    let quit_flag = std::env::args().any(|arg| arg == "--quit");
    let background_flag = std::env::args().any(|arg| arg == "--background" || arg == "--silent");
    let wide_class: Vec<u16> = OsStr::new(PANEL_CLASS_NAME)
        .encode_wide()
        .chain(Some(0))
        .collect();
    if let Ok(existing) = unsafe { FindWindowW(PCWSTR(wide_class.as_ptr()), PCWSTR::null()) }
        && !existing.0.is_null()
    {
        if quit_flag {
            unsafe {
                let _ = PostMessageW(Some(existing), WM_QUIT_HOST, WPARAM(0), LPARAM(0));
            }
        } else if !background_flag {
            unsafe {
                let _ = PostMessageW(Some(existing), WM_SHOW_PANEL, WPARAM(0), LPARAM(0));
            }
        }
        return;
    }
    if quit_flag {
        return;
    }

    let mut config = daclock::HostConfig::load_or_default();
    if background_flag {
        config.start_minimized = true;
    }
    let lang = config.language.resolve();
    if let Err(err) = daclock::platform_win::runtime::run_host(config) {
        let s = strings(lang);
        let title: Vec<u16> = OsStr::new(s.err_startup_failed)
            .encode_wide()
            .chain(Some(0))
            .collect();
        let body: Vec<u16> = OsStr::new(&err).encode_wide().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(body.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | MB_ICONERROR,
            );
        }
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!(
        "daclock host daemon targets Windows WASAPI; build with --target x86_64-pc-windows-msvc."
    );
    std::process::exit(1);
}
