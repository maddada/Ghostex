//! The "not sent yet" mark of a lower permission level: a small file written before the level goes
//! to gxserver and removed once gxserver confirms it, so a restart knows the difference between a
//! send that never arrived and a level someone changed elsewhere since.
//!
//! CDXC:Permissions 2026-12-24 WHY:
//! The settings file and gxserver's own row can differ for two reasons: this app's send failed, or the level was set through gxserver later. Reading the difference alone as a failed send would undo the later choice, so only this mark makes the app send its level again. When both happened, the later one wins by the saved times; when the times can't tell, the lower level wins and a message says so.
//! SEE-ALSO: app/modals/settings_save.rs (the sends), server/src/agents/settings.rs (`agentAcceptAllSetAt`).

use std::path::{Path, PathBuf};

use super::typed_operations::GpuiGxserverReadAgentSettingsResult;
use crate::app::helpers::ghostex_state_root;

/// A send that gave up here may still have been taken there a moment later (its timeout is 5
/// seconds), so gxserver's time counts as later only past this.
const SAME_MOMENT_MS: i64 = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnsentLevel {
    /// `None` when the mark is there but can't be read.
    saved_at_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LaterLevel {
    Here,
    There,
    Unknown,
}

fn mark_path() -> PathBuf {
    ghostex_state_root().join("agent-settings-not-sent.json")
}

pub(crate) fn mark_level_unsent() -> UnsentLevel {
    mark_level_unsent_in(&mark_path(), chrono::Utc::now().timestamp_millis())
}

pub(crate) fn unsent_level() -> Option<UnsentLevel> {
    unsent_level_in(&mark_path())
}

/// Removes the mark, unless a newer save has written its own since `sent` was read.
pub(crate) fn clear_unsent_level(sent: &UnsentLevel) {
    clear_unsent_level_in(&mark_path(), sent);
}

fn mark_level_unsent_in(path: &Path, saved_at_ms: i64) -> UnsentLevel {
    let mark = serde_json::json!({ "savedAtMs": saved_at_ms }).to_string();
    if let Err(error) = ghostex_paths::durable_file::write_durably(path, mark.as_bytes()) {
        log::error!("Could not write {}: {error}", path.display());
    }
    UnsentLevel {
        saved_at_ms: Some(saved_at_ms),
    }
}

fn unsent_level_in(path: &Path) -> Option<UnsentLevel> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(UnsentLevel { saved_at_ms: None }),
    };
    Some(UnsentLevel {
        saved_at_ms: serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|mark| mark["savedAtMs"].as_i64()),
    })
}

fn clear_unsent_level_in(path: &Path, sent: &UnsentLevel) {
    if unsent_level_in(path).as_ref() != Some(sent) {
        return;
    }
    if let Err(error) = std::fs::remove_file(path) {
        log::error!("Could not remove {}: {error}", path.display());
    }
}

/// Which level was chosen later: the unsent one saved here, or the one gxserver has.
pub(crate) fn later_level(
    unsent: &UnsentLevel,
    daemon: &GpuiGxserverReadAgentSettingsResult,
) -> LaterLevel {
    let Some(same_moment) = unsent.saved_at_ms.map(|at| at + SAME_MOMENT_MS) else {
        return LaterLevel::Unknown;
    };
    match (daemon.accept_all_set_at_ms, daemon.updated_at_ms) {
        (Some(set_at), _) if set_at > same_moment => LaterLevel::There,
        (Some(_), _) => LaterLevel::Here,
        // The row's own time is at or after the level's.
        (None, Some(updated_at)) if updated_at <= same_moment => LaterLevel::Here,
        _ => LaterLevel::Unknown,
    }
}
