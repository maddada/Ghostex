//! Answers "How often do you use agents in the terminal?" once for people who already have
//! Ghostex, so the update hides nothing they use (packages/settings-catalog/src/agents_in_terminal.rs).

use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use ghostex_settings_catalog::agents_in_terminal::{self, Answer};
use serde_json::{Map, Value};

/// An agent session closed this long ago still counts as using agents in the terminal.
const RECENT_DAYS: i64 = 30;

/// Saves the answer in an existing user's settings file: Daily for whoever runs agents in a
/// terminal, Rarely for everyone else, who then get a notice at the bottom of the sidebar
/// ([`notice_file`]).
///
/// CDXC:Experience 2026-12-27 DECISION:
/// User, on people who already have Ghostex: "off if unused" ("set to Rarely by itself for those
/// who have no agent in a terminal"), and "show a notice in the bottom of the sidebar about this
/// when they start the app after update to 14.3.0". Uses one means Chat was turned off as the
/// default view, for every agent or for one, or this computer's gxserver has an agent session that
/// runs in a terminal and is open or was used in the last 30 days. Drafts, boxes, Claude cloud
/// chats and chats found outside Ghostex don't count. A database that exists but can't be read
/// counts as using them. Same shape as `keep_session_tags_once` (session_tags_default.rs).
pub fn answer_for_existing_people_once() {
    let paths = ghostex_storage_paths();
    let marker = paths.agents_in_terminal_default_marker_file();
    if marker.exists() {
        return;
    }
    let database = paths.gxserver_state_dir().join("state.db");
    let settings_file = shared_sidebar_settings_path();
    let outcome = match ghostex_paths::settings_file::read(&settings_file) {
        Ok(read) => match read.object {
            Some(_)
                if super::dark_look_default::setup_in_progress(&paths.state_dir, &database)
                    || never_used(&database) =>
            {
                "settings from an unfinished setup, left to the setup"
            }
            Some(object) if object.contains_key(agents_in_terminal::KEY) => {
                "already answered, kept"
            }
            Some(mut object) => {
                let answer = if chose_the_terminal(&object) || runs_agents_in_terminal(&database) {
                    Answer::Daily
                } else {
                    Answer::Rarely
                };
                object.insert(
                    agents_in_terminal::KEY.to_string(),
                    Value::from(answer.id()),
                );
                let saved = serde_json::to_vec_pretty(&Value::Object(object))
                    .map_err(std::io::Error::other)
                    .and_then(|bytes| ghostex_paths::settings_file::save(&settings_file, &bytes));
                match saved {
                    Ok(problems) => {
                        for problem in problems {
                            log::error!("Settings file: {problem}");
                        }
                    }
                    Err(error) => {
                        eprintln!(
                            "Ghostex could not save the agents in the terminal answer: {error}"
                        );
                        return;
                    }
                }
                if answer == Answer::Daily {
                    "runs agents in the terminal, Daily"
                } else {
                    if let Err(error) = fs::write(notice_file(), "pending\n") {
                        log::error!(
                            "Ghostex could not queue the agents in the terminal notice: {error}"
                        );
                    }
                    "no agents in the terminal, Rarely"
                }
            }
            None => "no settings file, left to the setup",
        },
        Err(error) => {
            eprintln!("Ghostex could not read its settings for agents in the terminal: {error}");
            return;
        }
    };
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(error) = fs::write(&marker, format!("{outcome}\n")) {
        log::error!(
            "Ghostex could not record that the agents in the terminal step ran ({}): {error}",
            marker.display()
        );
    }
}

/// Holds "pending" while the sidebar's notice about the automatic Rarely waits for an answer
/// (native_sidebar/agents_in_terminal_card.rs).
pub(crate) fn notice_file() -> PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("agents-in-terminal-notice")
}

/// Whether nobody worked here yet: a gxserver that was started before the app (`ghostex web`, a
/// server set up over SSH) has written settings and its No project folder by itself, and no session
/// was ever made. The notice is about an update, so it never greets someone new.
fn never_used(database: &Path) -> bool {
    if !database.is_file() {
        return true;
    }
    rusqlite::Connection::open_with_flags(database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|connection| {
            connection.query_row("SELECT NOT EXISTS(SELECT 1 FROM sessions)", [], |row| {
                row.get::<_, bool>(0)
            })
        })
        .unwrap_or(false)
}

/// Terminal as the default view, for every agent or for one of them.
fn chose_the_terminal(settings: &Map<String, Value>) -> bool {
    let terminal = |value: &Value| value.as_str() == Some("terminal");
    settings
        .get("preferredAgentInterface")
        .is_some_and(terminal)
        || settings
            .get("preferredAgentInterfaceOverrides")
            .and_then(Value::as_object)
            .is_some_and(|overrides| overrides.values().any(terminal))
}

/// Whether gxserver's database has an agent session that runs in a terminal, open or used in the
/// last [`RECENT_DAYS`]. No database reads as none; one that can't be read reads as some.
fn runs_agents_in_terminal(database: &Path) -> bool {
    if !database.is_file() {
        return false;
    }
    let recent = (chrono::Utc::now() - chrono::Duration::days(RECENT_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    rusqlite::Connection::open_with_flags(database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|connection| {
            connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions
                    WHERE COALESCE(agentId, '') NOT IN ('', 'fx', 'acp', 'claude-cloud')
                      AND agentId NOT LIKE 'acp-%'
                      AND COALESCE(json_extract(runtimeSettingsJson, '$.nonCliMode'),
                                   json_extract(runtimeSettingsJson, '$.acpMode'), 0) = 0
                      AND COALESCE(json_extract(runtimeSettingsJson, '$.draftStatus'), '') <> 'draft'
                      AND COALESCE(json_extract(runtimeSettingsJson, '$.externalSession'), 0) = 0
                      AND json_extract(runtimeSettingsJson, '$.claudeCloud') IS NULL
                      AND json_extract(runtimeSettingsJson, '$.teleportCloudSession') IS NULL
                      AND json_extract(runtimeSettingsJson, '$.agentbox') IS NULL
                      AND (lifecycleState <> 'stopped'
                           OR COALESCE(lastActiveAt, updatedAt) >= ?1))",
                [recent],
                |row| row.get::<_, bool>(0),
            )
        })
        .unwrap_or_else(|error| {
            log::warn!("Could not check for agents in the terminal: {error}");
            true
        })
}
