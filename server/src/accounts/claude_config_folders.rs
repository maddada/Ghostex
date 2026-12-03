//! Every folder Claude Code may keep its config in on this computer, as far as Ghostex can know:
//! Claude's own default, the one gxserver's environment names, where the accounts and profiles
//! Ghostex starts Claude in live, and the ones sessions were seen running in.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use super::model::Provider;

/// What a folder in [`claude_config_folders`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClaudeFolderKind {
    /// A config folder (`~/.claude`, a `CLAUDE_CONFIG_DIR`): settings, logins and records.
    Config,
    /// Every folder in it is a config folder (`~/.claude-profiles`).
    Profiles,
    /// Claude Swap's own folder: its account list, saved logins and seeded settings, and in
    /// [`SWAP_PROFILES`] every account's config folder.
    SwapRoot,
}

/// The folder of a Claude Swap root that holds every account's config folder.
pub(crate) const SWAP_PROFILES: &str = "sessions";

pub(crate) struct ClaudeConfigFolder {
    pub(crate) path: PathBuf,
    pub(crate) kind: ClaudeFolderKind,
}

/// Config folders sessions were seen running in (a custom agent's own `CLAUDE_CONFIG_DIR`, an
/// imported session's home), newest last.
static SEEN_IN_SESSIONS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
const MAX_SEEN_IN_SESSIONS: usize = 64;

/// Notes the config folder a Claude session runs in, so it is listed from now on.
pub(crate) fn note_session_config_folder(folder: PathBuf) {
    if !folder.is_absolute() {
        return;
    }
    let mut seen = SEEN_IN_SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    seen.retain(|known| *known != folder);
    seen.push(folder);
    let over = seen.len().saturating_sub(MAX_SEEN_IN_SESSIONS);
    seen.drain(..over);
}

/// The Claude config folders on this computer, on every platform:
/// - Claude Code's default, `.claude` in the home it reads (USERPROFILE on Windows,
///   `agent_homes::claude_default_home`).
/// - `CLAUDE_CONFIG_DIR` in gxserver's own environment (`~` written out).
/// - Claude Swap's folder (`claude_resets::swap_root`: `$XDG_DATA_HOME/claude-swap`, else
///   `~/.local/share/claude-swap`, on Linux and WSL, which lists the second too, where Claude
///   Swap keeps it when started without gxserver's `XDG_DATA_HOME`; `~/.claude-swap-backup` on
///   macOS and Windows). Every saved Claude account starts in its `sessions/<N>-<email>`
///   (`ClaudeSlot::session_dir`, `cswap run <N>`), which is also the `CLAUDE_CONFIG_DIR`
///   default_login.rs gives a slot whose account is the signed-out default login.
/// - The folder of every hub profile and of the user's own profiles, `~/.claude-profiles`
///   (hub/launch.rs `profiles_root`).
/// - The config folders sessions were seen running in ([`note_session_config_folder`]).
///
/// Each is listed in every home Ghostex or Claude may use for it: the server's home (HOME, else
/// USERPROFILE), the one gxserver gives agents (an isolated profile's own), and Claude's own home
/// on Windows, where Claude Swap's Python finds it too. A folder may not exist yet.
pub(crate) fn claude_config_folders() -> Vec<ClaudeConfigFolder> {
    let mut homes: Vec<PathBuf> = super::launch::home().into_iter().collect();
    homes.push(
        crate::paths::get_gxserver_paths(None)
            .agent_config_home_dir()
            .to_path_buf(),
    );
    let claude_homes: Vec<PathBuf> = homes
        .iter()
        .map(|home| ghostex_paths::agent_homes::claude_user_home(home))
        .collect();
    homes.extend(claude_homes);
    let mut seen: Vec<PathBuf> = Vec::new();
    homes.retain(|home| {
        let new = home.is_absolute() && !seen.contains(home);
        seen.push(home.clone());
        new
    });
    let mut folders: Vec<ClaudeConfigFolder> = Vec::new();
    let mut add = |path: PathBuf, kind: ClaudeFolderKind| {
        if path.is_absolute()
            && !folders
                .iter()
                .any(|folder| folder.path == path && folder.kind == kind)
        {
            folders.push(ClaudeConfigFolder { path, kind });
        }
    };
    for home in &homes {
        add(
            ghostex_paths::agent_homes::claude_default_home(home),
            ClaudeFolderKind::Config,
        );
        add(
            super::claude_resets::swap_root(home),
            ClaudeFolderKind::SwapRoot,
        );
        if cfg!(target_os = "linux") {
            add(
                home.join(".local/share/claude-swap"),
                ClaudeFolderKind::SwapRoot,
            );
        }
        add(
            super::hub::launch::profiles_root(home, Provider::Claude),
            ClaudeFolderKind::Profiles,
        );
    }
    if let Some(configured) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        let configured = configured.to_string_lossy();
        let configured = configured.trim();
        let home = homes.first().map(PathBuf::as_path);
        if let Some(folder) = written_out(configured, home) {
            add(folder, ClaudeFolderKind::Config);
        }
    }
    let noted = SEEN_IN_SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    for folder in noted {
        add(folder, ClaudeFolderKind::Config);
    }
    folders
}

/// A folder as a variable names it, with a leading `~` written out as `home`.
fn written_out(named: &str, home: Option<&Path>) -> Option<PathBuf> {
    if named.is_empty() {
        return None;
    }
    let path = match (named.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => PathBuf::from(named),
    };
    path.is_absolute().then_some(path)
}
