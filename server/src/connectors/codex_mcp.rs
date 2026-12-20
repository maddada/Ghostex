//! CDXC:SessionChat 2026-12-21 DECISION: Show Codex MCP startup failures only in
//! Settings → Connectors. A later successful start clears that server across chats.
use crate::paths::{get_gxserver_paths, GxserverPaths};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;

const DIRECTORY: &str = "codex-mcp-failures";

// Each Codex host is a separate process. Replace one file per server so simultaneous
// launches don't overwrite other servers. Never persist raw errors (URLs can contain tokens).
pub(crate) fn record(params: &Value) -> std::io::Result<()> {
    let Some(name) = params["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let dir = get_gxserver_paths(None).root_dir.join(DIRECTORY);
    let file = dir.join(format!(
        "{}.json",
        hex::encode(Sha256::digest(name.as_bytes()))
    ));
    match params["status"].as_str() {
        Some("ready") => {
            return match fs::remove_file(file) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        }
        Some("failed") => (),
        _ => return Ok(()),
    }
    let error = params["error"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let reason = if params["failureReason"] == "reauthenticationRequired"
        || error.contains("not logged in")
        || error.contains("codex mcp login")
    {
        "Sign-in needed"
    } else if error.contains("no such file or directory") || error.contains("os error 2)") {
        "File or directory not found"
    } else if error.contains("timed out") || error.contains("timeout") {
        "Connection timed out"
    } else if error.contains("permission denied") {
        "Permission denied"
    } else if error.contains("connection refused") {
        "Connection refused"
    } else {
        "Could not start. Check the server in your Codex config."
    };
    fs::create_dir_all(&dir)?;
    let temp = tempfile::NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(temp.as_file(), &json!({"name":name,"reason":reason}))?;
    temp.persist(file)?;
    Ok(())
}

pub(super) fn failures(paths: &GxserverPaths) -> Vec<Value> {
    let mut rows: Vec<Value> = fs::read_dir(paths.root_dir.join(DIRECTORY))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()? != "json" {
                return None;
            }
            serde_json::from_slice(&fs::read(path).ok()?).ok()
        })
        .collect();
    rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    rows
}
