//! The disk the home folder is on, read without the scanner.

use std::path::{Path, PathBuf};

use ghostex_gx_protocol::storage_component::VolumeInfo;

/// The home folder a scan starts at.
pub(super) fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|home| home.is_dir())
        .unwrap_or_else(|| ghostex_paths::GhostexPaths::resolve().home_dir)
}

/// The volume holding `path`: its mount point, size and free space for this user.
#[cfg(unix)]
pub(super) fn volume_of(path: &Path) -> VolumeInfo {
    use std::os::unix::ffi::OsStrExt as _;
    let mut info = VolumeInfo {
        mount: mount_point(path).display().to_string(),
        ..VolumeInfo::default()
    };
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return info;
    };
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) } == 0 {
        let block = stats.f_frsize as u64;
        info.total_bytes = (stats.f_blocks as u64).saturating_mul(block);
        info.free_bytes = (stats.f_bavail as u64).saturating_mul(block);
    }
    info
}

#[cfg(not(unix))]
pub(super) fn volume_of(path: &Path) -> VolumeInfo {
    VolumeInfo {
        mount: path
            .ancestors()
            .last()
            .unwrap_or(path)
            .display()
            .to_string(),
        ..VolumeInfo::default()
    }
}

/// The highest folder above `path` on the same device.
#[cfg(unix)]
fn mount_point(path: &Path) -> PathBuf {
    use std::os::unix::fs::MetadataExt as _;
    let Ok(device) = std::fs::metadata(path).map(|meta| meta.dev()) else {
        return path.to_path_buf();
    };
    let mut mount = path.to_path_buf();
    for parent in path.ancestors().skip(1) {
        match std::fs::metadata(parent) {
            Ok(meta) if meta.dev() == device => mount = parent.to_path_buf(),
            _ => break,
        }
    }
    mount
}

/// Free bytes on the home folder's volume now.
pub(super) fn home_free_bytes() -> u64 {
    volume_of(&home()).free_bytes
}

/// `darwin`, `linux`, `windows`.
pub(super) fn platform() -> String {
    match std::env::consts::OS {
        "macos" => "darwin".to_string(),
        other => other.to_string(),
    }
}
