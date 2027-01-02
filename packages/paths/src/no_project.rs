//! The folder of the No project project (server/src/no_project/project.rs), which is how it is
//! told apart from the user's own projects: by gxserver, and by the desktop app before gxserver
//! runs.

use std::path::{Path, PathBuf};

/// The project's folder in gxserver's state: empty, made by Ghostex, never a repository.
pub fn folder(state_dir: &Path) -> PathBuf {
    state_dir.join("no-project")
}

/// A project's folder in the form it is compared in.
pub fn folder_key(path: &str) -> String {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    if cfg!(windows) {
        trimmed.replace('\\', "/").to_lowercase()
    } else {
        trimmed.to_string()
    }
}

/// The No project folder in every form a project may have it stored: as written, where it was
/// before the profile moved to the platform folders, and as the file system resolves it.
pub fn folder_keys(home_dir: &Path, state_dir: &Path) -> Vec<String> {
    let folder = folder(state_dir);
    let mut keys = vec![folder_key(&folder.to_string_lossy())];
    if let Some(previous) = crate::home_layout::previous_state_path(home_dir, state_dir) {
        keys.push(folder_key(&previous.join("no-project").to_string_lossy()));
    }
    if let Ok(real) = std::fs::canonicalize(&folder) {
        let real = folder_key(&real.to_string_lossy());
        if !keys.contains(&real) {
            keys.push(real);
        }
    }
    keys
}
