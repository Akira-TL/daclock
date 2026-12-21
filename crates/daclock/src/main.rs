#[cfg(windows)]
fn main() {
    let config = daclock::HostConfig::default();
    if let Err(err) = daclock::platform_win::runtime::run_host(config) {
        eprintln!("daclock exited with error: {err}");
        eprintln!("Press Enter to close...");
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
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
