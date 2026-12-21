//! CDXC:Storage 2026-12-21 DECISION: Q2128. Keep app-owned files in platform
//! folders. An existing database tree switches only during an offline move.
use super::{nonempty_env_path, uses_separate_profile, GhostexPaths};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::{fs, io};

pub fn drawings(data: &Path, home: &Path) -> PathBuf {
    let new = data.join("Drawings");
    let old = home.join(".ghostex/drawings");
    if !uses_separate_profile()
        && !new.exists()
        && old.is_dir()
        && !old.is_symlink()
        && !home.join(".ghostex").is_symlink()
    {
        return old;
    }
    new
}

impl GhostexPaths {
    pub fn width_files(&self) -> Vec<PathBuf> {
        if let Some(file) = std::env::var_os("ghostex_SETTINGS_PATH")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
        {
            return vec![file];
        }
        let mut files = vec![self.state_dir.join("window-widths.json")];
        if !uses_separate_profile() {
            let base = self.home_dir.join("Library/Application Support");
            for id in [
                "com.madda.ghostex.host",
                "dev.maddada.ghostex/dev",
                "com.ghostex.host",
            ] {
                files.push(base.join(id).join("state/settings.json"));
            }
        }
        files
    }

    pub fn old_stars(&self) -> PathBuf {
        nonempty_env_path("XDG_CONFIG_HOME")
            .unwrap_or_else(|| self.home_dir.join(".config"))
            .join("zehn/favorites")
    }

    pub fn stars(&self) -> PathBuf {
        let new = self.config_dir.join("Find/favorites");
        if !uses_separate_profile() && !new.exists() && self.old_stars().is_file() {
            return self.old_stars();
        }
        new
    }
}

#[cfg(target_os = "macos")]
pub fn mac_roots(home: &Path) -> Vec<(&'static str, PathBuf, PathBuf)> {
    let support = home.join("Library/Application Support/Ghostex");
    vec![
        (
            "XDG_CONFIG_HOME",
            home.join(".config/ghostex"),
            support.join("Config"),
        ),
        (
            "XDG_DATA_HOME",
            home.join(".local/share/ghostex"),
            support.join("Data"),
        ),
        (
            "XDG_STATE_HOME",
            home.join(".local/state/ghostex"),
            support.join("State"),
        ),
        (
            "XDG_CACHE_HOME",
            home.join(".cache/ghostex"),
            home.join("Library/Caches/Ghostex"),
        ),
    ]
}

#[cfg(target_os = "macos")]
pub(super) fn mac_defaults(mut p: GhostexPaths) -> GhostexPaths {
    let home = p.home_dir.clone();
    for ((var, old, new), dir) in mac_roots(&home).into_iter().zip([
        &mut p.config_dir,
        &mut p.data_dir,
        &mut p.state_dir,
        &mut p.cache_dir,
    ]) {
        if nonempty_env_path(var).is_none()
            && (matches!(fs::symlink_metadata(&old), Err(e) if e.kind()==io::ErrorKind::NotFound)
                || fs::read_link(&old).ok().as_ref() == Some(&new))
        {
            *dir = new;
        }
    }
    p.logs_dir = p.state_dir.join("logs");
    if p.state_dir == home.join("Library/Application Support/Ghostex/State") {
        let logs = home.join("Library/Logs/Ghostex");
        if !p.logs_dir.exists() || fs::read_link(&p.logs_dir).ok().as_ref() == Some(&logs) {
            p.logs_dir = logs;
        }
    }
    p.runtime_dir = nonempty_env_path("XDG_RUNTIME_DIR")
        .map(|base| base.join("ghostex"))
        .unwrap_or_else(|| p.state_dir.join("runtime"));
    p
}

// Old phone uploads, SSH bootstrap, session shims and editor helpers still use
// Unix paths. Never replace a folder or link supplied by the user.
#[cfg(target_os = "macos")]
pub(super) fn mac_aliases(p: &GhostexPaths, skipped: &mut Vec<super::SkippedLegacyItem>) {
    use std::os::unix::fs::{symlink, DirBuilderExt};
    for ((_, old, new), dir) in mac_roots(&p.home_dir)
        .into_iter()
        .zip([&p.config_dir, &p.data_dir, &p.state_dir, &p.cache_dir])
        .chain(std::iter::once((
            (
                "",
                p.state_dir.join("logs"),
                p.home_dir.join("Library/Logs/Ghostex"),
            ),
            &p.logs_dir,
        )))
    {
        if dir != &new || fs::read_link(&old).ok().as_ref() == Some(&new) {
            continue;
        }
        let install = || -> io::Result<()> {
            for path in [&new, old.parent().unwrap()] {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(path)?;
            }
            symlink(&new, &old)
        };
        if let Err(e) = install() {
            if fs::read_link(&old).ok().as_ref() != Some(&new) {
                super::skip(skipped, &old, "install compatibility link", e);
            }
        }
    }
}

/// A project row stores its original path verbatim. Keep matching that exact
/// path after the Mac state directory moves, even before alias repair.
pub fn previous_state_path(home: &Path, state: &Path) -> Option<PathBuf> {
    (cfg!(target_os = "macos")
        && !uses_separate_profile()
        && state == home.join("Library/Application Support/Ghostex/State"))
    .then(|| home.join(".local/state/ghostex"))
}
