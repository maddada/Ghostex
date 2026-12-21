//! Every saved account's own folder, so Import Chats reads the chats of each account signed in on
//! this computer, not only the default login's.
//!
//! CDXC:ChatImport 2026-12-10 DECISION:
//! User (new onboarding page): "we need to bring from all the accounts not just 1 claude account
//! (if he singed in with more than one basically on the same machine". Claude Code chats come from
//! every Claude config folder Ghostex knows (`accounts::claude_config_folders`: `~/.claude`,
//! `CLAUDE_CONFIG_DIR`, `~/.claude-profiles/*` and each Claude Swap account's `sessions/<N>-<email>`),
//! and Codex chats from `~/.codex`, `CODEX_HOME`, `~/.codex-profiles/*` and each Codex Swap
//! account's `accounts/<N>-<id>`. Accounts that share history point at the default folder and are
//! read once (the scan follows links to the real folder). A chat in an account's own folder resumes
//! with that folder (`externalAgentHome`). The Claude desktop app's Code tab already lists every
//! account it signed in with (`claude-code-sessions/<account>/…`).

use std::path::{Path, PathBuf};

use crate::accounts::claude_config_folders::{
    claude_config_folders, ClaudeFolderKind, SWAP_PROFILES,
};

fn subfolders(path: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// Every Claude account's config folder on this computer.
pub(super) fn claude_account_folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for folder in claude_config_folders() {
        match folder.kind {
            ClaudeFolderKind::Config => folders.push(folder.path),
            ClaudeFolderKind::Profiles => folders.extend(subfolders(&folder.path)),
            ClaudeFolderKind::SwapRoot => {
                folders.extend(subfolders(&folder.path.join(SWAP_PROFILES)))
            }
        }
    }
    folders
}

/// Every Codex Swap account's Codex folder (`CODEX_HOME`) for `home`: under `$XDG_DATA_HOME` (else
/// `~/.local/share`) on macOS and Linux, `%LOCALAPPDATA%` on Windows, as codex-swap keeps them.
pub(super) fn codex_account_folders(home: &Path) -> Vec<PathBuf> {
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let root = if cfg!(windows) {
        absolute("LOCALAPPDATA")
    } else {
        Some(absolute("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local").join("share")))
    };
    root.map(|root| subfolders(&root.join("codex-swap").join("accounts")))
        .unwrap_or_default()
}
