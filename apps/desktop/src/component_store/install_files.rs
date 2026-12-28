use std::{
    fs, io,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use super::*;
#[cfg(target_os = "macos")]
use std::{
    ffi::CString,
    os::unix::{ffi::OsStrExt as _, fs::PermissionsExt as _},
    path::PathBuf,
    process::Command,
};

/// Unpacks a verified component, `.tar.gz` or `.tar.xz`.
pub(crate) fn unpack_component(archive_path: &Path, destination: &Path) -> Result<(), String> {
    let stream = ghostex_first_use::packing::tar_stream(archive_path).map_err(|error| {
        format!(
            "Could not open verified component archive {}: {error}",
            archive_path.display()
        )
    })?;
    let mut archive = tar::Archive::new(stream);
    archive.unpack(destination).map_err(|error| {
        format!(
            "Could not unpack verified component archive {}: {error}",
            archive_path.display()
        )
    })
}

/// Takes macOS's quarantine flag off a checked archive, or off everything in an unpacked component.
///
/// CDXC:Components 2026-12-28 WHY:
/// The Mac Browser component of 15.0.0 holds one read-only file (gpu_shader_cache.bin). `xattr -dr` may not touch such a file and exits with an error even when nothing carries the flag, so no Mac could install the Browser. The owner may write to every file first (a code signature doesn't cover permissions), and only a flag that is really still there fails the install.
#[cfg(target_os = "macos")]
pub(crate) fn remove_macos_quarantine(path: &Path) -> Result<(), String> {
    let failed = |reason: String| {
        format!(
            "Could not strip macOS quarantine from verified component {}: {reason}",
            path.display()
        )
    };
    let entries = files_and_folders(path).map_err(|error| failed(error.to_string()))?;
    for (entry, metadata) in &entries {
        let mut permissions = metadata.permissions();
        if permissions.mode() & 0o200 == 0 {
            permissions.set_mode(permissions.mode() | 0o200);
            if let Err(error) = fs::set_permissions(entry, permissions) {
                log::warn!("Could not make {} writable: {error}", entry.display());
            }
        }
    }
    let status = Command::new("/usr/bin/xattr")
        .args(["-dr", QUARANTINE])
        .arg(path)
        .status()
        .map_err(|error| failed(error.to_string()))?;
    if status.success() {
        return Ok(());
    }
    for (entry, _) in &entries {
        match quarantined(entry) {
            Ok(false) => {}
            Ok(true) => return Err(failed(format!("{} still has it", entry.display()))),
            Err(error) => return Err(failed(format!("{}: {error}", entry.display()))),
        }
    }
    log::warn!(
        "xattr exited with {status} on {}, which has no quarantine flag",
        path.display()
    );
    Ok(())
}

#[cfg(target_os = "macos")]
const QUARANTINE: &str = "com.apple.quarantine";

/// `path` and everything below it, without symbolic links and without following them.
#[cfg(target_os = "macos")]
fn files_and_folders(path: &Path) -> io::Result<Vec<(PathBuf, fs::Metadata)>> {
    let mut found = Vec::new();
    let mut next = vec![path.to_path_buf()];
    while let Some(path) = next.pop() {
        let metadata = path.symlink_metadata()?;
        if metadata.is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            for entry in fs::read_dir(&path)? {
                next.push(entry?.path());
            }
        }
        found.push((path, metadata));
    }
    Ok(found)
}

#[cfg(target_os = "macos")]
fn quarantined(path: &Path) -> io::Result<bool> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    let name = CString::new(QUARANTINE)?;
    // SAFETY: both strings end with NUL and outlive the call; without a buffer it only answers the size.
    let size = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            std::ptr::null_mut(),
            0,
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    if size >= 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOATTR | libc::ENOTSUP) => Ok(false),
        _ => Err(error),
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn remove_macos_quarantine(_path: &Path) -> Result<(), String> {
    Ok(())
}

pub(crate) fn write_install_marker(
    path: &Path,
    name: &str,
    version: &str,
    platform: &str,
    sha256: &str,
) -> Result<(), String> {
    let marker = serde_json::json!({
        "name": name,
        "version": version,
        "platform": platform,
        "sha256": sha256,
    });
    let encoded = format!(
        "{}\n",
        serde_json::to_string_pretty(&marker).map_err(|error| error.to_string())?
    );
    write_and_sync(&path.join(".ghostex-component.json"), encoded.as_bytes())
        .map_err(|error| format!("Could not write component install marker: {error}"))
}

/// What an install's `.ghostex-component.json` says it holds.
pub(crate) struct InstallMarker {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) platform: String,
    pub(crate) sha256: String,
}

/// The install marker in `path`, when it is there and well formed.
pub(crate) fn read_install_marker(path: &Path) -> Option<InstallMarker> {
    let data = fs::read_to_string(path.join(".ghostex-component.json")).ok()?;
    let marker = serde_json::from_str::<serde_json::Value>(&data).ok()?;
    let field = |key: &str| {
        marker
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    let sha256 = field("sha256").filter(|sha256| valid_sha256(sha256))?;
    Some(InstallMarker {
        name: field("name")?,
        version: field("version")?,
        platform: field("platform")?,
        sha256,
    })
}

pub(crate) fn marker_is_malformed(path: &Path) -> bool {
    let marker_path = path.join(".ghostex-component.json");
    match retry_transient_io(|| fs::read_to_string(&marker_path)) {
        Ok(data) => serde_json::from_str::<serde_json::Value>(&data).is_err(),
        Err(_) => false,
    }
}

pub(crate) fn installed_marker_matches(
    path: &Path,
    name: &str,
    version: &str,
    platform: &str,
    expected_sha256: Option<&str>,
) -> Result<bool, String> {
    match retry_transient_io(|| path.symlink_metadata()) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(format!(
                "Could not inspect component directory {}: {error}",
                path.display()
            ));
        }
    }
    let marker_path = path.join(".ghostex-component.json");
    let data = match retry_transient_io(|| fs::read_to_string(&marker_path)) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(format!(
                "Could not read component marker {}: {error}",
                marker_path.display()
            ));
        }
    };
    let marker = match serde_json::from_str::<serde_json::Value>(&data) {
        Ok(marker) => marker,
        Err(error) => {
            log::warn!(
                "Malformed component marker {} (treating component as damaged): {error}",
                marker_path.display()
            );
            return Ok(false);
        }
    };
    Ok(
        marker.get("name").and_then(serde_json::Value::as_str) == Some(name)
            && marker.get("version").and_then(serde_json::Value::as_str) == Some(version)
            && marker.get("platform").and_then(serde_json::Value::as_str) == Some(platform)
            && marker
                .get("sha256")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|sha256| {
                    valid_sha256(sha256)
                        && expected_sha256.is_none_or(|expected| sha256 == expected)
                }),
    )
}

#[allow(dead_code)]
pub(crate) fn directory_size(path: &Path) -> Result<u64, String> {
    let mut total = 0_u64;
    for entry in fs::read_dir(path)
        .map_err(|error| format!("Could not measure {}: {error}", path.display()))?
    {
        let entry =
            entry.map_err(|error| format!("Could not measure {}: {error}", path.display()))?;
        let metadata = entry
            .path()
            .symlink_metadata()
            .map_err(|error| format!("Could not measure {}: {error}", entry.path().display()))?;
        if metadata.is_dir() {
            total = total.saturating_add(directory_size(&entry.path())?);
        } else {
            total = total.saturating_add(metadata.len());
        }
    }
    Ok(total)
}

pub(crate) fn prune_temporary_install_artifacts(version_root: &Path) {
    let Ok(entries) = fs::read_dir(version_root) else {
        return;
    };
    let own = format!("{}-", std::process::id());
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let leftover = [".download-", ".install-", ".previous-"]
            .iter()
            .filter_map(|prefix| name.strip_prefix(prefix))
            .any(|stamp| !stamp.starts_with(&own));
        if !leftover {
            continue;
        }
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                let _ = fs::remove_dir_all(path);
            }
            Ok(_) => {
                let _ = fs::remove_file(path);
            }
            Err(_) => {}
        }
    }
}

/// Removes every version folder under `component_root` but `retained_version`, as far as it can.
///
/// CDXC:Components 2026-11-13 WHY:
/// GitHub #581 (Q2787): on Windows an old web runtime's files can still be open (a CEF helper still running, an antivirus scan, the search indexer), so removing its folder failed with "Access is denied" and that failure stopped the whole ensure: web pages and the in-app feedback form said "The web runtime needs another try" although the current version was installed and fine. Pruning is housekeeping, so a folder it can't remove is logged and left for the next ensure, which runs at every launch and tries again; the other old folders are still removed.
pub(crate) fn prune_other_versions(component_root: &Path, retained_version: &str) {
    let entries = match fs::read_dir(component_root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            log::warn!(
                "Could not prune component versions under {}: {error}",
                component_root.display()
            );
            return;
        }
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy() == retained_version
            || !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false)
        {
            continue;
        }
        if let Err(error) = fs::remove_dir_all(entry.path()) {
            log::warn!(
                "Could not prune old component version {} (trying again next time): {error}",
                entry.path().display()
            );
        }
    }
}

/// CDXC:CodeEditor 2026-10-20 WHY: code-server component versions are 84 characters, and under `%LOCALAPPDATA%\GhostexData\components\code-server\<version>\windows-native-x64\` the native editor's deepest files reached about 295 characters, past the 260 Windows still enforces on PowerShell and DLL loads. On Windows its version folder is a 16-character digest of the version instead (about 225 then); other components and platforms keep the plain version.
/// SEE-ALSO: the installed-editor scans in server/src/ghostex_cli/editors/prompt.rs and apps/desktop/src/app/helpers/remote/windows_code.rs, which match any folder name.
pub(crate) fn component_version_dir_name(name: &str, version: &str) -> String {
    if cfg!(windows) && name == CODE_SERVER_COMPONENT_NAME {
        use sha2::{Digest as _, Sha256};
        let digest = Sha256::digest(version.as_bytes());
        return digest[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
    }
    version.to_string()
}

pub(crate) fn unique_suffix() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
