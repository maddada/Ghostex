//! Running the scanner one-shot: `ghostex-storage <verb>`, one request JSON line on stdin, then
//! newline-delimited `HelperLine`s on stdout until a `result` or `error` line.

use std::io::{BufRead as _, BufReader, Write as _};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use ghostex_gx_protocol::storage_component::{
    RemoveRequest, RemoveResult, ScanProgress, ScanRequest, ScanResult, SizesRequest, SizesResult,
    STORAGE_PROTOCOL_VERSION,
};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::server::AppState;

/// Maximum silence from `ghostex-storage` between progress/result lines before killing it so a
/// hung scanner cannot hold `storage_extension::cleanup::RUNNING` indefinitely.
fn idle_timeout_for(verb: &str) -> Duration {
    match verb {
        "sizes" => Duration::from_secs(60),
        _ => Duration::from_secs(5 * 60),
    }
}

/// Runs `verb` with `request` (blocking), calling `progress` for each progress line, and returns the
/// result line's payload.
fn run<T: DeserializeOwned>(
    verb: &str,
    request: &impl serde::Serialize,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<T, String> {
    let installed = super::install::installed()
        .ok_or_else(|| "Storage isn't installed on this computer.".to_string())?;
    let mut child = Command::new(&installed.binary)
        .arg(verb)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start the disk scanner: {error}"))?;
    let line = serde_json::to_string(request).map_err(|error| error.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(line.as_bytes());
        let _ = stdin.write_all(b"\n");
    }
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "The disk scanner gave no output.".to_string())?;
    let (tx, rx) = mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else {
                break;
            };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let idle_timeout = idle_timeout_for(verb);
    let mut answer: Option<Result<T, String>> = None;
    let mut timed_out = false;
    loop {
        let line = match rx.recv_timeout(idle_timeout) {
            Ok(line) => line,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                timed_out = true;
                break;
            }
        };
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match value.get("type").and_then(Value::as_str) {
            Some("progress") => {
                if let Ok(update) = serde_json::from_value::<ScanProgress>(value) {
                    progress(update);
                }
            }
            Some("result") => {
                answer =
                    Some(serde_json::from_value::<T>(value).map_err(|error| {
                        format!("The disk scanner's answer is unreadable: {error}")
                    }));
                break;
            }
            Some("error") => {
                answer = Some(Err(value
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("The disk scanner failed.")
                    .to_string()));
                break;
            }
            _ => {}
        }
    }
    drop(rx);
    if timed_out {
        let _ = child.kill();
        let _ = child.wait();
        // Detach the stdout reader on timeout: a descendant that inherited stdout would otherwise
        // keep the pipe open and block `.join()` past the timeout.
        drop(reader);
        return Err("The disk scanner timed out without answering.".to_string());
    }
    let finish_deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut killed = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) if std::time::Instant::now() < finish_deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                killed = true;
                break;
            }
        }
    }
    if killed {
        drop(reader);
    } else {
        let _ = reader.join();
    }
    answer.unwrap_or_else(|| Err("The disk scanner stopped without an answer.".to_string()))
}

pub(super) fn scan(
    state: &AppState,
    root: &str,
    fresh: bool,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<ScanResult, String> {
    let cache = super::install::cache_dir(state);
    let _ = std::fs::create_dir_all(&cache);
    run(
        "scan",
        &ScanRequest {
            protocol: STORAGE_PROTOCOL_VERSION,
            root: root.to_string(),
            cache_dir: cache.display().to_string(),
            depth: 6,
            max_children: 40,
            fresh,
        },
        progress,
    )
}

/// The size of each path, or `None` without the scanner (or when it failed).
pub(super) fn sizes(state: &AppState, paths: Vec<String>) -> Option<SizesResult> {
    super::install::installed()?;
    if paths.is_empty() {
        return Some(SizesResult::default());
    }
    let cache = super::install::cache_dir(state);
    let _ = std::fs::create_dir_all(&cache);
    run(
        "sizes",
        &SizesRequest {
            protocol: STORAGE_PROTOCOL_VERSION,
            cache_dir: cache.display().to_string(),
            paths,
        },
        &mut |_| {},
    )
    .ok()
}

pub(super) fn remove(request: RemoveRequest) -> Result<RemoveResult, String> {
    run("remove", &request, &mut |_| {})
}
