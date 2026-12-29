//! What the user always allows a project's chats to run through Ghostex's tools, kept in
//! `<gxserver state>/ghostex-tools/<project>.json`. Only a card's Always allow adds one; `ghostex
//! tools forget` takes them away.

use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::paths::GxserverPaths;

use super::argv::Command;
use super::card::command_line;
use super::decide::Ask;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Allowed {
    /// A command family, a folder-scoped PNG check, or an exact command line.
    pub(super) rule: String,
    /// The command as the card showed it, for `ghostex tools allowed`.
    pub(super) command: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    allowed: Vec<Allowed>,
}

fn rules_path(paths: &GxserverPaths, project_id: &str) -> Option<PathBuf> {
    // Project ids are letters and digits; anything else is not a file name to build.
    (!project_id.is_empty()
        && project_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
    .then(|| {
        paths
            .root_dir
            .join("ghostex-tools")
            .join(format!("{project_id}.json"))
    })
}

/// The projects that always allow something.
pub(super) fn projects(paths: &GxserverPaths) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(paths.root_dir.join("ghostex-tools"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            Some(name.strip_suffix(".json")?.to_string())
        })
        .filter(|project| !load(paths, project).is_empty())
        .collect();
    found.sort();
    found
}

pub(super) fn load(paths: &GxserverPaths, project_id: &str) -> Vec<Allowed> {
    rules_path(paths, project_id)
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Stored>(&text).ok())
        .unwrap_or_default()
        .allowed
}

fn save(paths: &GxserverPaths, project_id: &str, allowed: Vec<Allowed>) -> Result<(), String> {
    let path = rules_path(paths, project_id).ok_or("This project has no id.")?;
    let write = || -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_vec_pretty(&Stored { allowed })?)?;
        fs::rename(&temp, &path)
    };
    write().map_err(|error| format!("Couldn't save what this project allows: {error}"))
}

/// Held from reading a project's file to writing it, so a Forget and an Always allow at the same
/// moment don't undo each other.
fn changing() -> MutexGuard<'static, ()> {
    static CHANGING: Mutex<()> = Mutex::new(());
    CHANGING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn allow(
    paths: &GxserverPaths,
    project_id: &str,
    ask: &Ask,
    command: &Command,
) -> Result<(), String> {
    let rule = ask.rule.as_str();
    let _changing = changing();
    let mut allowed = load(paths, project_id);
    if allowed.iter().any(|known| known.rule == rule) {
        return Ok(());
    }
    allowed.push(Allowed {
        rule: rule.to_string(),
        command: match &ask.family {
            Some(family) => family.clone(),
            None if rule.starts_with("png:") => format!(
                "{} (any new PNG name in this folder)",
                command_line(command)
            ),
            None => command_line(command),
        },
    });
    save(paths, project_id, allowed)
}

/// Takes away the rule at `number` (from 1, as listed), or all of them.
pub(super) fn forget(
    paths: &GxserverPaths,
    project_id: &str,
    number: Option<usize>,
) -> Result<(), String> {
    let _changing = changing();
    let mut allowed = load(paths, project_id);
    match number {
        Some(number) => {
            if number == 0 || number > allowed.len() {
                return Err(format!("There is no number {number} in the list."));
            }
            allowed.remove(number - 1);
        }
        None => allowed.clear(),
    }
    save(paths, project_id, allowed)
}
