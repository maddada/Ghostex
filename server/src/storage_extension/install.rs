//! Installing, updating and uninstalling the Storage scanner (`/api/extensionComponents` with
//! `name: "storage"`, and `/api/storageState` `{install: true}` through another computer's relay).
//!
//! - Install downloads the scanner the release sealed (crate::components), checked against its
//!   sealed size, SHA-256 and Ghostex's signature, into `<components>/storage/<version>/<platform>/`.
//!   It goes through the owner approval gate as Collab's install does (`installExtensionComponent`,
//!   target `storage`); from another computer's relay it asks for the owner's signed approval
//!   (`storageFromAnotherComputer`, http.rs).
//! - Update downloads the newer scanner an app update sealed. No approval.
//! - Uninstall never asks: the scanner's files and its data folder (the scan cache) are deleted.
//!
//! A development build without a sealed scanner installs the binary named by
//! `GHOSTEX_STORAGE_DEV_BINARY` (`cargo build --release` in server/storage-scan).
//!
//! CDXC:Storage 2026-12-16 DECISION:
//! User: the disk scanner is "a separately downloaded, signed component installed only when the user installs the extension in Settings › Extensions › Storage, exactly like the Collab component"; each computer installs its own, and another computer's is installed the first time the user opens that computer, through the relay, with the owner's approval. Uninstall removes the scanner and its cache; the cleanup switches keep working without it.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use ghostex_gx_protocol::storage_component::{STORAGE_COMPONENT, STORAGE_HELPER_BINARY};
use serde_json::{json, Value};

use crate::server::AppState;

pub(crate) const TITLE: &str = "Storage";
pub(crate) const DESCRIPTION: &str =
    "See what fills each of your computers' disks, and clear what Ghostex left behind. Ghostex downloads a small disk scanner to turn it on.";

/// The installed scanner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Installed {
    pub(crate) version: String,
    pub(crate) binary: PathBuf,
}

fn binary_name() -> String {
    if cfg!(windows) {
        format!("{STORAGE_HELPER_BINARY}.exe")
    } else {
        STORAGE_HELPER_BINARY.to_string()
    }
}

fn version_dir(version: &str) -> PathBuf {
    crate::components::component_root(STORAGE_COMPONENT)
        .join(version)
        .join(crate::components::platform_dir())
}

/// The scanner's own data folder (its scan cache): removed on uninstall.
pub(crate) fn data_dir(state: &AppState) -> PathBuf {
    state.paths.app_state_dir.join("storage-component")
}

/// The cache folder handed to every scanner request.
pub(super) fn cache_dir(state: &AppState) -> PathBuf {
    data_dir(state).join("cache")
}

/// The installed scanner: the sealed version's when it is there, else the newest other one.
pub(crate) fn installed() -> Option<Installed> {
    let read = |version: &str| {
        let root = version_dir(version);
        let binary = root.join(binary_name());
        let ok = binary
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
            && (version == "dev"
                || !crate::components::integrity::verify_installed_dir(&root, false, false)
                    .is_damaged());
        ok.then(|| Installed {
            version: version.to_string(),
            binary,
        })
    };
    if let Some(sealed) = crate::components::sealed(STORAGE_COMPONENT) {
        if let Some(found) = read(&sealed.component_version) {
            return Some(found);
        }
    }
    let entries = std::fs::read_dir(crate::components::component_root(STORAGE_COMPONENT)).ok()?;
    let mut versions: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| !name.starts_with('.'))
        .collect();
    versions.sort();
    versions.iter().rev().find_map(|version| read(version))
}

fn dev_binary() -> Option<PathBuf> {
    std::env::var_os("GHOSTEX_STORAGE_DEV_BINARY")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

/// Whether this app has a scanner to install (a sealed one, or a development binary).
pub(crate) fn installable() -> bool {
    crate::components::sealed(STORAGE_COMPONENT).is_some() || dev_binary().is_some()
}

/// The sealed version newer than the installed one, when an app update brought it.
pub(crate) fn update_available() -> Option<String> {
    let installed = installed()?;
    let sealed = crate::components::sealed(STORAGE_COMPONENT)?;
    (installed.version != "dev" && installed.version != sealed.component_version)
        .then_some(sealed.component_version)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Downloading { done: u64, total: u64 },
    Installing,
    Removing,
    Failed(String),
}

static PHASE: Mutex<Phase> = Mutex::new(Phase::Idle);

fn phase() -> std::sync::MutexGuard<'static, Phase> {
    PHASE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `idle`, `downloading`, `installing`, `removing` or `failed`, with its detail.
pub(super) fn phase_name() -> (&'static str, Option<String>) {
    match &*phase() {
        Phase::Idle => ("idle", None),
        Phase::Downloading { done, total } if *total > 0 => (
            "downloading",
            Some(format!("{}%", (done.saturating_mul(100) / total).min(100))),
        ),
        Phase::Downloading { .. } => ("downloading", None),
        Phase::Installing => ("installing", None),
        Phase::Removing => ("removing", None),
        Phase::Failed(reason) => ("failed", Some(reason.clone())),
    }
}

/// Storage as Settings › Extensions, Settings › Updates and `/api/extensionComponents` show it, in
/// Collab's shape.
pub(crate) fn item() -> Value {
    let installed = installed();
    let sealed = crate::components::sealed(STORAGE_COMPONENT);
    let (phase_name, done, total, error) = match &*phase() {
        Phase::Idle => ("idle", None, None, None),
        Phase::Downloading { done, total } => ("downloading", Some(*done), Some(*total), None),
        Phase::Installing => ("installing", None, None, None),
        Phase::Removing => ("removing", None, None, None),
        Phase::Failed(reason) => ("failed", None, None, Some(reason.clone())),
    };
    json!({
        "name": STORAGE_COMPONENT,
        "title": TITLE,
        "description": DESCRIPTION,
        "installed": installed.is_some(),
        "version": installed.as_ref().map(|installed| installed.version.clone()),
        "availableVersion": sealed.as_ref().map(|sealed| sealed.component_version.clone()),
        "updateAvailable": update_available(),
        "canInstall": installable(),
        "needsApproval": true,
        "phase": phase_name,
        "doneBytes": done,
        "totalBytes": total,
        "error": error,
        "running": super::scan::any_running(),
    })
}

fn check_staging(staging: &Path) -> Result<(), String> {
    staging
        .join(binary_name())
        .is_file()
        .then_some(())
        .ok_or_else(|| "The Storage download holds no disk scanner.".to_string())
}

/// Puts the scanner in place (blocking): the sealed download, or the development binary.
fn fetch_into_place() -> Result<PathBuf, String> {
    if let Some(sealed) = crate::components::sealed(STORAGE_COMPONENT) {
        let destination = version_dir(&sealed.component_version);
        crate::components::download_and_install(
            &sealed,
            TITLE,
            &destination,
            &|done, total| *phase() = Phase::Downloading { done, total },
            &|| *phase() = Phase::Installing,
            &check_staging,
        )?;
        return Ok(destination);
    }
    let binary = dev_binary()
        .ok_or_else(|| "This build of Ghostex has no disk scanner to install.".to_string())?;
    *phase() = Phase::Installing;
    let destination = version_dir("dev");
    std::fs::create_dir_all(&destination).map_err(|error| error.to_string())?;
    let target = destination.join(binary_name());
    std::fs::copy(&binary, &target)
        .map_err(|error| format!("Could not install the disk scanner: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755));
    }
    Ok(destination)
}

/// Downloads and installs on a thread of its own; `done(ok)` runs when it finished.
pub(crate) fn start_install(done: Box<dyn FnOnce(bool) + Send>) -> Result<(), String> {
    if !installable() {
        return Err("This build of Ghostex has no disk scanner to install.".to_string());
    }
    {
        let mut phase = phase();
        if matches!(
            *phase,
            Phase::Downloading { .. } | Phase::Installing | Phase::Removing
        ) {
            return Ok(());
        }
        *phase = Phase::Downloading { done: 0, total: 0 };
    }
    let _ = std::thread::Builder::new()
        .name("storage-install".to_string())
        .spawn(move || {
            let result = fetch_into_place();
            match &result {
                Ok(destination) => {
                    crate::components::prune_other_versions(STORAGE_COMPONENT, destination);
                    *phase() = Phase::Idle;
                }
                Err(reason) => *phase() = Phase::Failed(reason.clone()),
            }
            done(result.is_ok());
        });
    Ok(())
}

/// Downloads the newer sealed scanner (on a thread of its own).
pub(crate) fn start_update() -> Result<(), String> {
    if installed().is_none() {
        return Err("Storage isn't installed.".to_string());
    }
    if update_available().is_none() {
        return Ok(());
    }
    start_install(Box::new(|_| {}))
}

/// Deletes the scanner and its data folder (blocking). The last scans go with it.
pub(crate) fn uninstall(state: &AppState) -> Result<(), String> {
    *phase() = Phase::Removing;
    super::scan::forget_all();
    let mut result = Ok(());
    for folder in [
        crate::components::component_root(STORAGE_COMPONENT),
        data_dir(state),
    ] {
        if let Err(error) = std::fs::remove_dir_all(&folder) {
            if error.kind() != std::io::ErrorKind::NotFound {
                result = Err(format!("Could not delete {}: {error}", folder.display()));
            }
        }
    }
    *phase() = match &result {
        Ok(()) => Phase::Idle,
        Err(reason) => Phase::Failed(reason.clone()),
    };
    result
}
