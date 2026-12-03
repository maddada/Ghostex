//! The Claude config folders Ghostex knows by their path, as protected places
//! (accounts/claude_config_folders.rs lists them).

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::accounts::claude_config_folders::{
    claude_config_folders, note_session_config_folder, ClaudeFolderKind, SWAP_PROFILES,
};
use crate::accounts::model::Provider;

use super::{folded, home_relative, normal, AGENT_RECORDS};

/// What a folder in the list holds, as [`claude_setting`] reads it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A config folder: all but its records is a setting.
    Config,
    /// Every folder in it is a config folder.
    Profiles,
    /// Claude Swap's folder: all of it, but the records of each config folder in its
    /// [`SWAP_PROFILES`].
    SwapRoot,
    /// What a link in a config folder leads to (its settings file, its hooks): all of it.
    Whole,
}

/// A Claude config folder as [`super::placed`] reads it: lowercased with `/` between its parts.
struct ClaudeFolder {
    path: String,
    kind: Kind,
}

/// What a config folder holds that Claude reads as its settings or runs: a link among them may
/// lead anywhere, and what it leads to is that setting.
const CONFIG_ITEMS: [&str; 13] = [
    "settings.json",
    "settings.local.json",
    "CLAUDE.md",
    ".claude.json",
    ".credentials.json",
    "keybindings.json",
    "hooks",
    "agents",
    "commands",
    "skills",
    "plugins",
    "output-styles",
    "rules",
];

/// How many entries of the profiles folders are looked at, all together: each costs a look at
/// the disk, and anyone may make folders there.
const MAX_PROFILE_ENTRIES: usize = 256;

/// Whether a path, as [`super::placed`] takes it, lies in a Claude config folder Ghostex knows by
/// its path and is no record there: the same rule as `~/.claude`, whatever the folder is called.
///
/// CDXC:Autopilot 2026-12-03 WHY:
/// Claude's config folder was known only by the name `.claude`, but Ghostex runs Claude accounts from other config folders through each one's `CLAUDE_CONFIG_DIR` (a Claude Swap account's profile, a hub profile, the one gxserver's environment names, a custom agent's own), and those hold the account's settings, CLAUDE.md, agents, commands, hooks and skills, so a change there was judged only "outside the project". Every folder accounts/claude_config_folders.rs lists is now a protected place like `~/.claude`, as are the folder that holds every profile and Claude Swap's own folder (its account list and saved logins); only the inside of each config folder's chat records, plans and to-do lists stays records ([`AGENT_RECORDS`]). The folders are read again for every approval, each as named and with its links followed (`resolve_path_with_symlinks`, which also follows a link that leads nowhere yet), with what a profile folder or a config item that is a link leads to, and a path is matched as written, with the home folder written out, and with its links followed ([`super::reach`]); a folder above one holds protected places ([`super::holds_protected`]).
pub(super) fn in_claude_config(path: &str, records: bool) -> bool {
    let folders = claude_folders();
    spelled_out(path).iter().any(|named| {
        folders.iter().any(|folder| {
            named
                .strip_prefix(folder.path.as_str())
                .filter(|rest| rest.is_empty() || rest.starts_with('/'))
                .is_some_and(|rest| claude_setting(rest, folder.kind, records))
        })
    })
}

/// Whether what lies at `rest` below a folder of `kind` is one of Claude's settings: anything
/// but what is inside a config folder's records, and the folders themselves.
fn claude_setting(rest: &str, kind: Kind, records: bool) -> bool {
    let parts: Vec<&str> = rest
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let inside = match kind {
        Kind::Whole => return true,
        Kind::Config => &parts[..],
        Kind::Profiles => match parts.get(1..) {
            Some(inside) => inside,
            None => return true,
        },
        Kind::SwapRoot => match (parts.first(), parts.get(2..)) {
            (Some(&profiles), Some(inside)) if profiles == SWAP_PROFILES => inside,
            _ => return true,
        },
    };
    !(records && in_records(inside))
}

/// Whether the parts of a path below a config folder lie inside one of Claude's records
/// folders (`projects/…`), not the folder itself.
fn in_records(inside: &[&str]) -> bool {
    AGENT_RECORDS.iter().any(|kept| {
        kept.first() == Some(&".claude")
            && inside.len() > kept.len() - 1
            && inside.starts_with(&kept[1..])
    })
}

/// A path as written, and, when it names the home folder (by `~`, a variable or written out),
/// the same with each home folder written out, as is and with its `..` parts folded.
fn spelled_out(path: &str) -> Vec<String> {
    let mut named = vec![path.to_string()];
    if let Some(rest) = home_relative(path) {
        for home in homes() {
            let at = format!("{home}{rest}");
            named.push(folded(&at));
            named.push(at);
        }
    }
    named
}

/// The home folders a path may name by `~` or a variable, as [`super::normal`] writes them.
fn homes() -> Vec<String> {
    let mut homes: Vec<String> = Vec::new();
    for home in ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(std::env::var_os)
    {
        let home = normal(&home.to_string_lossy());
        let home = home.trim_end_matches('/');
        if !home.is_empty() && !homes.iter().any(|known| known == home) {
            homes.push(home.to_string());
        }
    }
    homes
}

static KEPT: Mutex<Option<(Instant, Arc<Vec<ClaudeFolder>>)>> = Mutex::new(None);

/// The Claude config folders as last read: read again for every approval
/// ([`refresh_claude_folders`]), and by anything else after a few seconds.
fn claude_folders() -> Arc<Vec<ClaudeFolder>> {
    const FRESH: Duration = Duration::from_secs(5);
    {
        let kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((read_at, folders)) = kept.as_ref() {
            if read_at.elapsed() < FRESH {
                return folders.clone();
            }
        }
    }
    read_and_keep()
}

/// Reads the Claude config folders again, before an approval is judged.
pub(in crate::server) fn refresh_claude_folders() {
    read_and_keep();
}

fn read_and_keep() -> Arc<Vec<ClaudeFolder>> {
    let folders = Arc::new(read_folders());
    *KEPT.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), folders.clone()));
    folders
}

fn read_folders() -> Vec<ClaudeFolder> {
    let mut folders = Vec::new();
    let mut budget = MAX_PROFILE_ENTRIES;
    let homes = homes();
    for folder in claude_config_folders() {
        let path = folder.path.as_path();
        match folder.kind {
            ClaudeFolderKind::Config => {
                add(&mut folders, &homes, path, Kind::Config);
                linked_items(&mut folders, &homes, path);
            }
            ClaudeFolderKind::Profiles => {
                add(&mut folders, &homes, path, Kind::Profiles);
                profiles(&mut folders, &homes, path, &mut budget);
            }
            ClaudeFolderKind::SwapRoot => {
                add(&mut folders, &homes, path, Kind::SwapRoot);
                // Its account list and saved logins, wherever a link of its own leads.
                linked_children(&mut folders, &homes, path, &mut budget);
                let sessions = path.join(SWAP_PROFILES);
                add(&mut folders, &homes, &sessions, Kind::Profiles);
                profiles(&mut folders, &homes, &sessions, &mut budget);
            }
        }
    }
    folders
}

/// Each profile in a profiles folder: what one that is a link leads to is a config folder, and
/// what its config items that are links lead to are settings.
fn profiles(folders: &mut Vec<ClaudeFolder>, homes: &[String], folder: &Path, budget: &mut usize) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let profile = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
            add(folders, homes, &profile, Kind::Config);
        }
        linked_items(folders, homes, &profile);
    }
}

/// What the links among a folder's own entries lead to, all of it protected.
fn linked_children(
    folders: &mut Vec<ClaudeFolder>,
    homes: &[String],
    folder: &Path,
    budget: &mut usize,
) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
            add(folders, homes, &entry.path(), Kind::Whole);
        }
    }
}

/// What the config items of a config folder that are links lead to.
fn linked_items(folders: &mut Vec<ClaudeFolder>, homes: &[String], config: &Path) {
    for name in CONFIG_ITEMS {
        let item = config.join(name);
        if std::fs::symlink_metadata(&item).is_ok_and(|meta| meta.file_type().is_symlink()) {
            add(folders, homes, &item, Kind::Whole);
        }
    }
}

/// Adds a folder as named and with its links followed, as [`super::placed`] reads paths. A root,
/// the home folder and the folders above it are no Claude folder: they hold every file.
fn add(folders: &mut Vec<ClaudeFolder>, homes: &[String], path: &Path, kind: Kind) {
    let resolved = crate::acp::approval::resolve_path_with_symlinks(path, Path::new("/"));
    for path in [Some(path.to_path_buf()), resolved].into_iter().flatten() {
        let path = folded(&normal(&path.to_string_lossy()));
        let path = path.trim_end_matches('/').to_string();
        let root = path.is_empty() || (path.len() == 2 && path.ends_with(':'));
        let holds_home = homes
            .iter()
            .any(|home| *home == path || home.starts_with(&format!("{path}/")));
        let known = folders
            .iter()
            .any(|known| known.path == path && known.kind == kind);
        if !root && !holds_home && !known {
            folders.push(ClaudeFolder { path, kind });
        }
    }
}

/// Whether a folder, as [`super::holds_protected`] reads it, lies above a Claude config folder or
/// above the folder of its profiles.
pub(super) fn above_claude_config(path: &str) -> bool {
    let folders = claude_folders();
    spelled_out(path).iter().any(|named| {
        let above = format!("{}/", named.trim_end_matches('/'));
        folders.iter().any(|folder| folder.path.starts_with(&above))
    })
}

/// Lists the config folder a Claude session runs in (its transcript's, its own
/// `CLAUDE_CONFIG_DIR`) as a Claude config folder from now on, unless the project lies in it,
/// where every change to the project would count as one to Claude's settings.
pub(in crate::server) fn note_claude_config_folder(session: &Value, project_path: Option<&str>) {
    let claude = crate::acp::session_acp_family(session).as_deref() == Some("claude")
        || crate::session_chat_options::session_chat_option_agent(
            crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
        ) == Some(crate::session_chat_options::SessionChatOptionAgent::Claude);
    if !claude {
        return;
    }
    let Some(folder) = crate::accounts::session_identity::session_home(session, Provider::Claude)
    else {
        return;
    };
    let holds_project = project_path
        .map(Path::new)
        .is_some_and(|project| project.starts_with(&folder));
    if !holds_project {
        note_session_config_folder(folder);
    }
}
