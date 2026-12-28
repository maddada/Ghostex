//! Which Windows app a WSL settings file came from. The app copies its settings file over the one in
//! WSL (apps/desktop/src/windows_terminal_backend/platform/settings_mirror.rs) and says in the copy
//! whose it is, so settings sync there knows a new app's values from changes the user made.
//!
//! CDXC:SettingsSync 2026-12-28 WHY:
//! A freshly installed Windows app over a WSL Ghostex that was already in use replaced its settings file. Sync there read every value that differed as an edit, and a missing one as the default, so all synced settings went back to their defaults on every computer, and Unsend and Spaces went off. The id travels inside the copy because a second file could be read before or after the copy it is about.
//! SEE-ALSO: server/src/settings_sync/settings_file_owner.rs.

/// The key in the WSL copy. It is never in the app's own settings file, and never synced.
pub const PROFILE_KEY: &str = "windowsAppProfile";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsAppProfile {
    pub id: String,
    /// Its first setup isn't finished, so nothing in its settings file is the user's choice yet. An
    /// app in use for longer says what its user wants, also when it moves to WSL later.
    pub new: bool,
    /// Spaces are off because this app was a new install, not because the user turned them off.
    pub spaces_started_off: bool,
}

impl WindowsAppProfile {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().split_whitespace();
        let id = parts.next()?.to_string();
        let marks: Vec<&str> = parts.collect();
        Some(Self {
            id,
            new: marks.contains(&NEW),
            spaces_started_off: marks.contains(&SPACES_OFF),
        })
    }
}

impl std::fmt::Display for WindowsAppProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.id)?;
        if self.new {
            write!(f, " {NEW}")?;
        }
        if self.spaces_started_off {
            write!(f, " {SPACES_OFF}")?;
        }
        Ok(())
    }
}

const NEW: &str = "new";
const SPACES_OFF: &str = "spaces-started-off";
