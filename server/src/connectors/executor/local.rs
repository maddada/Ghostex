//! CDXC:Connectors 2026-12-13 DECISION:
//! Local means this hub's standard loopback Executor for all workspaces, even
//! when the owner also uses a hosted account. Never log that account out.
//! Executor 2 resolves --host, EXECUTOR_HOST, the remembered host under the
//! client's home, then Local. A URL in --host needs a separate credential.
//! Give only the local client an empty home and the normal absolute data
//! directory so the CLI itself authenticates its background service.
//! SEE-ALSO: executor@2.0.0-beta.89 packages/app-management/src/implementation/{hosts,node-auth}.ts
//! and apps/local/server/src/implementation/cli.ts.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) const PORT: u16 = 4312;
pub(super) const LOCAL_DASHBOARD: &str = "http://127.0.0.1:4312";
const REFUSED: &str = "Local Executor needs its standard loopback service at 127.0.0.1:4312. Check its service settings on this computer. No hosted fallback.";

fn choice_file() -> PathBuf {
    crate::paths::get_gxserver_paths(None)
        .root_dir
        .join("connectors")
        .join("executor.json")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice {
    Default,
    // Old versions preferred a hosted login to this flag. Don't silently
    // switch existing signed-in workspaces on update.
    Legacy,
    Pinned,
    Unreadable,
}

pub(super) fn choice() -> Choice {
    match std::fs::read(choice_file()) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Choice::Default,
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) if value["local"] == true && value["pin"] == "loopback-v1" => Choice::Pinned,
            Ok(value) if value["local"] == true && value.get("pin").is_none() => Choice::Legacy,
            _ => Choice::Unreadable,
        },
        Err(_) => Choice::Unreadable,
    }
}

pub(super) fn choose(local: bool) -> Result<(), String> {
    let path = choice_file();
    let failed = |error: std::io::Error| format!("Couldn't save the Executor choice: {error}");
    if !local {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(failed(error)),
            _ => Ok(()),
        };
    }
    let parent = path.parent().ok_or(REFUSED)?;
    std::fs::create_dir_all(parent).map_err(failed)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(failed)?;
    serde_json::to_writer(&mut file, &json!({"local": true, "pin": "loopback-v1"}))
        .map_err(|_| "Couldn't save the local Executor choice.")?;
    file.persist(path).map_err(|e| failed(e.error))?;
    Ok(())
}

pub(super) fn directory() -> Result<PathBuf, String> {
    let home = crate::resume_lookup::home_dir();
    if !home.is_absolute() {
        return Err(REFUSED.into());
    }
    Ok(home.join(".executor").join("v2").join("cli"))
}

/// Refuse a redirected registration before letting the CLI probe it. The
/// official service authenticates the process itself. Do not read its keys
/// or forward the registration or any of its credentials to a caller.
pub(super) fn check_service(require_running: bool) -> Result<(), String> {
    let dir = directory()?;
    for name in ["service.json", "server.json"] {
        let path = dir.join(name);
        let meta = match std::fs::symlink_metadata(&path) {
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && (name != "server.json" || !require_running) =>
            {
                continue
            }
            Err(_) => return Err(REFUSED.into()),
            Ok(meta) => meta,
        };
        if !meta.is_file() || meta.len() > 1024 * 1024 {
            return Err(REFUSED.into());
        }
        if name == "server.json" {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Registration {
                url: String,
                browser_origin: Option<String>,
            }
            let record: Registration =
                serde_json::from_reader(std::fs::File::open(&path).map_err(|_| REFUSED)?)
                    .map_err(|_| REFUSED)?;
            if record.url != LOCAL_DASHBOARD
                || record.browser_origin.is_some_and(|s| s != LOCAL_DASHBOARD)
            {
                return Err(REFUSED.into());
            }
        } else {
            let settings: Value =
                serde_json::from_reader(std::fs::File::open(&path).map_err(|_| REFUSED)?)
                    .map_err(|_| REFUSED)?;
            if !settings.is_object()
                || settings["disabled"] == true
                || settings.get("port").is_some_and(|port| port != 4312)
                || settings.get("env").is_some_and(|env| !env.is_object())
                || settings["env"].as_object().is_some_and(|env| {
                    env.keys().any(|key| {
                        matches!(
                            key.to_ascii_uppercase().as_str(),
                            "EXECUTOR_HOST"
                                | "EXECUTOR_PORT"
                                | "EXECUTOR_BROWSER_ORIGIN"
                                | "EXECUTOR_WEBHOOK_ORIGIN"
                                | "EXECUTOR_DATA_DIR"
                                | "HTTP_PROXY"
                                | "HTTPS_PROXY"
                                | "ALL_PROXY"
                                | "EXECUTOR_SERVER"
                                | "EXECUTOR_ACCESS_TOKEN"
                                | "EXECUTOR_API_KEY"
                        )
                    })
                })
            {
                return Err(REFUSED.into());
            }
        }
    }
    Ok(())
}

/// Keep the temporary directory alive for the lifetime of the CLI, including
/// stdio MCP. The app database and service registration stay in the standard
/// directory. The background service itself is started from a folder that stays
/// (service.rs), before any of these clients run.
pub(super) fn isolate(command: &mut Command) -> Result<tempfile::TempDir, String> {
    check_service(false)?;
    let client = tempfile::Builder::new()
        .prefix("ghostex-executor-")
        .tempdir()
        .map_err(|_| REFUSED)?;
    isolate_in(command, client.path())?;
    Ok(client)
}

/// Runs `command` in `home`, an empty folder, against the standard local service: no hosted
/// origin, pasted bearer, dashboard override or proxy.
pub(super) fn isolate_in(command: &mut Command, home: &Path) -> Result<(), String> {
    for (key, _) in std::env::vars_os() {
        let upper = key.to_string_lossy().to_ascii_uppercase();
        if (upper.starts_with("EXECUTOR_")
            && !matches!(
                upper.as_str(),
                "EXECUTOR_KEY_STORAGE" | "EXECUTOR_ENCRYPTION_KEY"
            ))
            || matches!(
                upper.as_str(),
                "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "BUN_OPTIONS" | "NODE_OPTIONS"
            )
        {
            command.env_remove(key);
        }
    }
    command
        .current_dir(home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("EXECUTOR_DATA_DIR", directory()?)
        .env("EXECUTOR_PORT", PORT.to_string())
        .env("EXECUTOR_NO_UPDATE_CHECK", "1")
        .env("EXECUTOR_DISABLE_ANALYTICS", "1")
        .env("NO_PROXY", "localhost,127.0.0.1,::1");
    Ok(())
}
