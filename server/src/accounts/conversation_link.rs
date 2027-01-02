//! CDXC:AgentProviders 2026-11-01 WHY:
//! A Claude account switch resumes the session's conversation with `cswap run <N> --share-history -- --resume <id>`, which reads the transcript from the projects folder of the profile it starts. `--share-history` links a profile's `projects/` to `~/.claude/projects` only once nothing runs in that profile, because merging an existing private folder moves files out from under a live Claude (claude-swap's `_prepare_history_share`). Account 5's profile kept its private folder from before Ghostex passed the flag, and some Claude has run in it ever since (two sessions started there on 2026-10-25 and 2026-10-31, and the `claude daemon run` background daemon a coordinator's Claude spawned there on 2026-10-31 for a background session, which outlives the session that started it), so cswap printed "Not sharing projects yet: another session is using this profile" on every launch. Every conversation started on account 5 lived only in that folder, and switching it to another account ended in "No conversation found" with the session left on account 5 and its usage-limit card still up. Before any switch moves a conversation, the transcript is hard-linked into the projects folder the target account's Claude reads: one file under two names, so the resumed CLI and any later switch back append to the same conversation, and claude-swap's eventual merge (which drops a profile file when the shared folder already has one of that name) keeps the other name. A switch whose conversation cannot be linked there is refused before anything changes.
//! SEE-ALSO: server/src/accounts/endpoint.rs (`select`), server/src/accounts/wake_account.rs (`rebind_exhausted`), server/src/accounts/default_login.rs (which profile `cswap run` starts), server/src/accounts/claude_resets.rs (`swap_root`, `ClaudeSlot::session_dir`).

use super::{
    apart::own_files::OwnFiles,
    claude_resets,
    model::{Provider, SavedAccount},
};
use crate::domain::DomainStateError;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Makes the Claude conversation `session` resumes readable from every projects folder Claude can
/// start in for `target` (the slot's own profile, and `~/.claude` when the default login is that
/// account, which is where `cswap run` starts it). A session with no conversation on this computer
/// yet has nothing to bring.
///
/// Never the copy of another account kept apart (`own`): its file only looks like one more copy.
pub(crate) fn bring_claude_conversation(
    home: &Path,
    own: &OwnFiles,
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
    let mut roots = projects_roots(home);
    roots.extend(own.folders().map(|folder| folder.join("projects")));
    let found = copies(&roots, &file_name);
    let anothers = |path: &PathBuf| own.holder(path).is_some_and(|id| id != target.id);
    let Some(source) = found.iter().find(|path| !anothers(path)) else {
        return if found.is_empty() {
            Ok(())
        } else {
            Err(DomainStateError::bad_request(KEPT_APART_FROM_ACCOUNTS))
        };
    };
    // Its own history has it already, and no other folder may get it.
    if own.holder(source).is_some() {
        return Ok(());
    }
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
        link_file(source, &dest).map_err(|reason| {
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

const KEPT_APART_FROM_ACCOUNTS: &str = "This conversation belongs to an account that keeps its chats apart, so it can't move to another account. The session stays on its current account.";

const KEPT_APART: &str = "This conversation belongs to an account that keeps its chats apart, so it can't move to this computer's login. The session stays on its current account.";

/// What a chat that moves to this computer's own login goes on with.
enum Copy {
    /// Nothing was said yet.
    Nothing,
    Missing,
    /// Only the own history of this account kept apart has it (apart/own_files.rs).
    Held(String),
    File(PathBuf),
}

/// The copy a move to this computer's own login brings, never one out of `own`.
fn copy_to_bring(
    provider: Provider,
    home: &Path,
    target_home: &Path,
    own: &OwnFiles,
    session: &Value,
) -> Copy {
    let text = |key: &str| {
        session["runtimeSettings"][key]
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let (id, path) = (text("agentSessionId"), text("agentSessionPath"));
    if id.is_none() && path.is_none() {
        return Copy::Nothing;
    }
    let (stored, found) = match provider {
        Provider::Claude => {
            let name = id
                .filter(|id| is_conversation_id(id))
                .map(|id| format!("{id}.jsonl"));
            let named = |path: &PathBuf| {
                name.as_ref()
                    .is_none_or(|name| path.file_name().is_some_and(|file| file == name.as_str()))
            };
            let stored = path
                .map(PathBuf::from)
                .filter(|path| path.is_file() && named(path));
            let mut roots = vec![target_home.join("projects")];
            roots.extend(projects_roots(home));
            roots.extend(own.folders().map(|folder| folder.join("projects")));
            let mut found = name.map_or(Vec::new(), |name| copies(&roots, &name));
            // The search goes first here, the stored path is for a file it can't find.
            found.extend(stored.clone());
            (stored.filter(|path| own.holder(path).is_some()), found)
        }
        Provider::Codex => {
            let stored = path.and_then(resolve_real_codex_rollout);
            let found = match id {
                Some(id) if stored.is_none() => codex_copies(home, target_home, own, id),
                _ => Vec::new(),
            };
            (stored, found)
        }
        Provider::Grok => return Copy::Missing,
    };
    if let Some(file) = stored {
        return match own.holder(&file) {
            Some(account) => Copy::Held(account.to_string()),
            None => Copy::File(file),
        };
    }
    let mut held = None;
    for file in found {
        match own.holder(&file) {
            None => return Copy::File(file),
            Some(account) => held = held.or(Some(account.to_string())),
        }
    }
    held.map_or(Copy::Missing, Copy::Held)
}

/// The account kept apart that alone has the conversation `session` goes on with.
pub(super) fn held_by(home: &Path, own: &OwnFiles, session: &Value) -> Option<String> {
    let runtime = &session["runtimeSettings"];
    let provider = match runtime["accountProvider"].as_str() {
        Some("claude") => Provider::Claude,
        Some("codex") => Provider::Codex,
        _ => {
            let path = runtime["agentSessionPath"].as_str()?;
            return own.holder(Path::new(path)).map(str::to_string);
        }
    };
    let target_home = super::process_login::own_login_home(provider, home);
    match copy_to_bring(provider, home, &target_home, own, session) {
        Copy::Held(account) => Some(account),
        _ => None,
    }
}

/// The file to link into `target_home`; `None` with nothing to bring.
fn file_to_bring(
    provider: Provider,
    home: &Path,
    target_home: &Path,
    own: &OwnFiles,
    session: &Value,
) -> Result<Option<PathBuf>, DomainStateError> {
    match copy_to_bring(provider, home, target_home, own, session) {
        Copy::Nothing => Ok(None),
        Copy::Missing => Err(DomainStateError::bad_request(MISSING_OWN_LOGIN_HISTORY)),
        Copy::Held(_) => Err(DomainStateError::bad_request(KEPT_APART)),
        Copy::File(file) => Ok(Some(file)),
    }
}

/// Hard-links a Claude conversation from a `cswap` slot's private `projects/` folder into the
/// computer's own Claude home (`CLAUDE_CONFIG_DIR` or `~/.claude`) so switching a chat onto this
/// computer's own login can resume its conversation cleanly. Refuses the switch if the chat has a
/// recorded conversation id/path whose transcript file cannot be found, or only in `own`.
pub(crate) fn bring_claude_conversation_to_default(
    home: &Path,
    own: &OwnFiles,
    session: &Value,
) -> Result<(), DomainStateError> {
    let target_home = super::process_login::own_login_home(Provider::Claude, home);
    bring_claude_conversation_to_home(home, &target_home, own, session)
}

pub(crate) fn bring_claude_conversation_to_home(
    home: &Path,
    target_home: &Path,
    own: &OwnFiles,
    session: &Value,
) -> Result<(), DomainStateError> {
    let Some(source) = file_to_bring(Provider::Claude, home, target_home, own, session)? else {
        return Ok(());
    };
    let target_projects = target_home.join("projects");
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
    let id = session["runtimeSettings"]["agentSessionId"]
        .as_str()
        .map(str::trim)
        .filter(|id| is_conversation_id(id));
    if let (Some(id), Some(parent)) = (id, source.parent()) {
        link_tree(&parent.join(id), &folder.join(id));
    }
    Ok(())
}

/// Hard-links a Codex rollout file from an `xswap` account's private `sessions/` or
/// `archived_sessions/` folder into this computer's own Codex home (`CODEX_HOME` or `~/.codex`)
/// so switching onto this computer's own login resumes the same conversation. Refuses the switch
/// if the chat has a recorded conversation id/path whose rollout file cannot be found, or only in
/// `own`.
pub(crate) fn bring_codex_conversation_to_default(
    home: &Path,
    own: &OwnFiles,
    session: &Value,
) -> Result<(), DomainStateError> {
    let target_home = super::process_login::own_login_home(Provider::Codex, home);
    bring_codex_conversation_to_home(home, &target_home, own, session)
}

pub(crate) fn bring_codex_conversation_to_home(
    home: &Path,
    target_home: &Path,
    own: &OwnFiles,
    session: &Value,
) -> Result<(), DomainStateError> {
    let Some(path) = file_to_bring(Provider::Codex, home, target_home, own, session)? else {
        return Ok(());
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

/// Every rollout file of `session_id`: in `target_home` first, then in the folders of Codex Swap's
/// accounts, then in `~/.codex`, the newest first in each.
fn codex_copies(home: &Path, target_home: &Path, own: &OwnFiles, session_id: &str) -> Vec<PathBuf> {
    let xswap = super::launch::xswap_root(home);
    let mut accounts: Vec<PathBuf> = ["accounts", "profiles"]
        .iter()
        .filter_map(|folder| std::fs::read_dir(xswap.join(folder)).ok())
        .flat_map(|entries| entries.flatten())
        .map(|entry| entry.path())
        .collect();
    accounts.extend(own.folders().map(Path::to_path_buf));
    let mut seen = std::collections::HashSet::new();
    [
        vec![target_home.to_path_buf()],
        accounts,
        vec![ghostex_paths::agent_homes::codex_default_home(home)],
    ]
    .into_iter()
    .flat_map(|homes| {
        // Accounts that share link to one folder, which is looked through once.
        let folders = homes
            .iter()
            .flat_map(|home| ["sessions", "archived_sessions"].map(|sub| home.join(sub)))
            .filter(|folder| std::fs::canonicalize(folder).is_ok_and(|real| seen.insert(real)))
            .collect();
        codex_rollouts(folders, session_id)
    })
    .collect()
}

fn codex_rollouts(mut stack: Vec<PathBuf>, session_id: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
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
                found.push(path);
            }
        }
    }
    newest_first(found)
}

fn newest_first(mut files: Vec<PathBuf>) -> Vec<PathBuf> {
    files.sort_by_cached_key(|path| {
        let modified = std::fs::metadata(path).and_then(|meta| meta.modified());
        std::cmp::Reverse(modified.unwrap_or(std::time::SystemTime::UNIX_EPOCH))
    });
    files
}

/// Every copy of `file_name` in a project folder of `roots`, the newest first.
fn copies(roots: &[PathBuf], file_name: &str) -> Vec<PathBuf> {
    let found = roots
        .iter()
        .filter_map(|root| std::fs::read_dir(root).ok())
        .flat_map(|folders| folders.flatten())
        .map(|folder| folder.path().join(file_name))
        .filter(|path| path.is_file())
        .collect();
    newest_first(found)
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::accounts::{apart::files, model::Registry};
    use serde_json::json;
    use std::fs;

    #[test]
    fn a_move_to_another_account_never_takes_a_copy_kept_apart() {
        const CHAT: &str = "019a0000-0000-7000-8000-00000000000b";
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let data = home.join("data");
        let account = |id: &str, slot: &str| -> SavedAccount {
            serde_json::from_value(json!({
                "id": id, "provider": "claude", "selector": slot, "identity": id, "name": id,
                "color": "neutral", "eligible": true, "sharedHistory": true,
            }))
            .unwrap()
        };
        let swap = claude_resets::swap_root(&home);
        fs::create_dir_all(&swap).unwrap();
        let list = json!({ "accounts": {
            "1": { "email": "home@example.test", "organizationUuid": "o" },
            "2": { "email": "work@example.test", "organizationUuid": "o" },
        }});
        fs::write(swap.join("sequence.json"), list.to_string()).unwrap();
        let profile = |slot: &str| {
            let slot = claude_resets::ClaudeSlot::read(&home, slot).unwrap();
            PathBuf::from(slot.session_dir()).join("projects")
        };
        // Home still has a projects folder of its own; Work's leads to its own history.
        fs::create_dir_all(profile("1")).unwrap();
        let store = files::store(&data, "work").join("projects");
        fs::create_dir_all(&store).unwrap();
        fs::create_dir_all(profile("2").parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&store, profile("2")).unwrap();

        let write = |projects: &Path, folder: &str, text: &str, seconds: u64| {
            let file = projects.join(folder).join(format!("{CHAT}.jsonl"));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            let opened = fs::File::options().write(true).open(&file).unwrap();
            opened.set_modified(at).unwrap();
            file
        };
        let shared = ghostex_paths::agent_homes::claude_default_home(&home).join("projects");
        let ours = write(&shared, "p", "shared", 1_000);
        write(&store, "q", "work", 2_000);
        let registry = Registry {
            accounts: vec![account("home", "1"), account("work", "2")],
            kept_apart: ["work".to_string()].into(),
            ..Registry::default()
        };
        let own = OwnFiles::read(&home, &data, &registry);
        let session = json!({ "runtimeSettings": { "agentSessionId": CHAT } });

        bring_claude_conversation(&home, &own, &session, &registry.accounts[0]).unwrap();
        let linked = profile("1").join("p").join(format!("{CHAT}.jsonl"));
        assert_eq!(fs::read_to_string(linked).unwrap(), "shared");
        assert!(!profile("1").join("q").exists());
        assert!(!shared.join("q").exists());

        // Back to the account it belongs to: nothing has to move, and nothing is shared.
        bring_claude_conversation(&home, &own, &session, &registry.accounts[1]).unwrap();
        assert!(!shared.join("q").exists());

        // Only the copy kept apart is left.
        fs::remove_file(ours).unwrap();
        fs::remove_dir_all(profile("1").join("p")).unwrap();
        bring_claude_conversation(&home, &own, &session, &registry.accounts[0]).unwrap_err();
        assert!(!profile("1").join("q").exists());
        assert!(!shared.join("q").exists());
    }
}
