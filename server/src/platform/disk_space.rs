//! Available disk space and volume identity for the volume holding a file or folder.

use std::path::Path;

/// Free space available to this user on the volume holding `path`, or `None` when it cannot be
/// read.
#[cfg(unix)]
pub(crate) fn available_bytes(path: &Path) -> Option<u64> {
    let probe = existing_ancestor(path)?;
    let stat = rustix::fs::statvfs(probe).ok()?;
    Some(stat.f_bavail.saturating_mul(stat.f_frsize))
}

/// Free space available to this user on the volume holding `path`, or `None` when it cannot be
/// read.
#[cfg(windows)]
pub(crate) fn available_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let probe = existing_ancestor(path)?;
    let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut free, mut total) = (0u64, 0u64);
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            &mut total,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

/// Free space available to this user on the volume holding `path`, or `None` when it cannot be
/// read.
#[cfg(not(any(unix, windows)))]
pub(crate) fn available_bytes(_path: &Path) -> Option<u64> {
    None
}

/// Whether the volume holding `path` has at least `required_bytes` available to this user.
/// Answers `true` when the OS cannot report free space so an unknown filesystem never blocks work.
pub(crate) fn has_enough_disk_space(path: &Path, required_bytes: u64) -> bool {
    available_bytes(path).is_none_or(|free| free >= required_bytes)
}

/// Identifies the volume holding `path` so concurrent disk-space reservations can tell whether
/// they share a filesystem. `None` when the volume cannot be determined (callers conservatively
/// assume the same volume).
#[cfg(unix)]
pub(crate) fn volume_key(path: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt as _;
    let probe = existing_ancestor(path)?;
    std::fs::metadata(probe)
        .ok()
        .map(|meta| meta.dev().to_string())
}

/// Identifies the volume holding `path` so concurrent disk-space reservations can tell whether
/// they share a filesystem. `None` when the volume cannot be determined (callers conservatively
/// assume the same volume).
#[cfg(windows)]
pub(crate) fn volume_key(path: &Path) -> Option<String> {
    use std::path::Component;
    let probe = existing_ancestor(path)?;
    let canonical = std::fs::canonicalize(probe).unwrap_or_else(|_| probe.to_path_buf());
    match canonical.components().next() {
        Some(Component::Prefix(prefix)) => {
            Some(prefix.as_os_str().to_string_lossy().to_ascii_uppercase())
        }
        _ => None,
    }
}

/// Identifies the volume holding `path` so concurrent disk-space reservations can tell whether
/// they share a filesystem.
#[cfg(not(any(unix, windows)))]
pub(crate) fn volume_key(_path: &Path) -> Option<String> {
    None
}

fn existing_ancestor(path: &Path) -> Option<&Path> {
    let start = if path.is_dir() {
        path
    } else {
        match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            Some(_) => Path::new("."),
            None => return None,
        }
    };
    start
        .ancestors()
        .find(|dir| !dir.as_os_str().is_empty() && dir.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_free_space_and_volume_for_files_and_pending_paths() {
        let root = tempfile::tempdir().unwrap();
        let nested_file = root.path().join("missing-subdir").join("copy.jsonl");
        let free = available_bytes(&nested_file).expect("tempdir volume reports free space");
        assert!(free > 0);
        assert!(has_enough_disk_space(&nested_file, 1));
        assert!(!has_enough_disk_space(&nested_file, u64::MAX));
        assert_eq!(volume_key(root.path()), volume_key(&nested_file));
    }
}
