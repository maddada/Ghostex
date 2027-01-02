use std::{
    env, fs,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use sha2::{Digest as _, Sha256};

use super::*;
#[cfg(target_os = "linux")]
use std::io::Write as _;
#[cfg(any(target_os = "macos", all(unix, test)))]
use std::process::{Command, ExitStatus, Stdio};

pub(crate) fn emit(
    progress: &mut dyn FnMut(ComponentStoreProgress),
    component: &ComponentDefinition,
    platform: &str,
    size_bytes: u64,
    phase: ComponentStoreProgressPhase,
) {
    progress(ComponentStoreProgress {
        component: component.name.clone(),
        component_version: component.component_version.clone(),
        downloaded_bytes: 0,
        platform: platform.to_string(),
        phase,
        size_bytes,
    });
}

pub(crate) fn emit_download_progress(
    progress: &mut dyn FnMut(ComponentStoreProgress),
    component: &ComponentDefinition,
    platform: &str,
    size_bytes: u64,
    downloaded_bytes: u64,
) {
    progress(ComponentStoreProgress {
        component: component.name.clone(),
        component_version: component.component_version.clone(),
        downloaded_bytes: downloaded_bytes.min(size_bytes),
        platform: platform.to_string(),
        phase: ComponentStoreProgressPhase::Downloading,
        size_bytes,
    });
}

pub(crate) fn component_store_root() -> Result<PathBuf, String> {
    if let Some(override_root) = env::var_os("GHOSTEX_COMPONENT_STORE_DIR") {
        return Ok(PathBuf::from(override_root));
    }
    if let Some(copy) = ghostex_paths::portable::current() {
        return Ok(copy.data_dir.join("components"));
    }
    #[cfg(target_os = "windows")]
    /*
    CDXC:PlatformSupport 2026-08-16:
    Velopack owns %LOCALAPPDATA%\Ghostex and transactionally replaces that
    entire directory during reinstall/update. Keep large on-demand runtimes in
    a sibling data root so the installer cannot discard a verified CEF payload
    and force every downloaded upgrade to fetch Chromium again. A portable copy
    keeps its components in its own data folder (ghostex_paths::portable), which
    Velopack's portable updates leave alone too.
    */
    return ghostex_paths::windows_component_store_dir().ok_or_else(|| {
        "LOCALAPPDATA is unavailable; cannot locate the Ghostex component store".to_string()
    });
    #[cfg(not(target_os = "windows"))]
    return Ok(ghostex_paths::GhostexPaths::resolve_and_migrate()
        .data_dir
        .join("components"));
}

pub(crate) fn legacy_asset_cache_root() -> Result<PathBuf, String> {
    if let Some(override_root) = env::var_os("GHOSTEX_ON_DEMAND_CACHE_DIR") {
        return Ok(PathBuf::from(override_root));
    }
    if let Some(copy) = ghostex_paths::portable::current() {
        return Ok(copy.data_dir.join("on-demand"));
    }
    #[cfg(target_os = "windows")]
    return env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|root| root.join("GhostexData/on-demand"))
        .ok_or_else(|| {
            "LOCALAPPDATA is unavailable; cannot locate the Ghostex release asset cache".to_string()
        });
    #[cfg(not(target_os = "windows"))]
    return Ok(ghostex_paths::GhostexPaths::resolve_and_migrate()
        .data_dir
        .join("on-demand"));
}

pub(crate) fn current_platform() -> Result<String, String> {
    let os = if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        return Err(
            "This operating system is unsupported by the Ghostex component store".to_string(),
        );
    };
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86_64") {
        "x64"
    } else {
        return Err(
            "This CPU architecture is unsupported by the Ghostex component store".to_string(),
        );
    };
    Ok(format!("{os}-{arch}"))
}

/// Where a component archive is downloaded from: GitHub's release downloads, or
/// `GHOSTEX_ON_DEMAND_BASE_URL` (any address in debug builds; an https one in release builds,
/// where a tester serves a build-only run's archives, tooling/release-gpui/linux-publish-components.sh).
/// Every archive is still checked against the sealed size, digest and signature.
pub(crate) fn download_url(repo: &str, tag: &str, asset_name: &str) -> String {
    let base = env::var("GHOSTEX_ON_DEMAND_BASE_URL")
        .ok()
        .filter(|base| cfg!(debug_assertions) || base.starts_with("https://"))
        .unwrap_or_else(|| format!("https://github.com/{repo}/releases/download"));
    format!("{}/{tag}/{asset_name}", base.trim_end_matches('/'))
}

/// CDXC:CefRuntime 2026-10-31 WHY:
/// The Linux setup window says "You're offline" and retries on its own only for a download that never reached the server, and keeps the raw error for everything else (an HTTP error, a bad download, a full disk), which must not read as a connection problem. The download decides it from the typed error, where it is known, and marks its message with this text, which survives the plain-string errors up to the window.
pub(crate) const NO_CONNECTION_MARK: &str = "(no connection)";

/// Whether a component store error is a download that could not reach the server.
pub(crate) fn is_no_connection_failure(message: &str) -> bool {
    message.contains(NO_CONNECTION_MARK)
}

/// Marks a download whose bytes could not be written on this computer (a full disk, a folder that
/// can't be written to), which is not the server's fault. It travels like [`NO_CONNECTION_MARK`].
const NOT_SAVED_MARK: &str = "(not saved)";

/// Whether a component store error is a download this computer could not save.
pub(crate) fn is_not_saved_failure(message: &str) -> bool {
    message.contains(NOT_SAVED_MARK)
}

/// Whether a `ureq` request error means the request never got an HTTP answer: DNS failure,
/// refused or unreachable host, dead proxy, timeout before headers, or a connection closed or
/// reset before any HTTP status arrived.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn ureq_request_error_is_no_connection(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::ConnectProxyFailed(_)
        | ureq::Error::Timeout(_) => true,
        ureq::Error::Io(error) => io_request_error_is_no_connection(error),
        _ => false,
    }
}

/// A socket error while connecting or waiting for the HTTP response headers; ureq wraps its own
/// errors inside `io::Error`.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn io_request_error_is_no_connection(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    if let Some(inner) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ureq::Error>())
    {
        return ureq_request_error_is_no_connection(inner);
    }
    matches!(
        error.kind(),
        ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::UnexpectedEof
            | ErrorKind::NotConnected
            | ErrorKind::TimedOut
            | ErrorKind::NetworkUnreachable
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkDown
            | ErrorKind::AddrNotAvailable
    )
        // std's fixed text for a getaddrinfo failure (no DNS), which has no ErrorKind of its own.
        || error.to_string().contains("failed to lookup address information")
}

/// Whether an `io::Error` from reading a response body represents a dropped or stalled transfer
/// rather than a local disk/file error.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn io_error_is_mid_transfer(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    if error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ureq::Error>())
        .is_some()
    {
        return true;
    }
    matches!(
        error.kind(),
        ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::UnexpectedEof
            | ErrorKind::TimedOut
            | ErrorKind::BrokenPipe
            | ErrorKind::NotConnected
            | ErrorKind::NetworkUnreachable
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkDown
    )
}

/// Whether a Windows `velopack::Error::Io` failed at the local file rather than while reading the
/// HTTP response body after the server answered.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn windows_io_error_is_not_saved(error: &std::io::Error) -> bool {
    error.raw_os_error().is_some() && !io_error_is_mid_transfer(error)
}

/// The same question for the Windows downloader's error: `Network(Http(_))` comes from the
/// request before response headers, whereas `Io(_)` comes from reading the body or writing the
/// file after the server already answered.
///
/// CDXC:CefRuntime 2026-11-30 WHY:
/// GitHub #889: only the Linux download marked a failure that never reached the server, so on Windows a download behind a dead proxy showed the raw "Network error … actively refused it. (os error 10061)" on the web runtime card instead of the plain "could not reach the download" notice. Each platform's download now decides it from its own typed error (the macOS one from curl's exit code and HTTP status).
#[cfg(target_os = "windows")]
fn velopack_error_is_no_connection(error: &velopack::Error) -> bool {
    match error {
        velopack::Error::Network(network) => match network.as_ref() {
            velopack::NetworkError::Http(error) => ureq_request_error_is_no_connection(error),
            velopack::NetworkError::Url(_) => false,
        },
        _ => false,
    }
}

/// Whether the Windows downloader failed at its file: the system's own error, and not one of a
/// mid-transfer read interruption.
#[cfg(target_os = "windows")]
fn velopack_error_is_not_saved(error: &velopack::Error) -> bool {
    matches!(error, velopack::Error::Io(io) if windows_io_error_is_not_saved(io))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CurlFailureKind {
    NoConnection,
    NotSaved,
    Server,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_curl_http_code(stdout: &str) -> Option<u16> {
    stdout
        .split_whitespace()
        .last()?
        .parse::<u16>()
        .ok()
        .filter(|code| *code > 0)
}

/// Classifies a failed curl transfer from its exit code, the last HTTP status it saw
/// (`--write-out %{http_code}`), and its final stderr line.
///
/// CDXC:FirstUseParts 2026-12-29 WHY:
/// Apple's curl 8.7.1 on macOS can exit with code 56 (`CURLE_RECV_ERROR`) instead of 22 on an
/// HTTP/2 404/403/5xx from GitHub, and also exits 56 or 28 when a connection drops in the middle
/// of a 200 body. Counting exit 56 blindly as `(no connection)` blamed the user's internet
/// whenever a part was missing on the server or a transfer broke mid-file. Passing
/// `--write-out %{http_code}` separates a server answer from a connection that never got one:
/// - Exit 23 is always a local file write error (`NotSaved`), even after HTTP 200.
/// - Exits 5, 6 and 7 never connected to the target host (`NoConnection`), even if an earlier
///   redirect left `http_code` at 3xx.
/// - A 4xx/5xx `http_code` (or curl's `The requested URL returned error:` message) means the
///   server answered with an error (`Server`), even if curl exited 56.
/// - A 2xx `http_code` means the server answered and the transfer failed mid-file (`Server`),
///   whether the peer closed cleanly (18), reset (56) or timed out (28).
/// - Otherwise (no response, `000`, or `3xx` from an earlier redirect hop), exits 28, 52, 55 and
///   56 mean the target server never answered (`NoConnection`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn classify_curl_failure(
    exit_code: Option<i32>,
    http_code: Option<u16>,
    last_stderr: Option<&str>,
) -> CurlFailureKind {
    match exit_code {
        Some(23) => CurlFailureKind::NotSaved,
        Some(5..=7) => CurlFailureKind::NoConnection,
        _ => match http_code {
            Some(200..=299) | Some(400..=599) => CurlFailureKind::Server,
            _ if last_stderr
                .is_some_and(|line| line.contains("The requested URL returned error:")) =>
            {
                CurlFailureKind::Server
            }
            _ if matches!(exit_code, Some(28 | 52 | 55 | 56)) => CurlFailureKind::NoConnection,
            _ => CurlFailureKind::Server,
        },
    }
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn format_curl_failure(
    url: &str,
    status: ExitStatus,
    http_code: Option<u16>,
    last_stderr: Option<&str>,
) -> String {
    let kind = classify_curl_failure(status.code(), http_code, last_stderr);
    let detail = last_stderr
        .map(|line| format!(": {line}"))
        .unwrap_or_default();
    match kind {
        CurlFailureKind::NoConnection => format!(
            "Could not download component asset from {url}: downloader exited with {status}{detail} {NO_CONNECTION_MARK}"
        ),
        CurlFailureKind::NotSaved => format!(
            "Could not download component asset from {url}: downloader exited with {status}{detail} {NOT_SAVED_MARK}"
        ),
        CurlFailureKind::Server => match http_code {
            Some(code @ 400..=599) => format!(
                "Could not download component asset from {url}: server returned HTTP {code} (downloader exited with {status}{detail})"
            ),
            Some(code @ 200..=299) => format!(
                "Could not download component asset from {url}: download stopped after HTTP {code} (downloader exited with {status}{detail})"
            ),
            _ => format!(
                "Could not download component asset from {url}: downloader exited with {status}{detail}"
            ),
        },
    }
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn download_with_curl(
    url: &str,
    destination: &Path,
    expected_size: u64,
    progress: &mut dyn FnMut(u64),
    retries: u8,
    max_time_secs: u64,
) -> Result<(), String> {
    let mut command = Command::new("/usr/bin/curl");
    let retries_arg = retries.to_string();
    let max_time_arg = max_time_secs.to_string();

    command
        .args([
            "--fail",
            "--location",
            "--retry",
            &retries_arg,
            "--max-time",
            &max_time_arg,
            "--silent",
            "--show-error",
            "--write-out",
            "%{http_code}\n",
            "--output",
        ])
        .arg(destination)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not launch component downloader for {url}: {error}"))?;
    let stderr_reader = child.stderr.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut captured = Vec::new();
            let mut chunk = [0_u8; 512];
            while let Ok(count) = pipe.read(&mut chunk) {
                if count == 0 {
                    break;
                }
                if captured.len() < 4096 {
                    let take = count.min(4096 - captured.len());
                    captured.extend_from_slice(&chunk[..take]);
                }
            }
            String::from_utf8_lossy(&captured).into_owned()
        })
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if expected_size > 0 {
                    let downloaded_bytes = fs::metadata(destination)
                        .map(|metadata| metadata.len())
                        .unwrap_or(0);
                    progress(downloaded_bytes);
                }
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(handle) = stderr_reader {
                    let _ = handle.join();
                }
                return Err(format!(
                    "Could not monitor component downloader for {url}: {error}"
                ));
            }
        }
    };
    let mut stdout = String::new();
    if let Some(pipe) = child.stdout.take() {
        let _ = pipe.take(256).read_to_string(&mut stdout);
    }
    let stderr = stderr_reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if expected_size > 0 {
        let downloaded_bytes = fs::metadata(destination)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        progress(downloaded_bytes);
    }
    if status.success() {
        flush_file_best_effort(destination);
        Ok(())
    } else {
        let http_code = parse_curl_http_code(&stdout);
        let last_stderr = stderr
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty());
        Err(format_curl_failure(url, status, http_code, last_stderr))
    }
}

#[cfg(target_os = "linux")]
fn download_with_ureq(
    url: &str,
    destination: &Path,
    progress: &mut dyn FnMut(u64),
    attempts: u64,
    timeout: Duration,
) -> Result<(), String> {
    let tls_config = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .tls_config(tls_config)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut last_error = None;

    for attempt in 1..=attempts {
        let result = (|| -> Result<(), String> {
            let mut response = agent.get(url).call().map_err(|error| {
                format!(
                    "HTTPS request failed{}: {error}",
                    no_connection_mark(ureq_request_error_is_no_connection(&error))
                )
            })?;
            let mut file = File::create(destination).map_err(|error| {
                format!(
                    "Could not create component download {} {NOT_SAVED_MARK}: {error}",
                    destination.display()
                )
            })?;
            let mut reader = response.body_mut().as_reader();
            let mut buffer = [0_u8; 64 * 1024];
            let mut downloaded_bytes = 0_u64;

            loop {
                // The server already answered with response headers; a connection cut or timeout
                // here interrupted the file mid-transfer, not a failure to reach the server.
                let count = reader
                    .read(&mut buffer)
                    .map_err(|error| format!("HTTPS response read failed: {error}"))?;
                if count == 0 {
                    break;
                }
                file.write_all(&buffer[..count]).map_err(|error| {
                    format!("Component download write failed {NOT_SAVED_MARK}: {error}")
                })?;
                downloaded_bytes = downloaded_bytes.saturating_add(count as u64);
                progress(downloaded_bytes);
            }
            file.sync_all().map_err(|error| {
                format!("Could not finish component download {NOT_SAVED_MARK}: {error}")
            })?;
            Ok(())
        })();

        match result {
            Ok(()) => return Ok(()),
            Err(error) => {
                last_error = Some(error);
                if attempt < attempts {
                    thread::sleep(Duration::from_millis(500 * attempt));
                }
            }
        }
    }

    Err(format!(
        "Could not download component asset from {url}: {}",
        last_error.unwrap_or_else(|| "the HTTPS request failed".to_string())
    ))
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn no_connection_mark(is_no_connection: bool) -> String {
    if is_no_connection {
        format!(" {NO_CONNECTION_MARK}")
    } else {
        String::new()
    }
}

pub(crate) fn download(
    url: &str,
    destination: &Path,
    expected_size: u64,
    progress: &mut dyn FnMut(u64),
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        /*
        CDXC:PlatformSupport 2026-08-16:
        Do not resolve and launch an arbitrary curl.exe from the customer's
        PATH. Windows installations already carry Velopack's in-process HTTPS
        stack for signed application updates; use that same deterministic
        downloader for sealed CEF/code-server assets so a broken or shadowed
        system curl cannot strand Ghostex during first launch. The component
        store still owns exact-size and SHA-256 verification after download.
        */
        let mut last_error = None;
        for attempt in 1..=3 {
            if attempt > 1 {
                let _ = fs::remove_file(destination);
            }
            // Match the 15-minute ceiling used on Linux and macOS so a stalled network cannot
            // hang first-launch downloads indefinitely.
            let http_options = velopack::download::HttpOptions {
                Headers: Vec::new(),
                TimeoutMilliseconds: 900_000,
            };
            let result = velopack::download::download_url_to_file(
                url,
                destination,
                Some(&http_options),
                |percent: i16| {
                    if expected_size > 0 {
                        let downloaded =
                            expected_size.saturating_mul(percent.clamp(0, 100) as u64) / 100;
                        progress(downloaded);
                    }
                },
            );
            match result {
                Ok(()) => {
                    flush_file_best_effort(destination);
                    if expected_size > 0 {
                        progress(expected_size);
                    }
                    return Ok(());
                }
                Err(error) => {
                    let mark = if velopack_error_is_not_saved(&error) {
                        format!(" {NOT_SAVED_MARK}")
                    } else {
                        no_connection_mark(velopack_error_is_no_connection(&error))
                    };
                    last_error = Some(format!("HTTPS request failed{mark}: {error}"));
                    if attempt < 3 {
                        thread::sleep(Duration::from_millis(500 * attempt));
                    }
                }
            }
        }
        return Err(format!(
            "Could not download component asset from {url}: {}",
            last_error.unwrap_or_else(|| "the HTTPS request failed".to_string())
        ));
    }

    #[cfg(target_os = "linux")]
    {
        /*
        CDXC:PlatformSupport 2026-08-16:
        Installed Ghostex must not depend on a PATH-resolved curl process for
        its first-launch CEF download. Stream through an in-process HTTPS
        client using the Linux system certificate verifier, keep the existing
        bounded retries, and surface the actual request/read/write error. The
        component store still verifies the exact byte count and sealed SHA-256
        before the archive can become an installed runtime.
        */
        let _ = expected_size;
        download_with_ureq(url, destination, progress, 3, Duration::from_secs(900))
    }

    #[cfg(target_os = "macos")]
    {
        download_with_curl(url, destination, expected_size, progress, 2, 900)
    }
}

pub(crate) fn verify_file(
    path: &Path,
    expected_sha256: &str,
    expected_size: u64,
) -> Result<(), String> {
    let metadata = fs::metadata(path).map_err(|error| {
        format!(
            "Could not inspect downloaded component asset {}: {error}",
            path.display()
        )
    })?;
    if metadata.len() != expected_size {
        return Err(format!(
            "Downloaded component asset size mismatch: expected {expected_size} bytes, received {} bytes",
            metadata.len()
        ));
    }
    let mut file = File::open(path).map_err(|error| {
        format!(
            "Could not open downloaded component asset {}: {error}",
            path.display()
        )
    })?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 128 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|error| {
            format!(
                "Could not hash downloaded component asset {}: {error}",
                path.display()
            )
        })?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    let actual = hex::encode(digest.finalize());
    if actual != expected_sha256 {
        return Err("Downloaded component asset failed SHA-256 verification against the app's sealed manifest".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(all(unix, not(target_os = "linux")))]
    use std::io::Write as _;
    use std::io::{Error as IoError, ErrorKind};
    #[cfg(unix)]
    use std::net::TcpListener;
    #[cfg(unix)]
    use std::sync::Arc;
    #[cfg(unix)]
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_download_that_never_reached_the_server_is_no_connection() {
        // What 10.41.0 printed in the AppImage catalog's offline test: getaddrinfo found no DNS.
        let dns = ureq::Error::Io(IoError::other(
            "failed to lookup address information: Temporary failure in name resolution",
        ));
        assert!(ureq_request_error_is_no_connection(&dns));
        for error in [
            ureq::Error::HostNotFound,
            ureq::Error::ConnectionFailed,
            ureq::Error::Io(IoError::from(ErrorKind::NetworkUnreachable)),
            ureq::Error::Io(IoError::from(ErrorKind::NetworkDown)),
            ureq::Error::Io(IoError::from(ErrorKind::ConnectionRefused)),
            ureq::Error::Io(IoError::from(ErrorKind::ConnectionReset)),
            ureq::Error::Io(IoError::from(ErrorKind::UnexpectedEof)),
            ureq::Error::Io(IoError::from(ErrorKind::TimedOut)),
        ] {
            assert!(ureq_request_error_is_no_connection(&error), "{error}");
        }
    }

    #[test]
    fn a_server_answer_a_bad_download_or_a_full_disk_is_not_no_connection() {
        for error in [
            ureq::Error::StatusCode(404),
            ureq::Error::StatusCode(403),
            ureq::Error::StatusCode(500),
            ureq::Error::StatusCode(503),
            ureq::Error::BodyStalled,
            ureq::Error::BadUri("nope".to_string()),
            ureq::Error::Tls("certificate rejected"),
            ureq::Error::Io(IoError::from(ErrorKind::StorageFull)),
            ureq::Error::Io(IoError::from(ErrorKind::PermissionDenied)),
        ] {
            assert!(!ureq_request_error_is_no_connection(&error), "{error}");
        }
    }

    #[test]
    fn windows_body_read_interruption_is_neither_no_connection_nor_not_saved() {
        for error in [
            IoError::from(ErrorKind::ConnectionReset),
            IoError::from(ErrorKind::ConnectionAborted),
            IoError::from(ErrorKind::UnexpectedEof),
            IoError::from(ErrorKind::TimedOut),
            IoError::other(ureq::Error::BodyStalled),
            IoError::other(ureq::Error::ConnectionFailed),
        ] {
            assert!(io_error_is_mid_transfer(&error), "{error}");
            assert!(!windows_io_error_is_not_saved(&error), "{error}");
        }
        // Simulate a real OS error code for ECONNRESET vs ENOSPC / EACCES.
        #[cfg(unix)]
        {
            let reset = IoError::from_raw_os_error(libc::ECONNRESET);
            assert!(io_error_is_mid_transfer(&reset));
            assert!(!windows_io_error_is_not_saved(&reset));

            let disk_full = IoError::from_raw_os_error(libc::ENOSPC);
            assert!(!io_error_is_mid_transfer(&disk_full));
            assert!(windows_io_error_is_not_saved(&disk_full));

            let denied = IoError::from_raw_os_error(libc::EACCES);
            assert!(!io_error_is_mid_transfer(&denied));
            assert!(windows_io_error_is_not_saved(&denied));
        }
    }

    #[test]
    fn curl_classification_distinguishes_server_answers_mid_file_cuts_and_no_answer() {
        assert_eq!(parse_curl_http_code("000\n"), None);
        assert_eq!(parse_curl_http_code(""), None);
        assert_eq!(parse_curl_http_code("404\n"), Some(404));
        assert_eq!(parse_curl_http_code("200\n"), Some(200));

        // Apple curl 8.7.1 HTTP/2 bug: exit 56 when the server answered 404/403/5xx.
        for code in [401, 403, 404, 500, 502, 503] {
            assert_eq!(
                classify_curl_failure(Some(56), Some(code), None),
                CurlFailureKind::Server,
                "exit 56 with HTTP {code}"
            );
            assert_eq!(
                classify_curl_failure(Some(22), Some(code), None),
                CurlFailureKind::Server,
                "exit 22 with HTTP {code}"
            );
        }
        // Belt-and-suspenders if stderr reports an HTTP status error even without http_code.
        assert_eq!(
            classify_curl_failure(
                Some(56),
                None,
                Some("curl: (56) The requested URL returned error: 404")
            ),
            CurlFailureKind::Server
        );

        // Mid-file cuts after HTTP 200 (FIN=18, RST=56, timeout=28) are Server, not NoConnection.
        for exit in [18, 28, 56] {
            assert_eq!(
                classify_curl_failure(Some(exit), Some(200), None),
                CurlFailureKind::Server,
                "mid-file exit {exit}"
            );
        }

        // No answer before headers (proxy/DNS/refused/timeout/FIN/send/RST), including after 302.
        for http in [None, Some(302)] {
            for exit in [5, 6, 7, 28, 52, 55, 56] {
                assert_eq!(
                    classify_curl_failure(Some(exit), http, None),
                    CurlFailureKind::NoConnection,
                    "no-answer exit {exit} http {http:?}"
                );
            }
        }

        // Disk/write error is always NotSaved, even after HTTP 200.
        assert_eq!(
            classify_curl_failure(Some(23), Some(200), None),
            CurlFailureKind::NotSaved
        );
        assert_eq!(
            classify_curl_failure(Some(23), None, None),
            CurlFailureKind::NotSaved
        );

        // TLS/certificate failure is not NoConnection.
        assert_eq!(
            classify_curl_failure(Some(60), None, None),
            CurlFailureKind::Server
        );
    }

    #[test]
    fn the_mark_survives_into_the_message_the_window_reads() {
        let error = ureq::Error::Io(IoError::other(
            "failed to lookup address information: Temporary failure in name resolution",
        ));
        let message = format!(
            "Could not download component asset from https://github.com/x: HTTPS request failed{}: {error}",
            no_connection_mark(ureq_request_error_is_no_connection(&error))
        );
        assert!(is_no_connection_failure(&message), "{message}");
        let not_found = format!(
            "HTTPS request failed{}: {}",
            no_connection_mark(ureq_request_error_is_no_connection(
                &ureq::Error::StatusCode(404)
            )),
            ureq::Error::StatusCode(404)
        );
        assert!(!is_no_connection_failure(&not_found), "{not_found}");
        assert!(!is_no_connection_failure(
            "Component download write failed: No space left on device (os error 28)"
        ));
        assert!(!is_no_connection_failure(
            "Downloaded component asset failed SHA-256 verification against the app's sealed manifest"
        ));
    }

    #[cfg(unix)]
    struct LocalTestServer {
        port: u16,
        closed_port: u16,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    #[cfg(unix)]
    impl LocalTestServer {
        fn start() -> Self {
            let closed = TcpListener::bind("127.0.0.1:0").expect("bind closed port probe");
            let closed_port = closed.local_addr().expect("closed addr").port();
            drop(closed);

            let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
            listener
                .set_nonblocking(true)
                .expect("set test server nonblocking");
            let port = listener.local_addr().expect("server addr").port();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = stop.clone();

            let handle = thread::spawn(move || {
                while !stop_flag.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let stop_conn = stop_flag.clone();
                            thread::spawn(move || {
                                handle_test_connection(stream, port, closed_port, &stop_conn);
                            });
                        }
                        Err(error) if error.kind() == ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });

            Self {
                port,
                closed_port,
                stop,
                handle: Some(handle),
            }
        }

        fn url(&self, path: &str) -> String {
            format!("http://127.0.0.1:{}{path}", self.port)
        }

        fn closed_url(&self) -> String {
            format!("http://127.0.0.1:{}/missing", self.closed_port)
        }
    }

    #[cfg(unix)]
    impl Drop for LocalTestServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    #[cfg(unix)]
    fn force_tcp_rst(stream: &std::net::TcpStream) {
        use std::os::unix::io::AsRawFd as _;
        let linger = libc::linger {
            l_onoff: 1,
            l_linger: 0,
        };
        unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_LINGER,
                (&linger as *const libc::linger).cast(),
                std::mem::size_of::<libc::linger>() as libc::socklen_t,
            );
        }
    }

    #[cfg(unix)]
    fn handle_test_connection(
        mut stream: std::net::TcpStream,
        port: u16,
        closed_port: u16,
        stop: &AtomicBool,
    ) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut req = [0_u8; 4096];
        let Ok(read) = stream.read(&mut req) else {
            return;
        };
        if read == 0 {
            return;
        }
        let head = String::from_utf8_lossy(&req[..read]);
        let path = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("/");
        match path {
            "/ok" => {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello");
            }
            "/404" => {
                let _ = stream
                    .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nnot found");
            }
            "/403" => {
                let _ = stream
                    .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 9\r\n\r\nforbidden");
            }
            "/500" => {
                let _ = stream.write_all(
                    b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\n\r\nboom",
                );
            }
            "/503" => {
                let _ = stream.write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\n\r\nbusy",
                );
            }
            "/fin-before" => {}
            "/rst-before" => {
                force_tcp_rst(&stream);
            }
            "/stall-before" => {
                let deadline = std::time::Instant::now() + Duration::from_secs(3);
                while !stop.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(20));
                }
            }
            "/fin-mid" => {
                let mut payload = b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\n\r\n".to_vec();
                payload.extend_from_slice(&[b'a'; 512]);
                let _ = stream.write_all(&payload);
            }
            "/rst-mid" => {
                let mut payload = b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\n\r\n".to_vec();
                payload.extend_from_slice(&[b'a'; 512]);
                let _ = stream.write_all(&payload);
                let _ = stream.flush();
                thread::sleep(Duration::from_millis(40));
                force_tcp_rst(&stream);
            }
            "/stall-mid" => {
                let mut payload = b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\n\r\n".to_vec();
                payload.extend_from_slice(&[b'a'; 512]);
                let _ = stream.write_all(&payload);
                let _ = stream.flush();
                let deadline = std::time::Instant::now() + Duration::from_secs(3);
                while !stop.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(20));
                }
            }
            "/redirect-dead" => {
                let reply = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{closed_port}/file\r\nContent-Length: 0\r\n\r\n"
                );
                let _ = stream.write_all(reply.as_bytes());
            }
            "/redirect-rst-before" => {
                let reply = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/rst-before\r\nContent-Length: 0\r\n\r\n"
                );
                let _ = stream.write_all(reply.as_bytes());
            }
            "/redirect-404" => {
                let reply = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/404\r\nContent-Length: 0\r\n\r\n"
                );
                let _ = stream.write_all(reply.as_bytes());
            }
            _ => {
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            }
        }
    }

    #[cfg(unix)]
    fn assert_local_server_cases(name: &str, fetch: &dyn Fn(&str, &Path) -> Result<(), String>) {
        let server = LocalTestServer::start();
        let dir = env::temp_dir().join(format!(
            "ghostex-asset-download-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");

        // Happy path.
        let ok_file = dir.join("ok.bin");
        fetch(&server.url("/ok"), &ok_file).expect("200 OK download should succeed");
        assert_eq!(fs::read(&ok_file).expect("read ok file"), b"hello");

        // Server answered with HTTP error: never NoConnection and never NotSaved.
        for path in ["/404", "/403", "/500", "/503", "/redirect-404"] {
            let dest = dir.join(format!("{}.bin", path.trim_start_matches('/')));
            let error =
                fetch(&server.url(path), &dest).expect_err(&format!("{name} {path} should fail"));
            assert!(
                !is_no_connection_failure(&error),
                "{name} {path} wrongly marked no-connection: {error}"
            );
            assert!(
                !is_not_saved_failure(&error),
                "{name} {path} wrongly marked not-saved: {error}"
            );
        }

        // No answer from server: always NoConnection.
        for (label, url) in [
            ("refused", server.closed_url()),
            ("fin-before", server.url("/fin-before")),
            ("rst-before", server.url("/rst-before")),
            ("stall-before", server.url("/stall-before")),
            ("redirect-dead", server.url("/redirect-dead")),
            ("redirect-rst-before", server.url("/redirect-rst-before")),
        ] {
            let dest = dir.join(format!("{label}.bin"));
            let error = fetch(&url, &dest).expect_err(&format!("{name} {label} should fail"));
            assert!(
                is_no_connection_failure(&error),
                "{name} {label} should be marked no-connection: {error}"
            );
            assert!(
                !is_not_saved_failure(&error),
                "{name} {label} wrongly marked not-saved: {error}"
            );
        }

        // Connection cut or stalled in the middle of a file: Server (neither NoConnection nor NotSaved).
        for path in ["/fin-mid", "/rst-mid", "/stall-mid"] {
            let dest = dir.join(format!("{}.bin", path.trim_start_matches('/')));
            let error =
                fetch(&server.url(path), &dest).expect_err(&format!("{name} {path} should fail"));
            assert!(
                !is_no_connection_failure(&error),
                "{name} {path} mid-file cut wrongly marked no-connection: {error}"
            );
            assert!(
                !is_not_saved_failure(&error),
                "{name} {path} mid-file cut wrongly marked not-saved: {error}"
            );
        }

        // Unwritable destination: NotSaved, not NoConnection.
        let unwritable = dir.join("missing-parent").join("part.bin");
        let error = fetch(&server.url("/ok"), &unwritable)
            .expect_err(&format!("{name} unwritable destination should fail"));
        assert!(
            is_not_saved_failure(&error),
            "{name} unwritable destination should be marked not-saved: {error}"
        );
        assert!(
            !is_no_connection_failure(&error),
            "{name} unwritable destination wrongly marked no-connection: {error}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_ureq_downloader_classifies_local_server_cases() {
        assert_local_server_cases("ureq", &|url, dest| {
            download_with_ureq(url, dest, &mut |_| {}, 1, Duration::from_secs(1))
        });
    }

    #[cfg(unix)]
    #[test]
    fn macos_curl_downloader_classifies_local_server_cases() {
        if !Path::new("/usr/bin/curl").is_file() {
            return;
        }
        assert_local_server_cases("curl", &|url, dest| {
            download_with_curl(url, dest, 10_000, &mut |_| {}, 0, 1)
        });
    }
}
