//! CLI Update Notice Helpers, Install-Method Detection, and `slice upgrade` (`#316`).

use crate::cli::{CloudError, ExitCode};
use crate::http::{CloudHttpClient, HttpClientConfig, HttpRequest};
use serde_json::json;
use std::env;
use std::io::IsTerminal;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Primary npm registry endpoint for discovering the latest published `@slicevm/cli` version.
pub const NPM_LATEST_URL: &str = "https://registry.npmjs.org/@slicevm/cli/latest";

/// Fallback GitHub Releases endpoint for discovering the latest published Slice runtime release.
pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/slicevm/slice/releases/latest";

/// Detected installation method for the currently running `slice` binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMethod {
    NpmGlobal,
    Npx,
    InstallScript,
    Cargo,
    Unknown,
}

impl InstallMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NpmGlobal => "npm",
            Self::Npx => "npx",
            Self::InstallScript => "install-script",
            Self::Cargo => "cargo",
            Self::Unknown => "unknown",
        }
    }
}

/// Parses a strict plain semantic version `x.y.z` (with optional leading `v`).
/// Rejects pre-release suffixes (`-rc.1`), build metadata, or malformed strings.
pub fn parse_plain_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let s = raw.trim();
    let s = s
        .strip_prefix('v')
        .or_else(|| s.strip_prefix('V'))
        .unwrap_or(s);
    let mut parts = s.split('.');
    let major = parse_ascii_u64(parts.next()?)?;
    let minor = parse_ascii_u64(parts.next()?)?;
    let patch = parse_ascii_u64(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn parse_ascii_u64(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

/// Returns `true` strictly when `advertised` and `current` are both valid plain `x.y.z`
/// semver strings and `advertised > current`.
pub fn is_strictly_newer(advertised: &str, current: &str) -> bool {
    match (parse_plain_semver(advertised), parse_plain_semver(current)) {
        (Some(adv), Some(cur)) => adv > cur,
        _ => false,
    }
}

/// Returns `true` when running inside a CI environment (`CI` is set and not `0`/`false`).
pub fn is_ci_env() -> bool {
    match env::var("CI") {
        Ok(val) => {
            let trimmed = val.trim();
            !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
        }
        Err(_) => false,
    }
}

/// Returns `true` when update notices should be suppressed:
/// - `stderr` is not a TTY,
/// - `CI` is set, or
/// - `SLICE_NO_UPDATE_NOTICE` is set to a truthy value (`1`, `true`, `yes`).
pub fn is_update_notice_suppressed() -> bool {
    if !std::io::stderr().is_terminal() || is_ci_env() {
        return true;
    }
    if let Ok(val) = env::var("SLICE_NO_UPDATE_NOTICE") {
        let t = val.trim();
        if t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes") {
            return true;
        }
    }
    false
}

/// Infers how `slice` was installed from the executable path.
pub fn detect_install_method_from_path(exe_path: &Path) -> InstallMethod {
    let normalized = exe_path.to_string_lossy().replace('\\', "/");
    let lower = normalized.to_ascii_lowercase();

    if lower.contains("node_modules/@slicevm/cli-") || lower.contains("node_modules/@slicevm/cli/")
    {
        if lower.contains("/_npx/") {
            return InstallMethod::Npx;
        }
        return InstallMethod::NpmGlobal;
    }
    if lower.contains("/.slice/bin/") {
        return InstallMethod::InstallScript;
    }
    if lower.contains("/.cargo/bin/") {
        return InstallMethod::Cargo;
    }
    InstallMethod::Unknown
}

/// Detects the installation method of the currently running `slice` executable.
pub fn detect_install_method() -> InstallMethod {
    let Ok(exe) = env::current_exe() else {
        return InstallMethod::Unknown;
    };
    let resolved = exe.canonicalize().unwrap_or(exe);
    detect_install_method_from_path(&resolved)
}

/// Returns a concise, platform-appropriate update instruction for `method`.
pub fn format_update_hint(method: InstallMethod) -> &'static str {
    match method {
        InstallMethod::NpmGlobal => "Update: npm i -g @slicevm/cli@latest",
        InstallMethod::Npx => "npx fetches the latest version on the next run",
        InstallMethod::InstallScript => {
            if cfg!(windows) {
                "Update: irm https://slicevm.com/install.ps1 | iex"
            } else {
                "Update: curl -fsSL https://slicevm.com/install.sh | sh"
            }
        }
        InstallMethod::Cargo => {
            "Update: pull the latest source and run cargo install --path crates/slice-cli"
        }
        InstallMethod::Unknown => "Update: https://slicevm.com/docs/cli/install/",
    }
}

/// Formats the once-a-day update notice printed to stderr when a strictly newer version exists.
pub fn format_update_notice(advertised: &str, current: &str, method: InstallMethod) -> String {
    let adv = advertised.trim().trim_start_matches(['v', 'V']);
    let cur = current.trim().trim_start_matches(['v', 'V']);
    format!(
        "notice: slice {} is available (you have {}). {}",
        adv,
        cur,
        format_update_hint(method)
    )
}

/// Queries the npm registry (with GitHub Releases fallback) for the latest published `slice` version.
pub fn fetch_latest_cli_version() -> Result<String, CloudError> {
    let npm_url = env::var("SLICE_UPGRADE_REGISTRY_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| NPM_LATEST_URL.to_string());
    let github_url = env::var("SLICE_UPGRADE_GITHUB_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| GITHUB_LATEST_RELEASE_URL.to_string());
    fetch_latest_cli_version_from_urls(&npm_url, &github_url)
}

/// Fetches the latest published plain `x.y.z` CLI version from `npm_url`, falling back to
/// `github_url` if the primary endpoint is unreachable or returns an unexpected payload.
pub fn fetch_latest_cli_version_from_urls(
    npm_url: &str,
    github_url: &str,
) -> Result<String, CloudError> {
    let mut cfg = HttpClientConfig::from_env().unwrap_or_else(|_| HttpClientConfig {
        base_url: npm_url.to_string(),
        connect_timeout: Duration::from_secs(10),
        request_timeout: Duration::from_secs(15),
        max_attempts: 2,
        retry_base_delay: Duration::from_millis(250),
        ssl_cert_file: env::var("SSL_CERT_FILE")
            .ok()
            .filter(|v| !v.trim().is_empty()),
        https_proxy: env::var("HTTPS_PROXY")
            .or_else(|_| env::var("https_proxy"))
            .ok()
            .filter(|v| !v.trim().is_empty()),
        no_proxy: env::var("NO_PROXY")
            .or_else(|_| env::var("no_proxy"))
            .ok()
            .filter(|v| !v.trim().is_empty()),
        trace_enabled: false,
        cli_version: env!("CARGO_PKG_VERSION").to_string(),
    });
    cfg.connect_timeout = Duration::from_secs(10);
    cfg.request_timeout = Duration::from_secs(15);
    cfg.max_attempts = 2;

    let client = CloudHttpClient::new(cfg)?;

    let primary_err = match fetch_version_from_npm(&client, npm_url) {
        Ok(ver) => return Ok(ver),
        Err(e) => e,
    };

    match fetch_version_from_github(&client, github_url) {
        Ok(ver) => Ok(ver),
        Err(_) => Err(primary_err),
    }
}

fn fetch_version_from_npm(client: &CloudHttpClient, url: &str) -> Result<String, CloudError> {
    let req = HttpRequest::get(url);
    let resp = client.send(&req)?;
    let val: serde_json::Value = resp.json()?;
    let ver = val
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| parse_plain_semver(v).is_some())
        .ok_or_else(|| {
            CloudError::new(
                "invalid_registry_response",
                "npm registry response did not include a valid plain semver 'version'",
                ExitCode::Unexpected,
            )
        })?;
    Ok(ver.trim_start_matches(['v', 'V']).to_string())
}

fn fetch_version_from_github(client: &CloudHttpClient, url: &str) -> Result<String, CloudError> {
    let req = HttpRequest::get(url).with_header("Accept", "application/vnd.github+json");
    let resp = client.send(&req)?;
    let val: serde_json::Value = resp.json()?;
    let tag = val
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| parse_plain_semver(v).is_some())
        .ok_or_else(|| {
            CloudError::new(
                "invalid_release_response",
                "GitHub releases response did not include a valid plain semver 'tag_name'",
                ExitCode::Unexpected,
            )
        })?;
    Ok(tag.trim_start_matches(['v', 'V']).to_string())
}

fn print_upgrade_usage() {
    println!(
        "Usage: slice upgrade [--check] [--json]\n\
         \n\
         Check for or install the latest Slice CLI release.\n\
         \n\
         Options:\n\
         \x20 --check   Print current and latest versions without modifying anything\n\
         \x20           (exits 0 when up to date, 1 when an update is available)\n\
         \x20 --json    Emit machine-readable JSON output"
    );
}

/// Entrypoint for `slice upgrade [--check] [--json]`.
pub fn cmd_upgrade(args: &[String]) -> i32 {
    let mut check_only = false;
    let mut json_out = false;
    for arg in args {
        match arg.as_str() {
            "--check" => check_only = true,
            "--json" => json_out = true,
            "-h" | "--help" | "help" => {
                print_upgrade_usage();
                return 0;
            }
            other => {
                eprintln!("error: unknown argument '{}' for 'slice upgrade'", other);
                eprintln!("Run 'slice upgrade --help' for usage.");
                return 2;
            }
        }
    }

    let current = env!("CARGO_PKG_VERSION");
    let method = detect_install_method();
    let hint = format_update_hint(method);

    let latest = match fetch_latest_cli_version() {
        Ok(v) => v,
        Err(e) => {
            if json_out {
                println!(
                    "{}",
                    json!({
                        "ok": false,
                        "current": current,
                        "error": e.message,
                        "code": e.code,
                    })
                );
            } else {
                eprintln!("error: failed to check latest slice version: {}", e.message);
            }
            return e.exit_code.as_i32();
        }
    };

    let update_available = is_strictly_newer(&latest, current);

    if check_only {
        if json_out {
            println!(
                "{}",
                json!({
                    "current": current,
                    "latest": latest,
                    "updateAvailable": update_available,
                    "installMethod": method.as_str(),
                    "hint": hint,
                })
            );
        } else if update_available {
            println!("current: v{}", current);
            println!("latest:  v{}", latest);
            println!("{}", hint);
        } else {
            println!("slice v{} is up to date (latest: v{}).", current, latest);
        }
        return if update_available { 1 } else { 0 };
    }

    if !update_available {
        if json_out {
            println!(
                "{}",
                json!({
                    "updated": false,
                    "current": current,
                    "latest": latest,
                    "installMethod": method.as_str(),
                })
            );
        } else {
            println!(
                "slice v{} is already up to date (latest: v{}).",
                current, latest
            );
        }
        return 0;
    }

    match method {
        InstallMethod::NpmGlobal => {
            if !json_out {
                println!("Upgrading slice v{} -> v{} via npm...", current, latest);
            }
            let status = if cfg!(windows) {
                Command::new("cmd")
                    .args(["/C", "npm", "i", "-g", "@slicevm/cli@latest"])
                    .status()
            } else {
                Command::new("npm")
                    .args(["i", "-g", "@slicevm/cli@latest"])
                    .status()
            };
            match status {
                Ok(s) if s.success() => {
                    if json_out {
                        println!(
                            "{}",
                            json!({
                                "updated": true,
                                "previous": current,
                                "latest": latest,
                                "installMethod": "npm",
                            })
                        );
                    } else {
                        println!("Updated slice to v{}.", latest);
                    }
                    0
                }
                Ok(s) => {
                    let code = s.code().unwrap_or(1);
                    eprintln!("error: npm upgrade exited with status {}", code);
                    code
                }
                Err(e) => {
                    eprintln!("error: failed to run npm ({}). {}", e, hint);
                    1
                }
            }
        }
        InstallMethod::InstallScript => {
            if !json_out {
                println!(
                    "Upgrading slice v{} -> v{} via install script...",
                    current, latest
                );
            }
            let status = if cfg!(windows) {
                Command::new("powershell")
                    .args([
                        "-NoProfile",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-Command",
                        "irm https://slicevm.com/install.ps1 | iex",
                    ])
                    .status()
            } else {
                Command::new("sh")
                    .args(["-c", "curl -fsSL https://slicevm.com/install.sh | sh"])
                    .status()
            };
            match status {
                Ok(s) if s.success() => {
                    if json_out {
                        println!(
                            "{}",
                            json!({
                                "updated": true,
                                "previous": current,
                                "latest": latest,
                                "installMethod": "install-script",
                            })
                        );
                    } else {
                        println!("Updated slice to v{}.", latest);
                    }
                    0
                }
                Ok(s) => {
                    let code = s.code().unwrap_or(1);
                    eprintln!(
                        "error: install script exited with status {}. {}",
                        code, hint
                    );
                    code
                }
                Err(e) => {
                    eprintln!("error: failed to run install script ({}). {}", e, hint);
                    1
                }
            }
        }
        InstallMethod::Npx => {
            if json_out {
                println!(
                    "{}",
                    json!({
                        "updated": false,
                        "current": current,
                        "latest": latest,
                        "installMethod": "npx",
                        "hint": hint,
                    })
                );
            } else {
                println!(
                    "slice v{} is available (you have v{}). {}",
                    latest, current, hint
                );
            }
            0
        }
        InstallMethod::Cargo | InstallMethod::Unknown => {
            if json_out {
                println!(
                    "{}",
                    json!({
                        "updated": false,
                        "current": current,
                        "latest": latest,
                        "installMethod": method.as_str(),
                        "hint": hint,
                    })
                );
            } else {
                println!("slice v{} is available (you have v{}).", latest, current);
                println!("{}", hint);
            }
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn test_issue_316_plain_semver_parsing_and_strict_ordering() {
        assert_eq!(parse_plain_semver("0.16.2"), Some((0, 16, 2)));
        assert_eq!(parse_plain_semver("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_plain_semver("0.16.2-rc.1"), None);
        assert_eq!(parse_plain_semver("0.16"), None);
        assert_eq!(parse_plain_semver("latest"), None);
        assert_eq!(parse_plain_semver(""), None);

        // Strictly newer only: older or equal must NOT trigger notice!
        assert!(!is_strictly_newer("0.16.1", "0.16.2"));
        assert!(!is_strictly_newer("0.16.2", "0.16.2"));
        assert!(!is_strictly_newer("0.16.3-rc.1", "0.16.2"));
        assert!(is_strictly_newer("0.16.3", "0.16.2"));
        assert!(is_strictly_newer("0.17.0", "0.16.2"));
        assert!(is_strictly_newer("1.0.0", "0.99.99"));
    }

    #[test]
    fn test_issue_316_detect_install_method_from_path() {
        assert_eq!(
            detect_install_method_from_path(Path::new(
                "/usr/local/lib/node_modules/@slicevm/cli-linux-x64-gnu/bin/slice"
            )),
            InstallMethod::NpmGlobal
        );
        assert_eq!(
            detect_install_method_from_path(Path::new(
                r"C:\Users\dev\AppData\Roaming\npm\node_modules\@slicevm\cli-win32-x64-msvc\bin\slice.exe"
            )),
            InstallMethod::NpmGlobal
        );
        assert_eq!(
            detect_install_method_from_path(Path::new(
                "/home/user/.npm/_npx/ab12cd/node_modules/@slicevm/cli-linux-x64-gnu/bin/slice"
            )),
            InstallMethod::Npx
        );
        assert_eq!(
            detect_install_method_from_path(Path::new("/home/user/.slice/bin/slice")),
            InstallMethod::InstallScript
        );
        assert_eq!(
            detect_install_method_from_path(Path::new(r"C:\Users\dev\.slice\bin\slice.exe")),
            InstallMethod::InstallScript
        );
        assert_eq!(
            detect_install_method_from_path(Path::new("/home/user/.cargo/bin/slice")),
            InstallMethod::Cargo
        );
        assert_eq!(
            detect_install_method_from_path(Path::new("/opt/custom/slice")),
            InstallMethod::Unknown
        );
    }

    #[test]
    fn test_issue_316_format_update_notice_includes_actionable_hint() {
        let npm_msg = format_update_notice("0.17.0", "0.16.2", InstallMethod::NpmGlobal);
        assert_eq!(
            npm_msg,
            "notice: slice 0.17.0 is available (you have 0.16.2). Update: npm i -g @slicevm/cli@latest"
        );
        let npx_msg = format_update_notice("0.17.0", "0.16.2", InstallMethod::Npx);
        assert!(npx_msg.contains("npx fetches the latest version"));
    }

    #[test]
    fn test_issue_316_fetch_latest_version_npm_and_github_fallback() {
        // 1. Primary npm endpoint succeeds.
        let npm_listener = TcpListener::bind("127.0.0.1:0").expect("bind npm mock");
        let npm_addr = npm_listener.local_addr().unwrap();
        let npm_srv = std::thread::spawn(move || {
            if let Ok((mut s, _)) = npm_listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let body = r#"{"name":"@slicevm/cli","version":"0.17.5"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let ver = fetch_latest_cli_version_from_urls(
            &format!("http://{npm_addr}/@slicevm/cli/latest"),
            "http://127.0.0.1:1/unused",
        )
        .expect("npm mock should return version");
        assert_eq!(ver, "0.17.5");
        let _ = npm_srv.join();

        // 2. Primary returns 500 -> falls back to GitHub releases endpoint.
        let bad_listener = TcpListener::bind("127.0.0.1:0").expect("bind bad mock");
        bad_listener.set_nonblocking(true).expect("nonblocking");
        let bad_addr = bad_listener.local_addr().unwrap();
        let bad_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let bad_done_srv = std::sync::Arc::clone(&bad_done);
        let bad_srv = std::thread::spawn(move || {
            while !bad_done_srv.load(std::sync::atomic::Ordering::Acquire) {
                match bad_listener.accept() {
                    Ok((mut s, _)) => {
                        let _ = s.set_nonblocking(false);
                        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 1024];
                        let _ = s.read(&mut buf);
                        let resp = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = s.write_all(resp.as_bytes());
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        let gh_listener = TcpListener::bind("127.0.0.1:0").expect("bind gh mock");
        let gh_addr = gh_listener.local_addr().unwrap();
        let gh_srv = std::thread::spawn(move || {
            if let Ok((mut s, _)) = gh_listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let body = r#"{"tag_name":"v0.18.0"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let ver_fb = fetch_latest_cli_version_from_urls(
            &format!("http://{bad_addr}/latest"),
            &format!("http://{gh_addr}/releases/latest"),
        )
        .expect("github fallback should return version");
        assert_eq!(ver_fb, "0.18.0");
        bad_done.store(true, std::sync::atomic::Ordering::Release);
        let _ = bad_srv.join();
        let _ = gh_srv.join();
    }
}
