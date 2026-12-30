//! CDXC:AgentProviders 2026-11-01 WHY:
//! A Claude account switch resumes the session's conversation with `cswap run <N> --share-history -- --resume <id>`, which reads the transcript from the projects folder of the profile it starts. `--share-history` links a profile's `projects/` to `~/.claude/projects` only once nothing runs in that profile, because merging an existing private folder moves files out from under a live Claude (claude-swap's `_prepare_history_share`). Account 5's profile kept its private folder from before Ghostex passed the flag, and some Claude has run in it ever since (two sessions started there on 2026-10-25 and 2026-10-31, and the `claude daemon run` background daemon a coordinator's Claude spawned there on 2026-10-31 for a background session, which outlives the session that started it), so cswap printed "Not sharing projects yet: another session is using this profile" on every launch. Every conversation started on account 5 lived only in that folder, and switching it to another account ended in "No conversation found" with the session left on account 5 and its usage-limit card still up. Before any switch moves a conversation, the transcript is hard-linked into the projects folder the target account's Claude reads: one file under two names, so the resumed CLI and any later switch back append to the same conversation, and claude-swap's eventual merge (which drops a profile file when the shared folder already has one of that name) keeps the other name. A switch whose conversation cannot be linked there is refused before anything changes.
//! SEE-ALSO: server/src/accounts/endpoint.rs (`select`), server/src/accounts/wake_account.rs (`rebind_exhausted`), server/src/accounts/default_login.rs (which profile `cswap run` starts), server/src/accounts/claude_resets.rs (`swap_root`, `ClaudeSlot::session_dir`).

use super::{claude_resets, model::SavedAccount};
use crate::domain::DomainStateError;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Makes the Claude conversation `session` resumes readable from every projects folder Claude can
/// start in for `target` (the slot's own profile, and `~/.claude` when the default login is that
/// account, which is where `cswap run` starts it). A session with no conversation on this computer
/// yet has nothing to bring.
pub(crate) fn bring_claude_conversation(
    home: &Path,
    session: &Value,
    target: &SavedAccount,
) -> Result<(), DomainStateError> {
    let Some(id) = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str)
        .filter(|id| is_conversation_id(id))
    else {
        return Ok(());
    };
    let file_name = format!("{id}.jsonl");
    let Some(source) = newest_copy(&projects_roots(home), &file_name) else {
        return Ok(());
    };
    let Some(project_folder) = source.parent().and_then(Path::file_name) else {
        return Ok(());
    };
    let slot = claude_resets::ClaudeSlot::read(home, &target.selector)
        .map_err(DomainStateError::bad_request)?;
    // CDXC:AgentProviders 2026-11-04 WHY:
    // A profile with no `projects/` yet gets cswap's link to `~/.claude/projects` the next time `cswap run --share-history` starts it, so the conversation goes there. Creating the folder instead made it a private one cswap then had to merge before it could link it: on 2026-11-03 account 2's profile held nothing but such a folder, and its later conversations stayed out of the shared history until a quiet moment for that merge.
    let profile_projects = PathBuf::from(slot.session_dir()).join("projects");
    let shared = ghostex_paths::agent_homes::claude_default_home(&home).join("projects");
    let mut targets = vec![if std::fs::symlink_metadata(&profile_projects).is_ok() {
        profile_projects
    } else {
        shared.clone()
    }];
    if slot.names_default_login(home) && !targets.contains(&shared) {
        targets.push(shared);
    }
    let label = super::launch::saved_account_label(target);
    for root in targets {
        let folder = root.join(project_folder);
        let dest = folder.join(&file_name);
        link_file(&source, &dest).map_err(|reason| {
            DomainStateError::bad_request(format!(
                "This conversation can't move to {label}: {reason} The session stays on its current account."
            ))
        })?;
        // Subagent transcripts and saved tool output: the resume works without them, so a file
        // that cannot be linked only leaves that detail behind.
        if let Some(parent) = source.parent() {
            link_tree(&parent.join(id), &folder.join(id));
        }
    }
    Ok(())
}

const MISSING_OWN_LOGIN_HISTORY: &str = "This conversation's history file couldn't be found on this computer, so Ghostex couldn't move it to this computer's login. The session stays on its current account.";

/// Hard-links a Claude conversation from a `cswap` slot's private `projects/` folder into the
/// computer's own Claude home (`CLAUDE_CONFIG_DIR` or `~/.claude`) so switching a chat onto this
/// computer's own login can resume its conversation cleanly. Refuses the switch if the chat has a
/// recorded conversation id/path whose transcript file cannot be found.
pub(crate) fn bring_claude_conversation_to_default(
    home: &Path,
    session: &Value,
) -> Result<(), DomainStateError> {
    let target_home = super::process_login::own_login_home(super::model::Provider::Claude, home);
    bring_claude_conversation_to_home(home, &target_home, session)
}

pub(crate) fn bring_claude_conversation_to_home(
    home: &Path,
    target_home: &Path,
    session: &Value,
) -> Result<(), DomainStateError> {
    let raw_id = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let raw_path = session
        .pointer("/runtimeSettings/agentSessionPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty());
    if raw_id.is_none() && raw_path.is_none() {
        return Ok(());
    }
    let target_projects = target_home.join("projects");
    let mut roots = projects_roots(home);
    if !roots
        .iter()
        .any(|root| ghostex_paths::same_path(root, &target_projects))
    {
        roots.insert(0, target_projects.clone());
    }
    let source = if let Some(id) = raw_id.filter(|id| is_conversation_id(id)) {
        let file_name = format!("{id}.jsonl");
        newest_copy(&roots, &file_name).or_else(|| {
            raw_path.map(PathBuf::from).filter(|path| {
                path.is_file()
                    && path
                        .file_name()
                        .is_some_and(|name| name == std::ffi::OsStr::new(&file_name))
            })
        })
    } else {
        raw_path.map(PathBuf::from).filter(|path| path.is_file())
    };
    let Some(source) = source else {
        return Err(DomainStateError::bad_request(MISSING_OWN_LOGIN_HISTORY));
    };
    if ghostex_paths::is_within(&source, &target_projects) {
        return Ok(());
    }
    let (Some(project_folder), Some(file_name)) = (
        source.parent().and_then(Path::file_name),
        source.file_name(),
    ) else {
        return Err(DomainStateError::bad_request(MISSING_OWN_LOGIN_HISTORY));
    };
    let folder = target_projects.join(project_folder);
    let dest = folder.join(file_name);
    link_file(&source, &dest).map_err(|reason| {
        DomainStateError::bad_request(format!(
            "This conversation can't move to this computer's login: {reason} The session stays on its current account."
        ))
    })?;
    if let (Some(id), Some(parent)) = (raw_id.filter(|id| is_conversation_id(id)), source.parent())
    {
        link_tree(&parent.join(id), &folder.join(id));
    }
    Ok(())
}

/// Hard-links a Codex rollout file from an `xswap` slot's private `sessions/` or
/// `archived_sessions/` folder into this computer's own Codex home (`CODEX_HOME` or `~/.codex`)
/// so switching onto this computer's own login resumes the same conversation. Refuses the switch
/// if the chat has a recorded conversation id/path whose rollout file cannot be found.
pub(crate) fn bring_codex_conversation_to_default(
    home: &Path,
    session: &Value,
) -> Result<(), DomainStateError> {
    let target_home = super::process_login::own_login_home(super::model::Provider::Codex, home);
    bring_codex_conversation_to_home(home, &target_home, session)
}

pub(crate) fn bring_codex_conversation_to_home(
    home: &Path,
    target_home: &Path,
    session: &Value,
) -> Result<(), DomainStateError> {
    let raw_path = session
        .pointer("/runtimeSettings/agentSessionPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty());
    let raw_id = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if raw_path.is_none() && raw_id.is_none() {
        return Ok(());
    }
    let default_home = ghostex_paths::agent_homes::codex_default_home(home);
    let xswap_root = super::launch::xswap_root(home);
    let path = raw_path.and_then(resolve_real_codex_rollout).or_else(|| {
        let id = raw_id?;
        find_codex_rollout_in(target_home, id)
            .or_else(|| find_xswap_codex_rollout(&xswap_root, id))
            .or_else(|| {
                (!ghostex_paths::same_path(&default_home, target_home))
                    .then(|| find_codex_rollout_in(&default_home, id))
                    .flatten()
            })
    });
    let Some(path) = path else {
        return Err(DomainStateError::bad_request(MISSING_OWN_LOGIN_HISTORY));
    };
    if ghostex_paths::is_within(&path, target_home) {
        return Ok(());
    }
    let Some(history_dir) = path.ancestors().find(|ancestor| {
        ancestor
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .is_some_and(|name| matches!(name, "sessions" | "archived_sessions"))
    }) else {
        return Err(DomainStateError::bad_request(MISSING_OWN_LOGIN_HISTORY));
    };
    let Some(folder_name) = history_dir.file_name() else {
        return Err(DomainStateError::bad_request(MISSING_OWN_LOGIN_HISTORY));
    };
    let Ok(relative) = path.strip_prefix(history_dir) else {
        return Err(DomainStateError::bad_request(MISSING_OWN_LOGIN_HISTORY));
    };
    let dest = target_home.join(folder_name).join(relative);
    link_file(&path, &dest).map_err(|reason| {
        DomainStateError::bad_request(format!(
            "This conversation can't move to this computer's login: {reason} The session stays on its current account."
        ))
    })
}

/// Resolves a stored Codex rollout path (including gxserver's mirror path or a `.jsonl` path that
/// Codex later compressed into `.jsonl.zst`) to the real Codex-owned rollout file on disk.
fn resolve_real_codex_rollout(raw: &str) -> Option<PathBuf> {
    let real = crate::codex_rollout_archive::source_rollout_path(Path::new(raw));
    if real.is_file() {
        return Some(real);
    }
    let name = real.file_name()?.to_str()?;
    if name.ends_with(".jsonl") {
        let compressed = real.with_file_name(format!("{name}.zst"));
        if compressed.is_file() {
            return Some(compressed);
        }
    }
    None
}

/// Finds the newest Codex rollout file for `session_id` under `<root>/{sessions,archived_sessions}`.
fn find_codex_rollout_in(root: &Path, session_id: &str) -> Option<PathBuf> {
    let mut stack: Vec<PathBuf> = ["sessions", "archived_sessions"]
        .into_iter()
        .map(|sub| root.join(sub))
        .filter(|dir| dir.is_dir())
        .collect();
    find_newest_codex_rollout(&mut stack, session_id)
}

/// Finds the newest Codex rollout file for `session_id` under `<xswap_root>/profiles/*/{sessions,archived_sessions}`.
fn find_xswap_codex_rollout(xswap_root: &Path, session_id: &str) -> Option<PathBuf> {
    let profiles = std::fs::read_dir(xswap_root.join("profiles")).ok()?;
    let mut stack: Vec<PathBuf> = Vec::new();
    for profile in profiles.flatten() {
        for sub in ["sessions", "archived_sessions"] {
            let dir = profile.path().join(sub);
            if dir.is_dir() {
                stack.push(dir);
            }
        }
    }
    find_newest_codex_rollout(&mut stack, session_id)
}

fn find_newest_codex_rollout(stack: &mut Vec<PathBuf>, session_id: &str) -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|name| {
                    (name.ends_with(".jsonl") || name.ends_with(".jsonl.zst"))
                        && name.contains(session_id)
                })
            {
                let modified = std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(prev, _)| modified > *prev) {
                    best = Some((modified, path));
                }
            }
        }
    }
    best.map(|(_, path)| path)
}

/// Claude names conversations by UUID; anything else is not a file name to look for.
pub(super) fn is_conversation_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-')
}

/// `~/.claude/projects` and the projects folder of every claude-swap profile.
pub(super) fn projects_roots(home: &Path) -> Vec<PathBuf> {
    let mut roots = vec![ghostex_paths::agent_homes::claude_default_home(home).join("projects")];
    if let Ok(profiles) = std::fs::read_dir(claude_resets::swap_root(home).join("sessions")) {
        roots.extend(
            profiles
                .flatten()
                .map(|profile| profile.path().join("projects")),
        );
    }
    roots
}

/// The most recently written copy of `file_name` in any project folder of `roots`. Profiles that
/// share history reach the same file through their linked `projects/`, so this is usually one file.
pub(super) fn newest_copy(roots: &[PathBuf], file_name: &str) -> Option<PathBuf> {
    roots
        .iter()
        .filter_map(|root| std::fs::read_dir(root).ok())
        .flat_map(|folders| folders.flatten())
        .map(|folder| folder.path().join(file_name))
        .filter_map(|path| {
            let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
            Some((modified, path))
        })
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path)
}

/// Gives `source` the extra name `dest`, unless `dest` already is that file.
fn link_file(source: &Path, dest: &Path) -> Result<(), String> {
    match (std::fs::metadata(source), std::fs::metadata(dest)) {
        (Ok(from), Ok(to)) if same_file(&from, &to) => return Ok(()),
        (Ok(_), Ok(_)) => {
            return Err(format!(
                "that account already has a different copy of it at {}.",
                dest.display()
            ))
        }
        (Err(error), _) => return Err(format!("its transcript could not be read ({error}).")),
        _ => {}
    }
    if let Some(folder) = dest.parent() {
        create_private_dir(folder)
            .map_err(|error| format!("{} could not be created ({error}).", folder.display()))?;
    }
    std::fs::hard_link(source, dest)
        .map_err(|error| format!("{} could not be linked ({error}).", dest.display()))
}

/// Links every file under `source` that `dest` does not have yet.
fn link_tree(source: &Path, dest: &Path) {
    let Ok(entries) = std::fs::read_dir(source) else {
        return;
    };
    for entry in entries.flatten() {
        let (from, to) = (entry.path(), dest.join(entry.file_name()));
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => link_tree(&from, &to),
            Ok(kind) if kind.is_file() && !to.exists() => {
                let _ = to
                    .parent()
                    .map_or(Ok(()), create_private_dir)
                    .and_then(|_| std::fs::hard_link(&from, &to));
            }
            _ => {}
        }
    }
}

/// Claude Code keeps its history folders at 0700.
fn create_private_dir(folder: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}
