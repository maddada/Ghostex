//! Per-project switches for what Ghostex adds on top of a coordinator's own project rules: the
//! reply-length check (the Stop guard and its page fallback, stop_guard.rs) with the user's own
//! limits, and the reminders and notes Ghostex puts under the coordinator's incoming messages
//! (session_chat_queue_runtime/send.rs, drift.rs) and its R# request log (work_requests.rs).
//! Stored in the shared settings file as `coordinatorChecksByProject`
//! (`{ "<projectId>": { "replyLengthCheck": false, "replyMaxLines": 12, "replyMaxChars": 2000,
//! "reminders": false } }`), keyed by the project's own id; a worktree follows the checkout it
//! was made from, as the playbook's per-project copy does. Read fresh on every use, so a change
//! applies on the coordinator's next message or reply without a restart.
//!
//! CDXC:Coordinators 2026-12-10 DECISION:
//! GitHub #1534 (@cagatay-io): "a per-project switch ... for the stop guard with my own limits, and for the reminders and notes Ghostex adds to the coordinator's turns. With them off, my project rules decide. Defaults can stay as they are." User (W286) picked two per-project switches under the Coordinators page's Power User Flags, with the limits as rows hidden while the check is off; the defaults stay on and are the recommended setup. Reminders off keeps what is not a reminder: the playbook-changed note, the role note after a compaction, and the questions the user dismissed.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/coordinators/project_checks.rs (the rows), packages/settings-catalog/src/power_user_flags.rs (the Coordinators page's flags).

use serde_json::Value;

use crate::domain::DomainRepository;
use crate::paths::GxserverPaths;

/// The shared settings key holding every project's switches.
pub const COORDINATOR_CHECKS_SETTING_KEY: &str = "coordinatorChecksByProject";

/// One project's switches; `Default` is Ghostex's recommended setup (everything on, Ghostex's
/// own limits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectChecks {
    /// The reply-length check (Stop guard plus the page Ghostex builds from a long reply).
    pub reply_length_check: bool,
    /// The user's own line limit, in place of Ghostex's.
    pub max_lines: Option<usize>,
    /// The user's own visible-character limit, in place of Ghostex's.
    pub max_chars: Option<usize>,
    /// The reminders and notes under the coordinator's incoming messages, and the R# log.
    pub reminders: bool,
}

impl Default for ProjectChecks {
    fn default() -> Self {
        Self {
            reply_length_check: true,
            max_lines: None,
            max_chars: None,
            reminders: true,
        }
    }
}

impl ProjectChecks {
    /// Reads one project's entry of `coordinatorChecksByProject`.
    pub fn from_entry(entry: Option<&Value>) -> Self {
        let Some(entry) = entry.and_then(Value::as_object) else {
            return Self::default();
        };
        let limit = |key: &str| {
            entry
                .get(key)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite() && *value >= 1.0)
                .map(|value| value.round() as usize)
        };
        Self {
            reply_length_check: entry
                .get("replyLengthCheck")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            max_lines: limit("replyMaxLines"),
            max_chars: limit("replyMaxChars"),
            reminders: entry
                .get("reminders")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        }
    }
}

/// The project whose switches cover `project_id`: the parent checkout of a worktree (while it
/// still exists), else the project itself.
fn owner_project_id(repository: &DomainRepository<'_>, project_id: &str) -> String {
    repository
        .get_project(project_id)
        .ok()
        .flatten()
        .and_then(|project| {
            project
                .pointer("/worktree/parentProjectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
        })
        .filter(|parent| matches!(repository.get_project(parent), Ok(Some(_))))
        .unwrap_or_else(|| project_id.to_string())
}

/// The switches in effect for a coordinator (or thread) in `project_id`.
/// Combines the new two-mode customization (`coordinatorCustomization`, Q1108-Q1111) with legacy
/// `coordinatorChecksByProject` settings so both new modal edits (global or per-project) and
/// existing per-project settings stay honored.
pub fn project_checks(
    paths: &GxserverPaths,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> ProjectChecks {
    // Unit tests assert Ghostex's own behaviour, which must not depend on the user's settings.
    if cfg!(test) {
        return ProjectChecks::default();
    }
    let custom = super::customize::resolve_customization(
        repository.connection(),
        repository,
        paths,
        Some(project_id),
    );
    let legacy = crate::shared_settings_file::read_shared_settings(paths)
        .and_then(|settings| {
            settings
                .get(COORDINATOR_CHECKS_SETTING_KEY)
                .and_then(Value::as_object)
                .cloned()
        })
        .and_then(|by_project| {
            by_project.get(project_id).cloned().or_else(|| {
                let owner = owner_project_id(repository, project_id);
                by_project.get(&owner).cloned()
            })
        })
        .map(|entry| ProjectChecks::from_entry(Some(&entry)));

    let is_custom_mode = custom.mode == super::customize::CoordinatorMode::Custom;
    ProjectChecks {
        reply_length_check: if custom.has_explicit_reply_length || is_custom_mode {
            custom.reply_length_check
        } else {
            legacy.map_or(custom.reply_length_check, |l| l.reply_length_check)
        },
        max_lines: custom
            .reply_max_lines
            .or_else(|| legacy.and_then(|l| l.max_lines)),
        max_chars: custom
            .reply_max_chars
            .or_else(|| legacy.and_then(|l| l.max_chars)),
        reminders: if custom.has_explicit_reminders || is_custom_mode {
            custom.reminders
        } else {
            legacy.map_or(custom.reminders, |l| l.reminders)
        },
    }
}
