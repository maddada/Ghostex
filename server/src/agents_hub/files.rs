//! Opening and saving a file the Hub lists. A path must be one the last Hub read listed (or a
//! file inside a listed skill's folder), and a save names the revision it was edited from, so a
//! file changed on the computer while someone typed on the phone is never overwritten unseen.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::read::{listed_paths, project_param};
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

/// Files bigger than this open as "too big to edit here".
const MAX_EDIT_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) fn revision(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn path_param(params: &Map<String, Value>) -> Result<PathBuf, DomainStateError> {
    let path = params
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| DomainStateError::bad_request("Which file? The request named none."))?;
    let path = PathBuf::from(path);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
    {
        return Err(DomainStateError::bad_request(
            "That isn't a file the Agents Hub lists.",
        ));
    }
    Ok(path)
}

/// `path` when the Hub lists it for the request's project.
fn checked_path(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<PathBuf, DomainStateError> {
    let path = path_param(params)?;
    let project = project_param(params)?;
    if listed_paths(paths, project.as_deref()).allows(&path) {
        return Ok(path);
    }
    // A file in another project's list (the phone keeps one project open while the desktop reads
    // another) is checked against a read of no project too.
    if project.is_some() && listed_paths(paths, None).allows(&path) {
        return Ok(path);
    }
    Err(DomainStateError::bad_request(
        "That isn't a file the Agents Hub lists.",
    ))
}

pub(crate) fn read_agents_hub_file(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let path = checked_path(paths, params)?;
    match fs::metadata(&path) {
        Ok(meta) if meta.is_dir() => Err(DomainStateError::bad_request(
            "That's a folder, not a file.",
        )),
        Ok(meta) if meta.len() > MAX_EDIT_BYTES => Ok(json!({
            "path": path.to_string_lossy(),
            "tooBig": true,
            "bytes": meta.len(),
        })),
        Ok(_) => {
            let bytes = fs::read(&path).map_err(|error| {
                DomainStateError::bad_request(format!("Couldn't open the file: {error}"))
            })?;
            let content = String::from_utf8(bytes.clone()).map_err(|_| {
                DomainStateError::bad_request("That file isn't text, so it can't be edited here.")
            })?;
            Ok(json!({
                "path": path.to_string_lossy(),
                "content": content,
                "revision": revision(&bytes),
                "exists": true,
            }))
        }
        Err(_) => Ok(json!({
            "path": path.to_string_lossy(),
            "content": "",
            "revision": "",
            "exists": false,
        })),
    }
}

/// Saves the file unless it changed since `baseRevision` (`""` = it didn't exist); then answers
/// `conflict` with what is there now, for the editor to show both.
pub(crate) fn save_agents_hub_file(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let path = checked_path(paths, params)?;
    let content = params
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| DomainStateError::bad_request("The save carried no text."))?;
    let base = params.get("baseRevision").and_then(Value::as_str);
    let current = fs::read(&path).ok();
    let current_revision = current.as_deref().map(revision).unwrap_or_default();
    if let Some(base) = base {
        if base != current_revision {
            return Ok(json!({
                "conflict": true,
                "content": current
                    .as_deref()
                    .map(String::from_utf8_lossy)
                    .unwrap_or_default(),
                "revision": current_revision,
            }));
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            DomainStateError::bad_request(format!("Couldn't make the folder: {error}"))
        })?;
    }
    write_atomically(&path, content.as_bytes())?;
    Ok(json!({ "revision": revision(content.as_bytes()), "saved": true }))
}

/// Writes through a temporary file beside `path`, keeping a symlinked file's link.
fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), DomainStateError> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let temporary = target.with_extension(format!(
        "{}ghostex-save",
        target
            .extension()
            .map(|ext| format!("{}.", ext.to_string_lossy()))
            .unwrap_or_default()
    ));
    fs::write(&temporary, bytes)
        .and_then(|_| fs::rename(&temporary, &target))
        .map_err(|error| {
            let _ = fs::remove_file(&temporary);
            DomainStateError::bad_request(format!("Couldn't save the file: {error}"))
        })
}

/// The files in a listed skill's folder, for its page.
pub(crate) fn skill_folder_files(dir: &Path) -> Vec<Value> {
    let mut files = Vec::new();
    collect(dir, dir, 0, &mut files);
    files.sort_by(|a, b| {
        let key = |value: &Value| {
            let relative = value["relative"].as_str().unwrap_or("").to_string();
            (relative != "SKILL.md", relative)
        };
        key(a).cmp(&key(b))
    });
    files
}

fn collect(root: &Path, dir: &Path, depth: usize, into: &mut Vec<Value>) {
    if depth > 4 || into.len() > 200 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect(root, &path, depth + 1, into);
        } else {
            let relative = path
                .strip_prefix(root)
                .map(|relative| relative.to_string_lossy().into_owned())
                .unwrap_or(name);
            into.push(json!({
                "path": path.to_string_lossy(),
                "relative": relative,
                "modifiedMs": super::instructions::modified_ms(&path),
            }));
        }
    }
}
