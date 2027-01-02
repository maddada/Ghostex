// C1 wave-1 deferred split: apps/desktop/src/app/helpers/remote.rs (~8.2k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds the standalone GhostexEditor daemon
// resolution and front/prewarm integration. See
// docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::{
    env,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

use crate::app::consts::*;
use crate::app::helpers::agents_hub::agent_hook_status::*;
use crate::app::helpers::os_cli::command_exec::*;
use crate::app::helpers::os_cli::folder_stats_and_zmx::*;
use crate::app::helpers::os_cli::spawn_reaped::*;
#[cfg(any(target_os = "linux", target_os = "windows", test))]
use crate::app::helpers::project::open_target_scan::*;
use crate::app::helpers::remote::install::*;
use crate::app::window::hey_ghostex_setup_modal::*;
use crate::prelude::*;
use crate::shared_settings;
use crate::windows_terminal_backend;

const PROMPT_EDITOR_BACKEND_KEY: &str = "promptEditorBackend";

/// CDXC:PromptEditor 2026-12-29 WHY:
/// The settings file holds only what was saved. A new install has nothing there, Settings shows the
/// default (Ghostex's editor) as picked, and Ctrl+G still opened vi until someone saved the setting.
pub(crate) fn gpui_prompt_editor_backend_setting_is_monaco() -> bool {
    prompt_editor_backend_is_monaco(
        shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get(PROMPT_EDITOR_BACKEND_KEY),
    )
}

/// The saved pick, else the default of the settings catalog.
fn prompt_editor_backend_is_monaco(saved: Option<&serde_json::Value>) -> bool {
    saved.and_then(serde_json::Value::as_str).or_else(|| {
        ghostex_settings_catalog::default_value(PROMPT_EDITOR_BACKEND_KEY)
            .and_then(|default| default.as_str())
    }) == Some("monaco")
}

/// Whether a missing editor is worth a warning: Ghostex's editor is picked, the terminals can use
/// it, and this app comes with it or the user saved that pick. The Linux packages have no editor, so
/// there the default alone is no reason to tell someone to reinstall Ghostex.
pub(crate) fn gpui_prompt_editor_is_expected() -> bool {
    gpui_prompt_editor_backend_setting_is_monaco()
        && !terminals_run_in_wsl()
        && (cfg!(not(target_os = "linux"))
            || shared_settings::shared_sidebar_settings_snapshot()
                .object()
                .contains_key(PROMPT_EDITOR_BACKEND_KEY))
}

/// CDXC:PromptEditor 2026-09-16 WHY:
/// WSL's Linux CLI cannot open the native helper's named pipe; preserve its machine-editor capability until that cross-environment bridge exists.
fn terminals_run_in_wsl() -> bool {
    #[cfg(windows)]
    {
        windows_terminal_backend::current_preference()
            == windows_terminal_backend::WindowsTerminalBackendPreference::Wsl
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Whether the key that is about to go to a terminal opens a window of the machine's own editor.
/// In WSL the editor runs in the terminal itself.
#[cfg(target_os = "windows")]
pub(crate) fn gpui_prompt_editor_opens_machine_editor() -> bool {
    !terminals_run_in_wsl()
        && !(gpui_prompt_editor_backend_setting_is_monaco()
            && gpui_resolved_ghostex_editor_executable().is_some())
}

pub(crate) fn gpui_current_zmx_prompt_editor_attach_mode_is_monaco() -> bool {
    // An editor that isn't here yet counts: Ctrl+G downloads it before it reaches the terminal
    // (terminal_sync/prompt_editor.rs).
    gpui_prompt_editor_backend_setting_is_monaco()
        && !terminals_run_in_wsl()
        && (gpui_resolved_ghostex_editor_executable().is_some()
            || crate::app::first_use::obtainable(crate::app::first_use::PROMPT_EDITOR))
}

pub(crate) fn gpui_resolved_ghostex_editor_executable() -> Option<PathBuf> {
    env::var_os("GHOSTEX_EDITOR_APP")
        .and_then(|value| gpui_ghostex_editor_executable_candidate(PathBuf::from(value)))
        .or_else(gpui_default_ghostex_editor_executable)
}

/// The first-use part: a release leaves the editor out of the app (packages/first-use/parts.json).
/// It is version-matched like the bundled one, so it comes before any standalone install.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn gpui_downloaded_ghostex_editor_executable() -> Option<PathBuf> {
    let folder = crate::app::first_use::installed(crate::app::first_use::PROMPT_EDITOR)?;
    let program = if cfg!(target_os = "macos") {
        "GhostexEditor.app"
    } else {
        "GhostexEditor.exe"
    };
    gpui_ghostex_editor_executable_candidate(folder.join(program))
}

#[cfg(target_os = "macos")]
pub(crate) fn gpui_default_ghostex_editor_executable() -> Option<PathBuf> {
    /*
    Packaged builds ship the daemon at Contents/Resources/GhostexEditor.app, so
    prefer the app-owned copy: it is version-matched and signed with the same
    team as the app that launches it. Standalone installs and the source
    checkout stay as fallbacks for development bundles that ship no helper.
    */
    gpui_app_bundle_resources_dir()
        .and_then(|resources_dir| {
            gpui_ghostex_editor_executable_candidate(resources_dir.join("GhostexEditor.app"))
        })
        .or_else(gpui_downloaded_ghostex_editor_executable)
        .or_else(|| {
            gpui_ghostex_editor_executable_candidate(
                gpui_home_dir().join("Applications/GhostexEditor.app"),
            )
        })
        .or_else(|| {
            gpui_ghostex_editor_executable_candidate(PathBuf::from(
                "/Applications/GhostexEditor.app",
            ))
        })
        .or_else(|| {
            gpui_ghostex_editor_executable_candidate(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../editor/dist/GhostexEditor.app"),
            )
        })
}

#[cfg(target_os = "linux")]
pub(crate) fn gpui_default_ghostex_editor_executable() -> Option<PathBuf> {
    gpui_ghostex_editor_executable_candidate(gpui_home_dir().join(".local/bin/ghostex-editor"))
        .or_else(|| {
            gpui_ghostex_editor_executable_candidate(PathBuf::from("/usr/local/bin/ghostex-editor"))
        })
        .or_else(|| {
            gpui_ghostex_editor_executable_candidate(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../editor/dist/desktop/ghostex-editor"),
            )
        })
}

#[cfg(target_os = "windows")]
pub(crate) fn gpui_default_ghostex_editor_executable() -> Option<PathBuf> {
    env::current_exe()
        .ok()
        .and_then(|executable| ghostex_editor_client::bundled_executable(&executable))
        .or_else(gpui_downloaded_ghostex_editor_executable)
        .or_else(|| {
            env::var_os("LOCALAPPDATA").and_then(|value| {
                gpui_ghostex_editor_executable_candidate(
                    PathBuf::from(value).join("Ghostex/GhostexEditor/GhostexEditor.exe"),
                )
            })
        })
        .or_else(|| {
            gpui_ghostex_editor_executable_candidate(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../editor/dist/desktop/GhostexEditor.exe"),
            )
        })
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn gpui_default_ghostex_editor_executable() -> Option<PathBuf> {
    None
}

pub(crate) fn gpui_ghostex_editor_executable_candidate(candidate: PathBuf) -> Option<PathBuf> {
    let executable = if gpui_is_dir(&candidate)
        && candidate
            .extension()
            .and_then(|extension| extension.to_str())
            == Some("app")
    {
        candidate.join("Contents/MacOS/GhostexEditor")
    } else {
        candidate
    };
    gpui_is_executable_file(&executable).then_some(executable)
}

#[cfg(windows)]
pub(crate) fn gpui_ghostex_editor_socket_path() -> PathBuf {
    env::var_os("GHOSTEX_EDITOR_SOCKET")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(ghostex_editor_client::default_pipe_path()))
}

/// Socket resolution mirror of the daemon's `resolveSocketPath`
/// (apps/editor/macos DaemonSupport.swift ↔ scripts/ghostex-cli.mjs): env
/// override, then the shared Ghostex runtime directory.
#[cfg(unix)]
pub(crate) fn gpui_ghostex_editor_socket_path() -> PathBuf {
    if let Some(path) = env::var_os("GHOSTEX_EDITOR_SOCKET")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
    {
        return path;
    }
    shared_settings::ghostex_storage_paths()
        .runtime_dir
        .join("ghostex-editor.sock")
}

#[cfg(any(unix, windows))]
pub(crate) fn gpui_ghostex_editor_daemon_request(
    request: &serde_json::Value,
) -> Option<serde_json::Value> {
    use std::io::{BufRead as _, BufReader, Write as _};
    #[cfg(unix)]
    let mut stream =
        std::os::unix::net::UnixStream::connect(gpui_ghostex_editor_socket_path()).ok()?;
    #[cfg(windows)]
    let mut stream = ghostex_editor_client::PipeStream::connect(
        &gpui_ghostex_editor_socket_path().to_string_lossy(),
        Duration::from_millis(750),
    )
    .ok()?;
    let timeout = Some(Duration::from_millis(750));
    stream.set_read_timeout(timeout).ok()?;
    #[cfg(unix)]
    stream.set_write_timeout(timeout).ok()?;
    let mut line = serde_json::to_string(request).ok()?;
    line.push('\n');
    stream.write_all(line.as_bytes()).ok()?;
    let mut response_line = String::new();
    BufReader::new(stream).read_line(&mut response_line).ok()?;
    serde_json::from_str(response_line.trim()).ok()
}

#[cfg(not(unix))]
pub(crate) fn gpui_ghostex_editor_daemon_ping_open_count() -> Option<u64> {
    #[cfg(any(unix, windows))]
    {
        gpui_ghostex_editor_daemon_request(
            &serde_json::json!({"v": GHOSTEX_EDITOR_PROTOCOL_VERSION, "type": "ping"}),
        )
        .and_then(|response| {
            response
                .get("openCount")
                .and_then(serde_json::Value::as_u64)
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

/// Process-wide push subscription to GhostexEditor's `watch` protocol (EditorDaemon.swift /
/// apps/editor/desktop/src/requests.rs) so Ghostex learns about openCount changes immediately
/// without polling `ping` every 2 seconds across both processes.
#[cfg(unix)]
pub(crate) fn gpui_ghostex_editor_daemon_subscribe_open_count()
-> futures::channel::mpsc::UnboundedReceiver<bool> {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::sync::{LazyLock, Mutex};

    struct WatchHub {
        open: bool,
        subscribers: Vec<futures::channel::mpsc::UnboundedSender<bool>>,
    }

    static HUB: LazyLock<Mutex<WatchHub>> = LazyLock::new(|| {
        let hub = Mutex::new(WatchHub {
            open: false,
            subscribers: Vec::new(),
        });
        let _ = std::thread::Builder::new()
            .name("ghostex-editor-watch".to_string())
            .spawn(|| {
                let publish = |open: bool| {
                    let mut guard = HUB.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.open == open {
                        return;
                    }
                    guard.open = open;
                    guard
                        .subscribers
                        .retain(|tx| tx.unbounded_send(open).is_ok());
                };
                const WATCH_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
                const WATCH_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(60);
                const WATCH_HEARTBEAT_REPLY_TIMEOUT: Duration = Duration::from_secs(5);
                let watch_line =
                    format!("{{\"v\":{GHOSTEX_EDITOR_PROTOCOL_VERSION},\"type\":\"watch\"}}\n");
                let ping_line =
                    format!("{{\"v\":{GHOSTEX_EDITOR_PROTOCOL_VERSION},\"type\":\"ping\"}}\n");
                loop {
                    let socket_path = gpui_ghostex_editor_socket_path();
                    if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(&socket_path) {
                        let _ = stream.set_write_timeout(Some(Duration::from_millis(750)));
                        if stream.write_all(watch_line.as_bytes()).is_ok() {
                            let _ = stream.set_read_timeout(Some(WATCH_HANDSHAKE_TIMEOUT));
                            let mut reader = BufReader::new(stream);
                            let mut line = String::new();
                            let handshake_ok = match reader.read_line(&mut line) {
                                Ok(n) if n > 0 => {
                                    if let Ok(value) =
                                        serde_json::from_str::<serde_json::Value>(line.trim())
                                        && value.get("type").and_then(serde_json::Value::as_str)
                                            == Some("watching")
                                    {
                                        if let Some(count) = value
                                            .get("openCount")
                                            .and_then(serde_json::Value::as_u64)
                                        {
                                            publish(count > 0);
                                        }
                                        true
                                    } else {
                                        false
                                    }
                                }
                                _ => false,
                            };
                            if handshake_ok {
                                let _ = reader
                                    .get_ref()
                                    .set_read_timeout(Some(WATCH_HEARTBEAT_INTERVAL));
                                loop {
                                    line.clear();
                                    match reader.read_line(&mut line) {
                                        Ok(0) => break,
                                        Ok(_) => {
                                            if let Ok(value) =
                                                serde_json::from_str::<serde_json::Value>(
                                                    line.trim(),
                                                )
                                                && let Some(count) = value
                                                    .get("openCount")
                                                    .and_then(serde_json::Value::as_u64)
                                            {
                                                publish(count > 0);
                                            }
                                        }
                                        Err(err)
                                            if err.kind() == std::io::ErrorKind::Interrupted =>
                                        {
                                            continue;
                                        }
                                        Err(err)
                                            if matches!(
                                                err.kind(),
                                                std::io::ErrorKind::WouldBlock
                                                    | std::io::ErrorKind::TimedOut
                                            ) =>
                                        {
                                            // Silent connection heartbeat: verify the daemon is
                                            // still responsive instead of hanging forever.
                                            if reader
                                                .get_mut()
                                                .write_all(ping_line.as_bytes())
                                                .is_err()
                                            {
                                                break;
                                            }
                                            let _ = reader.get_ref().set_read_timeout(Some(
                                                WATCH_HEARTBEAT_REPLY_TIMEOUT,
                                            ));
                                            let heartbeat_deadline = std::time::Instant::now()
                                                + WATCH_HEARTBEAT_REPLY_TIMEOUT;
                                            let mut got_pong = false;
                                            while std::time::Instant::now() < heartbeat_deadline {
                                                line.clear();
                                                match reader.read_line(&mut line) {
                                                    Ok(0) => break,
                                                    Ok(_) => {
                                                        if let Ok(value) = serde_json::from_str::<
                                                            serde_json::Value,
                                                        >(
                                                            line.trim()
                                                        ) {
                                                            if let Some(count) = value
                                                                .get("openCount")
                                                                .and_then(serde_json::Value::as_u64)
                                                            {
                                                                publish(count > 0);
                                                            }
                                                            if value
                                                                .get("type")
                                                                .and_then(serde_json::Value::as_str)
                                                                == Some("pong")
                                                            {
                                                                got_pong = true;
                                                                break;
                                                            }
                                                        }
                                                    }
                                                    Err(e)
                                                        if e.kind()
                                                            == std::io::ErrorKind::Interrupted =>
                                                    {
                                                        continue;
                                                    }
                                                    Err(_) => break,
                                                }
                                            }
                                            if !got_pong {
                                                break;
                                            }
                                            let _ = reader
                                                .get_ref()
                                                .set_read_timeout(Some(WATCH_HEARTBEAT_INTERVAL));
                                        }
                                        Err(_) => break,
                                    }
                                }
                            }
                        }
                    }
                    publish(false);
                    std::thread::sleep(GHOSTEX_EDITOR_DAEMON_POLL_INTERVAL);
                }
            });
        hub
    });

    let (tx, rx) = futures::channel::mpsc::unbounded();
    let mut guard = HUB.lock().unwrap_or_else(|e| e.into_inner());
    let _ = tx.unbounded_send(guard.open);
    guard.subscribers.push(tx);
    rx
}

pub(crate) fn gpui_ghostex_editor_daemon_bring_to_front() {
    let _ = gpui_ghostex_editor_daemon_front(None);
}

pub(crate) fn gpui_ghostex_editor_daemon_front(originating_session_id: Option<&str>) -> bool {
    #[cfg(any(unix, windows))]
    {
        let mut request = serde_json::json!({
            "v": GHOSTEX_EDITOR_PROTOCOL_VERSION,
            "type": "front",
        });
        if let Some(originating_session_id) = originating_session_id {
            request["originatingSessionId"] =
                serde_json::Value::String(originating_session_id.to_string());
        }
        gpui_ghostex_editor_daemon_request(&request).is_some_and(|response| {
            response.get("type").and_then(serde_json::Value::as_str) == Some("fronted")
                && response
                    .get("frontedCount")
                    .and_then(serde_json::Value::as_u64)
                    .is_some_and(|count| count > 0)
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = originating_session_id;
        false
    }
}

/// Spawns `GhostexEditor --daemon` in the background.
pub(crate) fn gpui_spawn_ghostex_editor_daemon() {
    let Some(executable) = gpui_resolved_ghostex_editor_executable() else {
        return;
    };
    let mut command = Command::new(executable);
    command
        .arg("--daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command
            .arg("--socket")
            .arg(gpui_ghostex_editor_socket_path());
        command.process_group(0);
    }
    // Not DETACHED_PROCESS: Windows ignores CREATE_NO_WINDOW next to it, and a daemon with no console opens a visible one for every console program it starts.
    #[cfg(windows)]
    {
        use crate::app::helpers::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    let _ = command.spawn_reaped();
}

/// CDXC:PromptEditor 2026-12-14 WHY:
/// On Windows, `GhostexEditor.exe --daemon` spins up six `msedgewebview2.exe` children (~344 MB
/// Working Set, ~170 MB private RAM, 168 threads, 3,372 handles) and stayed resident forever
/// even for users in Native Chat who never open the Monaco terminal prompt editor. Launch it
/// lazily on Windows when the user actually opens the prompt editor (both via
/// `gpui_ensure_ghostex_editor_daemon_started` on Ctrl+G and on-demand from `ghostex
/// prompt-editor`), and shut it down when idle or on app quit while `openCount == 0`.
pub(crate) fn gpui_prewarm_ghostex_editor_daemon() {
    #[cfg(windows)]
    {
        return;
    }
    #[cfg(not(windows))]
    {
        gpui_spawn_ghostex_editor_daemon();
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn gpui_ensure_ghostex_editor_daemon_started() {
    if gpui_ghostex_editor_daemon_ping_open_count().is_none() {
        gpui_spawn_ghostex_editor_daemon();
    }
}

/// Asks `GhostexEditor --daemon` to exit only when it is running with zero open editor windows
/// (`openCount == 0`), so an open prompt-editor session is never closed and a non-running daemon
/// costs a single `<0.1 ms` named-pipe miss.
#[cfg(target_os = "windows")]
pub(crate) fn gpui_shutdown_idle_ghostex_editor_daemon() {
    if gpui_ghostex_editor_daemon_ping_open_count() == Some(0) {
        let _ = gpui_ghostex_editor_daemon_request(&serde_json::json!({
            "v": GHOSTEX_EDITOR_PROTOCOL_VERSION,
            "type": "shutdown",
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::prompt_editor_backend_is_monaco;
    use serde_json::json;

    #[test]
    fn the_prompt_editor_is_the_default_until_something_else_is_saved() {
        assert!(prompt_editor_backend_is_monaco(None));
        assert!(prompt_editor_backend_is_monaco(Some(&json!("monaco"))));
        assert!(!prompt_editor_backend_is_monaco(Some(&json!("inherit"))));
    }
}
