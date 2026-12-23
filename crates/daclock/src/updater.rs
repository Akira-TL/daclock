use serde::Deserialize;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_PAGE_URL: &str = "https://github.com/Akira-TL/daclock/releases";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub download_url: String,
    pub release_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpdateAvailable(ReleaseInfo),
    UpToDate { current: String, latest: String },
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

pub fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let core = trimmed.split('-').next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let Some(cur) = parse_semver_tuple(current) else {
        return false;
    };
    let Some(next) = parse_semver_tuple(candidate) else {
        return false;
    };
    next > cur
}

pub fn evaluate_release_json(
    current_version: &str,
    body: &str,
) -> Result<UpdateCheckOutcome, String> {
    let release: GitHubRelease =
        serde_json::from_str(body).map_err(|err| format!("invalid release payload: {err}"))?;
    let latest_clean = release
        .tag_name
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .to_string();
    let installer_url = release
        .assets
        .iter()
        .find(|asset| {
            let lower = asset.name.to_lowercase();
            lower.ends_with(".exe") && lower.contains("setup")
        })
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|asset| asset.name.to_lowercase().ends_with(".exe"))
        })
        .map(|asset| asset.browser_download_url.clone())
        .unwrap_or_else(|| release.html_url.clone());

    if is_newer_version(current_version, &latest_clean) {
        Ok(UpdateCheckOutcome::UpdateAvailable(ReleaseInfo {
            version: latest_clean,
            download_url: installer_url,
            release_url: release.html_url,
        }))
    } else {
        Ok(UpdateCheckOutcome::UpToDate {
            current: current_version.to_string(),
            latest: latest_clean,
        })
    }
}

#[cfg(windows)]
pub fn check_latest_release() -> Result<UpdateCheckOutcome, String> {
    let body = fetch_latest_release_json_winhttp()?;
    evaluate_release_json(APP_VERSION, &body)
}

#[cfg(windows)]
pub fn run_silent_cli_update() -> Result<bool, String> {
    use std::process::Command;
    match check_latest_release()? {
        UpdateCheckOutcome::UpToDate { .. } => Ok(false),
        UpdateCheckOutcome::UpdateAvailable(info) => {
            let temp_installer = std::env::temp_dir()
                .join(format!("DacLock-{}-windows-x64-setup.exe", info.version));
            let dl_script = format!(
                "Invoke-WebRequest -UseBasicParsing -Uri '{}' -OutFile '{}'",
                info.download_url,
                temp_installer.display()
            );
            let dl = Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-WindowStyle",
                    "Hidden",
                    "-Command",
                    &dl_script,
                ])
                .status()
                .map_err(|err| format!("download launch failed: {err}"))?;
            if !dl.success() || !temp_installer.exists() {
                return Err("failed to download installer".to_string());
            }
            let status = Command::new(&temp_installer)
                .arg("/S")
                .status()
                .map_err(|err| format!("silent installer failed: {err}"))?;
            if !status.success() {
                return Err(format!("silent installer exited with {status}"));
            }
            Ok(true)
        }
    }
}

#[cfg(not(windows))]
pub fn check_latest_release() -> Result<UpdateCheckOutcome, String> {
    Err("online update check is only supported on Windows".to_string())
}

#[cfg(not(windows))]
pub fn run_silent_cli_update() -> Result<bool, String> {
    Err("silent CLI update is only supported on Windows".to_string())
}

#[cfg(windows)]
fn fetch_latest_release_json_winhttp() -> Result<String, String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WinHttpCloseHandle,
        WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    };
    use windows::core::PCWSTR;

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    let agent = wide(&format!("DacLock/{APP_VERSION}"));
    let host = wide("api.github.com");
    let method = wide("GET");
    let path = wide("/repos/Akira-TL/daclock/releases/latest");
    let headers = wide("Accept: application/vnd.github+json\r\n");

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let connect = WinHttpConnect(session, PCWSTR(host.as_ptr()), 443, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpConnect failed".to_string());
        }
        let request = WinHttpOpenRequest(
            connect,
            PCWSTR(method.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpOpenRequest failed".to_string());
        }

        let send_ok =
            WinHttpSendRequest(request, Some(&headers[..headers.len() - 1]), None, 0, 0, 0);
        let recv_ok = if send_ok.is_ok() {
            WinHttpReceiveResponse(request, std::ptr::null_mut())
        } else {
            send_ok
        };
        if recv_ok.is_err() {
            let _ = WinHttpCloseHandle(request);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("GitHub Releases request failed".to_string());
        }

        let mut bytes = Vec::with_capacity(4096);
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(request, &mut avail).is_err() || avail == 0 {
                break;
            }
            let chunk_len = (avail as usize).min(16_384);
            let mut chunk = vec![0u8; chunk_len];
            let mut read = 0u32;
            if WinHttpReadData(
                request,
                chunk.as_mut_ptr() as *mut _,
                chunk_len as u32,
                &mut read,
            )
            .is_err()
                || read == 0
            {
                break;
            }
            bytes.extend_from_slice(&chunk[..read as usize]);
            if bytes.len() > 512 * 1024 {
                break;
            }
        }
        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);

        String::from_utf8(bytes).map_err(|err| format!("UTF-8 decode error: {err}"))
    }
}

#[cfg(test)]
mod tests {
    use super::{UpdateCheckOutcome, evaluate_release_json, is_newer_version};

    #[test]
    fn compares_semver_versions_correctly() {
        assert!(is_newer_version("0.2.0", "0.2.1"));
        assert!(is_newer_version("0.2.0", "v0.3.0"));
        assert!(is_newer_version("0.2.0", "1.0.0"));
        assert!(!is_newer_version("0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
    }

    #[test]
    fn prefers_setup_exe_asset_when_update_available() {
        let payload = r#"{
            "tag_name": "v0.3.0",
            "html_url": "https://github.com/Akira-TL/daclock/releases/tag/v0.3.0",
            "assets": [
                {"name": "daclock.exe", "browser_download_url": "https://example.com/daclock.exe"},
                {"name": "DacLock-0.3.0-windows-x64-setup.exe", "browser_download_url": "https://example.com/setup.exe"}
            ]
        }"#;
        let outcome = evaluate_release_json("0.2.0", payload).expect("parse should succeed");
        match outcome {
            UpdateCheckOutcome::UpdateAvailable(info) => {
                assert_eq!(info.version, "0.3.0");
                assert_eq!(info.download_url, "https://example.com/setup.exe");
            }
            other => panic!("expected update available, got {other:?}"),
        }
    }
}
