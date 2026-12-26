//! Which projects of this computer are muted (out of the Inbox and its count) or left out of the
//! list by its Projects menu, and which answers to deleted chats were removed from it, in one small
//! file.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::paths::GxserverPaths;

const FILE: &str = "inbox-projects.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Projects {
    pub muted: BTreeSet<String>,
    pub left_out: BTreeSet<String>,
    /// Rows for an answer whose chat was deleted (`saved-answer:<id>`) that the user removed. The
    /// answer itself stays in the database.
    pub removed_answers: BTreeSet<String>,
}

pub(super) fn read(paths: &GxserverPaths) -> Projects {
    std::fs::read_to_string(paths.app_state_dir.join(FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn change(paths: &GxserverPaths, change: impl FnOnce(&mut Projects)) -> std::io::Result<()> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(|held| held.into_inner());
    let before = read(paths);
    let mut after = before.clone();
    change(&mut after);
    if after == before {
        return Ok(());
    }
    let text = serde_json::to_string(&after).map_err(std::io::Error::other)?;
    crate::gbots::write_private_file(&paths.app_state_dir.join(FILE), &text)
}

fn put(set: &mut BTreeSet<String>, id: &str, held: bool) {
    if held {
        set.insert(id.to_string());
    } else {
        set.remove(id);
    }
}

pub(crate) fn set_muted(
    paths: &GxserverPaths,
    project_id: &str,
    muted: bool,
) -> std::io::Result<()> {
    change(paths, |projects| {
        put(&mut projects.muted, project_id, muted)
    })
}

pub(crate) fn set_answers_removed(
    paths: &GxserverPaths,
    ids: &[String],
    removed: bool,
) -> std::io::Result<()> {
    change(paths, |projects| {
        for id in ids {
            put(&mut projects.removed_answers, id, removed);
        }
    })
}

/// `left_out` says for each project whether the Projects menu leaves it out.
pub(crate) fn set_left_out(
    paths: &GxserverPaths,
    left_out: &[(String, bool)],
) -> std::io::Result<()> {
    change(paths, |projects| {
        for (project_id, held) in left_out {
            put(&mut projects.left_out, project_id, *held);
        }
    })
}
