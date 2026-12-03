//! The Claude config folders Ghostex knows by their path, as protected places
//! (accounts/claude_config_folders.rs lists them).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::{folded, home_relative, normal, AGENT_RECORDS};

/// A Claude config folder as [`super::placed`] reads it: lowercased with `/` between its parts.
struct ClaudeFolder {
    path: String,
    /// Every folder in it is a config folder of its own (an account's or a profile's).
    holds_profiles: bool,
}

/// Whether a path, as [`super::placed`] takes it, lies in a Claude config folder Ghostex knows by its
/// path and is no record there: the same rule as `~/.claude`, whatever the folder is called.
///
/// CDXC:Autopilot 2026-12-03 WHY:
/// Claude's config folder was known only by the name `.claude`, but Ghostex runs Claude accounts from other config folders through each one's `CLAUDE_CONFIG_DIR` (a Claude Swap account's profile, a hub profile, the one gxserver's environment names), and those hold the account's settings, CLAUDE.md, agents, commands, hooks and skills, so a change there was judged only "outside the project". Every folder accounts/claude_config_folders.rs lists is now a protected place like `~/.claude`, and so is the folder that holds every account's or profile's folder; their chat records, plans and to-do lists stay records ([`AGENT_RECORDS`]). Each is matched as Ghostex names it and with its links followed, and a path is matched as written, with the home folder written out, and with its links followed ([`super::reach`]), so a link into one of them leads to a protected file; a folder above one holds protected places ([`super::holds_protected`]).
pub(super) fn in_claude_config(path: &str, records: bool) -> bool {
    let folders = claude_folders();
    spelled_out(path).iter().any(|named| {
        folders.iter().any(|folder| {
            named
                .strip_prefix(folder.path.as_str())
                .filter(|rest| rest.is_empty() || rest.starts_with('/'))
                .is_some_and(|rest| claude_setting(rest, folder.holds_profiles, records))
        })
    })
}

/// Whether what lies at `rest` below a Claude config folder (with `holds_profiles`, below the
/// folder of its profiles) is one of Claude's settings: anything but its records, and the
/// folders themselves.
fn claude_setting(rest: &str, holds_profiles: bool, records: bool) -> bool {
    let parts: Vec<&str> = rest
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let Some(inside) = parts.get(usize::from(holds_profiles)..) else {
        return true;
    };
    !(records
        && AGENT_RECORDS
            .iter()
            .any(|kept| kept.first() == Some(&".claude") && inside.starts_with(&kept[1..])))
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

/// The Claude config folders (accounts/claude_config_folders.rs), each as Ghostex names it and
/// with its links followed. Every path an approval names is judged against them, so they are read
/// again only every few seconds.
fn claude_folders() -> Arc<Vec<ClaudeFolder>> {
    static KEPT: Mutex<Option<(Instant, Arc<Vec<ClaudeFolder>>)>> = Mutex::new(None);
    const FRESH: Duration = Duration::from_secs(5);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((read_at, folders)) = kept.as_ref() {
        if read_at.elapsed() < FRESH {
            return folders.clone();
        }
    }
    let mut folders: Vec<ClaudeFolder> = Vec::new();
    for folder in crate::accounts::claude_config_folders::claude_config_folders() {
        for path in [Some(folder.path.clone()), followed(&folder.path)]
            .into_iter()
            .flatten()
        {
            let path = normal(&path.to_string_lossy());
            // Windows writes a followed path in its long form (`\\?\C:\…`).
            let path = path
                .strip_prefix("//?/")
                .filter(|rest| !rest.starts_with("unc/"))
                .unwrap_or(&path)
                .trim_end_matches('/')
                .to_string();
            let known = folders
                .iter()
                .any(|known| known.path == path && known.holds_profiles == folder.holds_profiles);
            // No folder is a root (`/`, `C:\`): that would hold every file.
            let root = path.is_empty() || (path.len() == 2 && path.ends_with(':'));
            if !root && !known {
                folders.push(ClaudeFolder {
                    path,
                    holds_profiles: folder.holds_profiles,
                });
            }
        }
    }
    let folders = Arc::new(folders);
    *kept = Some((Instant::now(), folders.clone()));
    folders
}

/// `path` with its links followed as far as it exists, and the rest of it as named.
fn followed(path: &Path) -> Option<PathBuf> {
    let mut missing = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(at) {
            return Some(
                missing
                    .iter()
                    .rev()
                    .fold(real, |real, part| real.join(part)),
            );
        }
        missing.push(at.file_name()?);
        at = at.parent()?;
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
