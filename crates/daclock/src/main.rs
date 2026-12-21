#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::PCWSTR;

    let config = daclock::HostConfig::load_or_default();
    if let Err(err) = daclock::platform_win::runtime::run_host(config) {
        let title: Vec<u16> = OsStr::new("DacLock 启动失败")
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
