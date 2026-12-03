//! Every folder Claude Code may keep its config in on this computer, as far as Ghostex can know:
//! Claude's own default, the one gxserver's environment names, and where the accounts and
//! profiles Ghostex starts Claude in live.

use std::path::PathBuf;

use super::model::Provider;

/// A folder Claude Code keeps its settings, logins and records in (`~/.claude`, a
/// `CLAUDE_CONFIG_DIR`), or, with `holds_profiles`, one whose every folder is such a folder.
pub(crate) struct ClaudeConfigFolder {
    pub(crate) path: PathBuf,
    pub(crate) holds_profiles: bool,
}

/// The Claude config folders on this computer, on every platform:
/// - Claude Code's default, `.claude` in the home it reads (USERPROFILE on Windows,
///   `agent_homes::claude_default_home`).
/// - `CLAUDE_CONFIG_DIR` in gxserver's own environment.
/// - The folder of every Claude Swap account's profile, `<swap root>/sessions`
///   (`claude_resets::swap_root`: `$XDG_DATA_HOME/claude-swap`, else
///   `~/.local/share/claude-swap`, on Linux and WSL; `~/.claude-swap-backup` on macOS and
///   Windows). Every saved Claude account starts there: `cswap run <N>` runs Claude in
///   `sessions/<N>-<email>` (`ClaudeSlot::session_dir`), which is also the `CLAUDE_CONFIG_DIR`
///   default_login.rs gives a slot whose account is the signed-out default login.
/// - The folder of every hub profile and of the user's own profiles, `~/.claude-profiles`
///   (hub/launch.rs `profiles_root`).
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
    let mut add = |path: PathBuf, holds_profiles: bool| {
        if path.is_absolute()
            && !folders
                .iter()
                .any(|folder| folder.path == path && folder.holds_profiles == holds_profiles)
        {
            folders.push(ClaudeConfigFolder {
                path,
                holds_profiles,
            });
        }
    };
    for home in &homes {
        add(ghostex_paths::agent_homes::claude_default_home(home), false);
        add(super::claude_resets::swap_root(home).join("sessions"), true);
        add(
            super::hub::launch::profiles_root(home, Provider::Claude),
            true,
        );
    }
    if let Some(configured) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        add(PathBuf::from(configured), false);
    }
    folders
}
