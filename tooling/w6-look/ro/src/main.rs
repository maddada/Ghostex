// The functions of install_files.rs as they are in the repair, run on the path given.
use std::{fs, io, path::{Path, PathBuf}, ffi::CString, os::unix::{ffi::OsStrExt as _, fs::PermissionsExt as _}, process::Command};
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

fn main() { let p = std::env::args().nth(1).unwrap(); match remove_macos_quarantine(Path::new(&p)) { Ok(()) => println!("ok"), Err(error) => { println!("{error}"); std::process::exit(1) } } }
