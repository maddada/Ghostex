//! Remove Hex: Hex itself and its speech models, with the space they take. Hex's own settings and
//! history stay in its data folder.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{fetch, linux, model, Run};
use crate::managed_tools::{
    download::Scratch,
    hex::{self, Found},
    jobs::Log,
    platform::{self, Os},
    run as command,
};

const UNINSTALL_TIMEOUT: Duration = Duration::from_secs(2 * 60);

fn marker() -> PathBuf {
    fetch::saved_dir().join("installed-by-ghostex")
}

pub(super) fn mark_installed_by_setup() {
    let _ = std::fs::create_dir_all(fetch::saved_dir());
    let _ = std::fs::write(marker(), b"");
}

pub(super) fn installed_by_setup() -> bool {
    marker().is_file()
}

/// What a package manager put there is its own to remove (a `.deb`, an `.rpm`, Homebrew's cask).
fn owned_by_package_manager(found: &Found) -> bool {
    match found {
        Found::Current { packaged: true, .. } => true,
        _ => {
            platform::os() == Os::Mac
                && ["/opt/homebrew/Caskroom/hex", "/usr/local/Caskroom/hex"]
                    .iter()
                    .any(|cask| Path::new(cask).exists())
        }
    }
}

fn models_dir(home: &Path) -> PathBuf {
    hex::support_dir(home).join("models")
}

/// Where Hex's program files are, for their size.
fn program_dir(home: &Path, path: &Path) -> PathBuf {
    match platform::os() {
        Os::Mac => path.to_path_buf(),
        Os::Linux | Os::Windows => hex::support_dir(home).join("versions"),
    }
}

/// The space Remove Hex frees, or `None` when it isn't Ghostex's to remove: a Hex the user already
/// had is left alone, whichever way they installed it.
pub(crate) fn removable_bytes(home: &Path) -> Option<u64> {
    let Some(found) = hex::find(home) else {
        // Removed by hand: the next Hex may be the user's own.
        let _ = std::fs::remove_file(marker());
        return None;
    };
    if !installed_by_setup() || owned_by_package_manager(&found) {
        return None;
    }
    let Found::Current { path, .. } = &found else {
        return None;
    };
    Some(folder_bytes(&program_dir(home, path)) + folder_bytes(&models_dir(home)))
}

fn folder_bytes(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            // `metadata` of an entry never follows a link.
            match entry.metadata() {
                Ok(meta) if meta.is_dir() => stack.push(entry.path()),
                Ok(meta) => total += meta.len(),
                Err(_) => {}
            }
        }
    }
    total
}

pub(crate) fn remove(home: &Path, log: &Log) -> Result<(), String> {
    if super::state().phase.running() {
        return Err("Hex is still being set up. Press Cancel first.".to_string());
    }
    let found = hex::find(home).ok_or("Hex isn't installed on this computer.")?;
    if owned_by_package_manager(&found) {
        return Err("Hex was installed by your package manager. Remove it there.".to_string());
    }
    if !installed_by_setup() {
        return Err(
            "Ghostex didn't install this Hex. Remove it the way you installed it.".to_string(),
        );
    }
    let (Found::Current { path, .. } | Found::Older { path, .. }) = &found;
    log.line("Closing Hex.");
    if !model::quit(home) {
        return Err("Hex is still busy. Finish what it's doing, then try again.".to_string());
    }
    match platform::os() {
        Os::Mac => {
            std::fs::remove_dir_all(path)
                .map_err(|error| format!("Hex couldn't be removed from Applications: {error}"))?;
            // Hex links its command here on its first start.
            let link = home.join(".local").join("bin").join("hex");
            if std::fs::read_link(&link).is_ok_and(|target| target.starts_with(path)) {
                let _ = std::fs::remove_file(&link);
            }
        }
        Os::Linux => {
            let scratch = Scratch::new()?;
            let script = scratch.0.join("install-linux.sh");
            std::fs::write(&script, linux::SCRIPT).map_err(|error| error.to_string())?;
            let run = Run {
                number: None,
                log: log.clone(),
            };
            let (result, said) = linux::run_script(&script, "uninstall", &[], &run);
            result.map_err(|error| match super::last_words(&said) {
                words if words.is_empty() => error,
                words => format!("Hex couldn't be removed: {words}"),
            })?;
        }
        Os::Windows => {
            let uninstaller = hex::support_dir(home)
                .join("uninstall")
                .join("unins000.exe");
            command::run(
                &uninstaller,
                &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"],
                &[],
                &[],
                log,
                UNINSTALL_TIMEOUT,
            )?;
        }
    }
    let models = models_dir(home);
    // A models folder linked somewhere else may hold more than Hex's.
    if models.is_dir() && !models.is_symlink() {
        std::fs::remove_dir_all(&models)
            .map_err(|error| format!("Hex's speech models couldn't be deleted: {error}"))?;
    }
    let _ = std::fs::remove_file(marker());
    super::start_over();
    log.line("Hex and its speech models are removed.");
    Ok(())
}
