//! Where each app keeps its chats on macOS, Windows and Linux.
//!
//! CDXC:ChatImport 2026-12-03 WHY:
//! The folders are worked out from a layout (the OS) given at run time, not from `cfg!`, so a
//! Windows or Linux layout can be checked on any computer with fixture folders: a test copy of
//! Ghostex (and only a test copy, `ghostex_owner_keys::opted_in_to_file_store`) may ask for
//! another OS's layout through the scan's `osLayout`. The folders: Claude Code `~/.claude` (or
//! `CLAUDE_CONFIG_DIR`, plus `~/.claude-profiles/*`), the Claude desktop app's Code tab sessions in
//! its own app-data folder (the Windows MSIX package folder first, then the classic one), and
//! T3 Code's `~/.t3/userdata` (or `$T3CODE_HOME/userdata`), and Codex's `~/.codex` (shared by the
//! CLI and the ChatGPT and Codex desktop apps).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The OS whose folder layout is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OsLayout {
    MacOs,
    Windows,
    Linux,
}

impl OsLayout {
    pub(crate) fn this_computer() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "macos" | "mac" | "darwin" => Some(Self::MacOs),
            "windows" | "win" => Some(Self::Windows),
            "linux" => Some(Self::Linux),
            _ => None,
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::MacOs => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
        }
    }
}

/// The Claude desktop app's MSIX package family on Windows (Microsoft Store and winget installs).
const CLAUDE_MSIX_FAMILY: &str = "Claude_pzs8sxrjxfjjc";

/// The folders to read for one layout.
#[derive(Clone, Debug)]
pub(crate) struct Locations {
    pub(crate) layout: OsLayout,
    /// The home Claude Code and T3 Code read (`~`, or `%USERPROFILE%` on Windows).
    pub(crate) home: PathBuf,
    /// Whether `CLAUDE_CONFIG_DIR` counts (an isolated test layout ignores the environment).
    pub(crate) use_environment: bool,
    /// The Claude desktop app's `claude-code-sessions` folders, most specific first.
    pub(crate) claude_desktop_sessions: Vec<PathBuf>,
    /// T3 Code's state folders (`userdata`), most specific first.
    pub(crate) t3_state_dirs: Vec<PathBuf>,
    /// Every saved Claude and Codex account's own folder (accounts.rs); empty for another OS's
    /// layout.
    pub(crate) claude_accounts: Vec<PathBuf>,
    pub(crate) codex_accounts: Vec<PathBuf>,
    /// Cache folder for the external-session scan cache (`None` in unit tests using `for_layout`).
    pub(crate) cache_dir: Option<PathBuf>,
}

impl Locations {
    /// The folders for `layout`, with `home` as the user's home and `env` reading the environment
    /// variables that move them.
    pub(crate) fn for_layout(
        layout: OsLayout,
        home: &Path,
        use_environment: bool,
        env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Self {
        let var = |name: &str| {
            use_environment
                .then(|| env(name))
                .flatten()
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .filter(|path| path.is_absolute() || layout == OsLayout::Windows)
        };
        let mut claude_desktop_sessions = match layout {
            OsLayout::MacOs => vec![home
                .join("Library")
                .join("Application Support")
                .join("Claude")
                .join("claude-code-sessions")],
            OsLayout::Windows => {
                let local =
                    var("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local"));
                let roaming =
                    var("APPDATA").unwrap_or_else(|| home.join("AppData").join("Roaming"));
                vec![
                    local
                        .join("Packages")
                        .join(CLAUDE_MSIX_FAMILY)
                        .join("LocalCache")
                        .join("Roaming")
                        .join("Claude")
                        .join("claude-code-sessions"),
                    roaming.join("Claude").join("claude-code-sessions"),
                ]
            }
            OsLayout::Linux => {
                let config = var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
                vec![config.join("Claude").join("claude-code-sessions")]
            }
        };
        let mut t3_state_dirs = Vec::new();
        if let Some(t3_home) = var("T3CODE_HOME") {
            t3_state_dirs.push(t3_home.join("userdata"));
        }
        t3_state_dirs.push(home.join(".t3").join("userdata"));
        // Claude Code's and Codex's folders are checked where they are scanned (`scan_roots`).
        for folders in [&mut claude_desktop_sessions, &mut t3_state_dirs] {
            folders.retain(|folder| !crate::accounts::test_server_home::outside_test_copy(folder));
        }
        Self {
            layout,
            home: home.to_path_buf(),
            use_environment,
            claude_desktop_sessions,
            t3_state_dirs,
            claude_accounts: Vec::new(),
            codex_accounts: Vec::new(),
            cache_dir: None,
        }
    }

    /// The folders on this computer.
    pub(crate) fn this_computer() -> Self {
        let home = ghostex_paths::agent_homes::claude_user_home(&crate::resume_lookup::home_dir());
        let mut locations = Self::for_layout(OsLayout::this_computer(), &home, true, &|name| {
            std::env::var_os(name)
        });
        locations.claude_accounts = super::accounts::claude_account_folders();
        locations.codex_accounts = super::accounts::codex_account_folders(&home);
        locations.cache_dir = Some(ghostex_paths::GhostexPaths::resolve().cache_dir);
        locations
    }
}
