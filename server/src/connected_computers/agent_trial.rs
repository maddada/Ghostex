//! CDXC:RemoteMachines 2026-12-13 DECISION: a real, separately confirmed test on
//! the reporting computer. Never called by Check all. No caller-supplied command,
//! model, prompt, path, forwarded peer, user chat or response text crosses the API.
use crate::platform::process::{run_bounded, Keep, NoConsoleWindow, RunLimits};
use std::{process::Command, time::Duration};

pub(crate) const ENDPOINT: &str = "/api/deviceAgentTrial";

// A confirmation is specific to one owner device, expires with its report
// and is consumed before spawning. A transport retry cannot spend quota twice.
use crate::security::Principal;
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::Instant,
};
fn tickets() -> std::sync::MutexGuard<'static, HashMap<String, (String, Instant)>> {
    static STORE: OnceLock<Mutex<HashMap<String, (String, Instant)>>> = OnceLock::new();
    let mut table = STORE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    table.retain(|_, (_, issued)| issued.elapsed() < Duration::from_secs(300));
    table
}
fn device(caller: &Principal) -> Option<String> {
    // The desktop and web often use the local file credential. Follow the same
    // owner policy as Device checks, including exclusion of traced agent panes.
    if !caller.is_users_own_caller() {
        return None;
    }
    match caller {
        Principal::Owner { device_id } => Some(format!("owner/{device_id}")),
        Principal::Device { device_id } => Some(format!("device/{device_id}")),
        Principal::LocalAgent => Some("local".into()),
        _ => None,
    }
}
pub(crate) fn offer(caller: &Principal) -> Option<String> {
    let id = device(caller)?;
    let mut table = tickets();
    if table.len() >= 256 {
        return None;
    }
    let key = uuid::Uuid::new_v4().to_string();
    table.insert(key.clone(), (id, Instant::now()));
    Some(key)
}
pub(crate) fn consume(caller: &Principal, confirmation: &serde_json::Value) -> bool {
    let (Some(id), Some(key)) = (device(caller), confirmation.as_str()) else {
        return false;
    };
    let mut table = tickets();
    if !table.get(key).is_some_and(|(owner, _)| owner == &id) {
        return false;
    }
    table.remove(key).is_some()
}

pub(crate) async fn once() -> &'static str {
    static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let Ok(permit) = SLOT.try_acquire() else {
        return "A test is already running here.";
    };
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let Ok(folder) = tempfile::tempdir() else {
            return "Could not create a temporary folder.";
        };
        let reply = folder.path().join("answer.txt");
        let mut cmd = Command::new("codex");
        cmd.no_console_window().current_dir(folder.path());
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GHOSTEX_") {
                cmd.env_remove(key);
            }
        }
        cmd.args([
            "exec",
            "--ephemeral",
            "--ignore-user-config",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "--output-last-message",
        ])
        .arg(&reply)
        .arg("Reply with exactly GHOSTEX_OK. Do not use tools, inspect files or run commands.");
        let result = run_bounded(
            cmd,
            RunLimits {
                timeout: Duration::from_secs(35),
                stdin: None,
                stdout: Keep::Head(0),
                stderr: Keep::Head(0),
            },
        );
        let verified = result.is_ok_and(|output| output.status.success())
            && std::fs::symlink_metadata(&reply).is_ok_and(|m| m.is_file() && m.len() < 128)
            && std::fs::read_to_string(&reply).is_ok_and(|text| text.trim() == "GHOSTEX_OK");
        if folder.close().is_err() {
            return "Test ended but the temporary folder could not be removed.";
        }
        if verified {
            "Codex replied · Temporary folder removed"
        } else {
            "No verified reply. Check Codex installation and sign-in on this computer."
        }
    })
    .await
    .unwrap_or("The test stopped before returning a result.")
}
