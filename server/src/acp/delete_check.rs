//! Skip permissions' delete check: a Native chat at Full permissions holds a delete command for
//! Autopilot's supervisor model instead of running it at once, while "Check delete commands with
//! the supervisor" is on (packages/settings-catalog/src/permission_level.rs, where the user's
//! decision is).
//!
//! CDXC:Permissions 2026-12-06 WHY: the host is the one place that sees every Native agent's request before it runs (Claude, Codex, Antigravity, OpenCode 2 and the rest all go through `evaluate_permission`), so a delete command at Full permissions becomes an ordinary approval card here, and gxserver hands that card to the supervisor (server/src/server/never_stop.rs). A removal of a whole home, system or project folder is refused before it gets that far, as before (acp/claude_flagged.rs, and [`wipes_whole_folder`] for the other agents). A terminal chat started with its agent's own skip flag never asks, so it has no delete check: the design page says so.
//! SEE-ALSO: server/src/server/never_stop.rs (the hand-over), server/src/server/autopilot_judge.rs `CheckKind::Delete` (the supervisor's check), server/src/server/autopilot_http.rs `decide_flagged` (its answer).

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// How the note starts on a card held for the delete check: the card's own words for the user,
/// and how gxserver knows the card.
pub(crate) const DELETE_CHECK_NOTE: &str =
    "Skip permissions checks delete commands with the supervisor model first.";

/// Programs that delete files or data whatever their arguments.
const DELETERS: &[&str] = &[
    "rm",
    "rmdir",
    "unlink",
    "shred",
    "srm",
    "dropdb",
    "trash",
    "trash-put",
];

/// The words a script runs, split into simple commands (quotes kept out, wrappers skipped).
fn simple_commands(script: &str) -> Vec<Vec<String>> {
    super::claude_removal::split_simple_commands(script)
}

/// Whether one simple command deletes files or data.
fn deletes(words: &[String]) -> bool {
    let Some(program) = words.first() else {
        return false;
    };
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let lower: Vec<String> = words.iter().map(|word| word.to_ascii_lowercase()).collect();
    let has = |word: &str| lower.iter().any(|w| w == word);
    match name {
        _ if DELETERS.contains(&name) => true,
        "git" => {
            let sub = lower
                .iter()
                .skip(1)
                .find(|word| !word.starts_with('-'))
                .map(String::as_str);
            match sub {
                Some("clean") | Some("rm") => true,
                Some("branch") => has("-d") || has("--delete"),
                Some("stash") => has("drop") || has("clear"),
                Some("worktree") => has("remove"),
                Some("reset") => has("--hard"),
                _ => false,
            }
        }
        "find" => {
            has("-delete")
                || lower
                    .windows(2)
                    .any(|pair| pair[0] == "-exec" && pair[1] == "rm")
        }
        "redis-cli" => has("flushall") || has("flushdb"),
        _ => {
            // A database shell or any program given SQL that drops or empties data.
            let text = lower.join(" ");
            text.contains("drop table")
                || text.contains("drop database")
                || text.contains("drop schema")
                || text.contains("truncate table")
        }
    }
}

/// Whether a shell command deletes files or data anywhere in it (`rm`, `rmdir`, `git clean`,
/// `find -delete`, `shred`, `unlink`, `dropdb`, an SQL `DROP TABLE` and the like).
pub(crate) fn is_delete_command(command: &str) -> bool {
    simple_commands(command).iter().any(|words| deletes(words))
}

/// The command a request runs, from an ACP `toolCall.rawInput` or a card's summary.
fn command_of(params: &Value) -> Option<String> {
    let raw = params.pointer("/toolCall/rawInput")?;
    for key in ["command", "cmd", "script"] {
        match raw.get(key) {
            Some(Value::String(text)) if !text.trim().is_empty() => return Some(text.clone()),
            Some(Value::Array(parts)) if !parts.is_empty() => {
                return Some(
                    parts
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" "),
                )
            }
            _ => {}
        }
    }
    None
}

/// Whether an ACP permission request deletes something: a delete tool, or a command that does.
pub(crate) fn request_deletes(params: &Value) -> bool {
    let kind = params
        .pointer("/toolCall/kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    kind.eq_ignore_ascii_case("delete") || command_of(params).is_some_and(|c| is_delete_command(&c))
}

/// Whether a delete command removes a whole home, system or project folder (Ghostex's own reading,
/// as for Claude), which is refused outright.
pub(crate) fn wipes_whole_folder(command: &str, cwd: &Path) -> bool {
    let home = crate::resume_lookup::home_dir();
    super::claude_removal::scan(command, cwd, home.is_absolute().then_some(home.as_path()))
        .critical
        .is_some()
}

/// Whether "Check delete commands with the supervisor" is on in this computer's settings, read
/// at most once a second.
pub(crate) fn delete_check_active() -> bool {
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((at, on)) = *cache {
        if at.elapsed() < Duration::from_secs(1) {
            return on;
        }
    }
    let paths = crate::paths::get_gxserver_paths(None);
    let on = crate::shared_settings_file::read_shared_settings(&paths)
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(ghostex_settings_catalog::permission_level::delete_check_on);
    *cache = Some((Instant::now(), on));
    on
}

/// True for an approval card held for the delete check.
pub(crate) fn is_delete_check_card(reason: Option<&str>) -> bool {
    reason.is_some_and(|reason| reason.trim_start().starts_with(DELETE_CHECK_NOTE))
}
