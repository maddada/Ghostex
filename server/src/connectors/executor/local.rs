//! The "This computer" choice: a Local Executor (`executor serve` on this computer), which has no
//! sign-in. Ghostex then starts the Executor CLI without naming a host, the way the CLI reaches its
//! local background Executor on its own. Kept in `<gxserver>/connectors/executor.json`; the
//! computer's, like the CLI's sign-in.

use std::path::PathBuf;

use serde_json::{json, Value};

fn choice_file() -> PathBuf {
    crate::paths::get_gxserver_paths(None)
        .root_dir
        .join("connectors")
        .join("executor.json")
}

/// Whether the user picked This computer.
pub(super) fn chosen() -> bool {
    std::fs::read_to_string(choice_file())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("local").and_then(Value::as_bool))
        == Some(true)
}

/// Saves the choice (or forgets it).
pub(super) fn choose(local: bool) -> Result<(), String> {
    let path = choice_file();
    if !local {
        let _ = std::fs::remove_file(&path);
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Couldn't save the choice: {error}"))?;
    }
    std::fs::write(&path, json!({ "local": true }).to_string())
        .map_err(|error| format!("Couldn't save the choice: {error}"))
}

/// Where a Local Executor's own page is: its background service's default address.
pub(super) const LOCAL_DASHBOARD: &str = "http://localhost:4312";
