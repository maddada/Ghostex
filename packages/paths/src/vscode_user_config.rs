//! The folder VS Code keeps its user settings in, and which of them the code view links.

use std::path::{Path, PathBuf};

/// What `--link-vscode-user-config` links from that folder into the code view, with the words
/// Settings uses for each.
///
/// CDXC:CodeEditor 2026-12-08 SEE-ALSO: `linkedVSCodeUserConfigEntries` in
/// .dependencies/code-server/src/node/vscodeUserConfig.ts must list the same files.
pub const LINKED_VSCODE_USER_CONFIG_ENTRIES: [(&str, &str); 5] = [
    ("settings.json", "settings"),
    ("keybindings.json", "keyboard shortcuts"),
    ("snippets", "snippets"),
    ("mcp.json", "MCP servers"),
    ("tasks.json", "tasks"),
];

/// VS Code's (or VS Code Insiders') user settings folder on this computer: `%APPDATA%` on
/// Windows, `~/Library/Application Support` on macOS, and `$XDG_CONFIG_HOME` (else `~/.config`)
/// on Linux, as VS Code itself finds it.
///
/// CDXC:CodeEditor 2026-12-08 WHY: Linux used the macOS folder, so Use VS Code settings found
/// nothing there.
pub fn vscode_user_config_dir(insiders: bool) -> PathBuf {
    let app_name = if insiders { "Code - Insiders" } else { "Code" };
    config_root().join(app_name).join("User")
}

#[cfg(windows)]
fn config_root() -> PathBuf {
    crate::nonempty_env_path("APPDATA")
        .unwrap_or_else(|| crate::user_home_dir().join("AppData/Roaming"))
}

#[cfg(target_os = "macos")]
fn config_root() -> PathBuf {
    crate::user_home_dir().join("Library/Application Support")
}

#[cfg(not(any(windows, target_os = "macos")))]
fn config_root() -> PathBuf {
    crate::nonempty_env_path("XDG_CONFIG_HOME")
        .unwrap_or_else(|| crate::user_home_dir().join(".config"))
}

/// The Settings words for the entries of `dir` that exist, in `LINKED_VSCODE_USER_CONFIG_ENTRIES`
/// order.
pub fn linked_vscode_user_config_entries(dir: &Path) -> Vec<&'static str> {
    LINKED_VSCODE_USER_CONFIG_ENTRIES
        .iter()
        .filter(|(file, _)| dir.join(file).exists())
        .map(|(_, words)| *words)
        .collect()
}
