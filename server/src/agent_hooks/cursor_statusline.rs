use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::domain::DomainStateError;

use super::probing::{io_error, read_config_text, write_config_file};
use super::statusline::unregister_statusline;

/// `cli-config.json` beside the `hooks.json` a Cursor install writes.
pub(crate) fn cursor_cli_config_path(hooks_path: &Path) -> Option<PathBuf> {
    Some(hooks_path.parent()?.join("cli-config.json"))
}

/// Cursor's config, or `None` when it is missing, unreadable or not a JSON object: nothing to
/// change then, and nothing is written over it.
fn read_config(path: &Path) -> Option<Value> {
    let text = read_config_text(path).ok()??;
    serde_json::from_str::<Value>(&text)
        .ok()
        .filter(Value::is_object)
}

fn write_config(path: &Path, data: &Value) -> Result<(), DomainStateError> {
    let text = serde_json::to_string_pretty(data).map_err(|error| {
        DomainStateError::corrupt_state(format!("Cursor config is not serializable: {error}"))
    })?;
    write_config_file(path, format!("{text}\n").as_bytes()).map_err(io_error)
}

/// Restores the user's own statusLine command, or drops the entry Ghostex
/// created. Returns the config path when it changed.
pub(crate) fn remove_cursor_statusline(
    hooks_path: &Path,
) -> Result<Option<PathBuf>, DomainStateError> {
    let Some(path) = cursor_cli_config_path(hooks_path) else {
        return Ok(None);
    };
    let Some(mut data) = read_config(&path) else {
        return Ok(None);
    };
    if !unregister_statusline(&mut data) {
        return Ok(None);
    }
    write_config(&path, &data)?;
    Ok(Some(path))
}
