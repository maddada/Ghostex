//! Server packages older updates left behind in `<data>/gxserver`.
//!
//! Windows: the desktop app refreshes the managed package in place and moves the programs it
//! replaced to `package\.retired-native\<uuid>\previous` (running session hosts may still map
//! them). Linux, including WSL: every install unpacks into a new `releases/<name>` folder and points
//! the `package` link at it. macOS has one fixed `current` folder, and `gxserver setup` clears what
//! is beside it (`remove_leftover_releases` in server/src/setup.rs), so nothing is done there.
//!
//! CDXC:ServerDaemon 2026-12-23 DECISION:
//! User said "Do it" to clearing old server packages by itself after an update (35 GB had piled up on a Windows PC): the package in use and the one before it are kept, older ones go, including what has already piled up. Kept in any case: a package a running process still uses, an install in progress, and anything Ghostex did not put there. A locked file is left for the next pass without an error. It runs in the daily sweep, whose first pass comes minutes after gxserver started, so a version that does not stay up clears nothing.
//!
//! SEE-ALSO: apps/desktop/src/windows_terminal_backend/native_package.rs and windows_cli_link.rs (write `.retired-native`), apps/desktop/src/app/helpers/board_gxserver/daemon_status_and_install.rs (`release-<uuid>`), apps/desktop/src/windows_terminal_backend/platform/packaged_install.rs (`windows-app-<time>-<pid>`), server/src/setup.rs (`package.backup.<release>`): a new folder name there has to be added here. The copy "go back to the previous version" uses is `<data>/previous-version` and is not touched.
#![cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use super::files::Tally;

/// A folder this new may still be being written by an install.
const INSTALL_GRACE: Duration = Duration::from_secs(60 * 60);

/// What one pass removed.
#[derive(Debug, Default)]
pub(crate) struct RemovedPackages {
    pub tally: Tally,
    /// The names of the folders that went.
    pub names: Vec<String>,
    /// Old packages left because something still uses or locks them.
    pub in_use: usize,
}

pub(crate) fn prune_server_packages(gxserver_data_dir: &Path, now: SystemTime) -> RemovedPackages {
    #[cfg(windows)]
    let old = old_packages(retired_folders(gxserver_data_dir), now);
    #[cfg(target_os = "linux")]
    let old = old_packages(release_folders(gxserver_data_dir), now);
    #[cfg(not(any(windows, target_os = "linux")))]
    let old = {
        let _ = (gxserver_data_dir, now);
        Vec::new()
    };
    remove_packages(old, names_in_use, is_unlocked)
}

/// One folder an update left behind.
#[derive(Debug)]
struct PackageFolder {
    path: PathBuf,
    name: String,
    /// When the update made it.
    made_at: SystemTime,
    /// The last sign of an install writing it.
    touched_at: SystemTime,
    /// Holds a whole server, so it can be "the one before" (a failed install or a lone CLI link is not).
    has_server: bool,
}

impl PackageFolder {
    /// `None` for anything but a real folder: a link or junction is never followed or removed.
    fn read(path: PathBuf, name: String, has_server: bool) -> Option<Self> {
        let metadata = fs::symlink_metadata(&path).ok()?;
        if !metadata.is_dir() {
            return None;
        }
        let modified = metadata.modified().ok()?;
        // tar gives a folder the time it has in the archive; the change time is the real one.
        #[cfg(unix)]
        let modified = {
            use std::os::unix::fs::MetadataExt;
            let changed =
                Duration::new(metadata.ctime().max(0) as u64, metadata.ctime_nsec() as u32);
            modified.max(SystemTime::UNIX_EPOCH + changed)
        };
        let made_at = metadata.created().unwrap_or(modified);
        Some(Self {
            path,
            name,
            made_at,
            touched_at: modified.max(made_at),
            has_server,
        })
    }
}

/// The folders older than the newest one that holds a server: that one is the package before the
/// one in use, and whatever was made after it belongs to the same or a later update.
fn old_packages(folders: Vec<PackageFolder>, now: SystemTime) -> Vec<PackageFolder> {
    let Some(previous) = folders
        .iter()
        .filter(|folder| folder.has_server)
        .map(|folder| folder.made_at)
        .max()
    else {
        return Vec::new();
    };
    folders
        .into_iter()
        .filter(|folder| folder.made_at < previous)
        // A time in the future is no proof of age.
        .filter(|folder| {
            now.duration_since(folder.touched_at)
                .is_ok_and(|age| age > INSTALL_GRACE)
        })
        .collect()
}

/// Removes `old`, except what `in_use` names or a file `unlocked` refuses. When `in_use` cannot
/// tell (`None`), everything stays.
fn remove_packages(
    old: Vec<PackageFolder>,
    in_use: impl Fn(&[&str]) -> Option<HashSet<String>>,
    unlocked: impl Fn(&Path) -> bool,
) -> RemovedPackages {
    let mut removed = RemovedPackages::default();
    if old.is_empty() {
        return removed;
    }
    let names: Vec<&str> = old.iter().map(|folder| folder.name.as_str()).collect();
    let Some(busy) = in_use(&names) else {
        removed.in_use = old.len();
        return removed;
    };
    for folder in &old {
        // Every file is checked before the first one goes, so a package is never half removed
        // because its last file is locked.
        if busy.contains(&folder.name) || !all_files(&folder.path, &unlocked) {
            removed.in_use += 1;
            continue;
        }
        let before = removed.tally;
        remove_folder(&folder.path, &mut removed.tally);
        if removed.tally != before || !folder.path.exists() {
            removed.names.push(folder.name.clone());
        }
    }
    removed
}

fn all_files(dir: &Path, check: &impl Fn(&Path) -> bool) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.into_iter().all(|entry| {
        let Ok((path, kind)) = entry.and_then(|entry| Ok((entry.path(), entry.file_type()?)))
        else {
            return false;
        };
        if kind.is_dir() {
            all_files(&path, check)
        } else {
            !kind.is_file() || check(&path)
        }
    })
}

/// Deletes `dir` and what is in it. A link inside is removed as a link; what it points at stays.
fn remove_folder(dir: &Path, tally: &mut Tally) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            remove_folder(&path, tally);
        } else {
            // `ghostex.exe` is a hard link to gxserver.exe: only the last name frees the space.
            let bytes = if metadata.is_file() && link_count(&path) == Some(1) {
                metadata.len()
            } else {
                0
            };
            // Windows removes a link to a folder as a folder.
            if fs::remove_file(&path).is_ok() || (cfg!(windows) && fs::remove_dir(&path).is_ok()) {
                tally.files += 1;
                tally.bytes += bytes;
            }
        }
    }
    // Fails, as it should, while anything is left inside.
    let _ = fs::remove_dir(dir);
}

#[cfg(unix)]
fn link_count(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path)
        .ok()
        .map(|metadata| metadata.nlink())
}

#[cfg(windows)]
fn link_count(path: &Path) -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let file = fs::File::open(path).ok()?;
    // SAFETY: the handle stays open for the call and the struct is plain data.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let read = unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) };
    (read != 0).then_some(u64::from(info.nNumberOfLinks))
}

/// The lowercase `8-4-4-4-12` form both writers use, and nothing else a parser would take.
#[cfg(any(windows, target_os = "linux", test))]
fn is_uuid(name: &str) -> bool {
    uuid::Uuid::parse_str(name).is_ok_and(|id| id.hyphenated().to_string() == name)
}

/// `package\.retired-native\<uuid>` on Windows. The package in use is `package\bin`, beside them.
#[cfg(any(windows, test))]
fn retired_folders(gxserver_data_dir: &Path) -> Vec<PackageFolder> {
    let package = gxserver_data_dir.join("package");
    let retired = package.join(".retired-native");
    if !is_real_dir(&package) || !is_real_dir(&retired) {
        return Vec::new();
    }
    named_folders(&retired, is_uuid)
        .into_iter()
        .filter(|(path, _)| holds_only_retired_programs(path))
        .filter_map(|(path, name)| {
            let has_server = path.join("previous").join("gxserver.exe").is_file();
            PackageFolder::read(path, name, has_server)
        })
        .collect()
}

/// Exactly what native_package.rs and windows_cli_link.rs put in a retired folder: `new` and
/// `previous` with the package's programs, or a lone `ghostex.exe`.
#[cfg(any(windows, test))]
fn holds_only_retired_programs(folder: &Path) -> bool {
    let only = |dir: &Path, allowed: &dyn Fn(&str, fs::FileType) -> bool| {
        fs::read_dir(dir).is_ok_and(|mut entries| {
            entries.all(|entry| {
                entry.is_ok_and(|entry| {
                    entry.file_type().is_ok_and(|kind| {
                        entry
                            .file_name()
                            .to_str()
                            .is_some_and(|name| allowed(name, kind))
                    })
                })
            })
        })
    };
    let program = |name: &str, kind: fs::FileType| {
        kind.is_file()
            && matches!(
                name,
                "gxserver.exe" | "ghostex.exe" | "wmx.exe" | "build-identity.json"
            )
    };
    only(folder, &|name, kind| {
        (name == "ghostex.exe" && kind.is_file())
            || (matches!(name, "new" | "previous")
                && kind.is_dir()
                && only(&folder.join(name), &program))
    })
}

/// The Linux installs beside the one `package` points at. Nothing when `package` does not resolve:
/// the install in use is then unknown.
#[cfg(any(target_os = "linux", test))]
fn release_folders(gxserver_data_dir: &Path) -> Vec<PackageFolder> {
    let Ok(in_use) = fs::canonicalize(gxserver_data_dir.join("package")) else {
        return Vec::new();
    };
    let releases = gxserver_data_dir.join("releases");
    let mut folders = Vec::new();
    if is_real_dir(&releases) {
        folders.extend(named_folders(&releases, is_release_name));
    }
    folders.extend(named_folders(gxserver_data_dir, |name| {
        name.strip_prefix("package.backup.")
            .is_some_and(is_release_name)
    }));
    folders
        .into_iter()
        .filter(|(path, _)| fs::canonicalize(path).is_ok_and(|path| !in_use.starts_with(&path)))
        .filter_map(|(path, name)| {
            let has_server = path.join("bin").join("gxserver").is_file();
            PackageFolder::read(path, name, has_server)
        })
        .collect()
}

/// `release-<uuid>` (`release-<nanoseconds>` from older apps) or, inside WSL,
/// `windows-app-<seconds>-<pid>`.
#[cfg(any(target_os = "linux", test))]
fn is_release_name(name: &str) -> bool {
    let digits = |text: &str, least: usize| {
        text.len() >= least && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    if let Some(id) = name.strip_prefix("release-") {
        return is_uuid(id) || digits(id, 19);
    }
    name.strip_prefix("windows-app-")
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(seconds, pid)| digits(seconds, 10) && digits(pid, 1))
}

#[cfg(any(windows, target_os = "linux", test))]
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

#[cfg(any(windows, target_os = "linux", test))]
fn named_folders(dir: &Path, wanted: impl Fn(&str) -> bool) -> Vec<(PathBuf, String)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| Some((entry.path(), entry.file_name().into_string().ok()?)))
        .filter(|(_, name)| wanted(name))
        .collect()
}

/// Which of the folder names a running process mentions, or `None` when the processes cannot be
/// listed. The names are unique, so looking for them needs no path comparison.
///
/// CDXC:ServerDaemon 2026-12-23 WHY: the program file alone is not enough. A session's agent runs from elsewhere but was given its release's exact path as `GHOSTEX_CLI_EXECUTABLE` (`session_ghostex_cli_executable` in server/src/zmx/scripts.rs), and its chat sends run that program, so the environment counts as use too, as do open and mapped files, the working folder and the arguments.
#[cfg(target_os = "linux")]
fn names_in_use(names: &[&str]) -> Option<HashSet<String>> {
    let mut found = HashSet::new();
    let mut note = |text: &[u8]| {
        let text = String::from_utf8_lossy(text);
        for name in names {
            if text.contains(name) {
                found.insert((*name).to_string());
            }
        }
    };
    let mut listed_self = false;
    for entry in fs::read_dir("/proc").ok()?.flatten() {
        let file_name = entry.file_name();
        let Some(pid) = file_name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        listed_self |= pid == std::process::id();
        let process = entry.path();
        for file in ["cmdline", "environ", "maps"] {
            if let Ok(text) = fs::read(process.join(file)) {
                note(&text);
            }
        }
        let open_files = fs::read_dir(process.join("fd"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path());
        for link in [process.join("exe"), process.join("cwd")]
            .into_iter()
            .chain(open_files)
        {
            if let Ok(target) = fs::read_link(link) {
                note(target.as_os_str().as_encoded_bytes());
            }
        }
    }
    listed_self.then_some(found)
}

/// Windows reports where a running program's file is now, so a retired one reads as retired. A
/// process gxserver may not open is caught by [`is_unlocked`].
#[cfg(windows)]
fn names_in_use(names: &[&str]) -> Option<HashSet<String>> {
    let processes = crate::platform::process::process_ids();
    if processes.is_empty() {
        return None;
    }
    let mut found = HashSet::new();
    for program in processes
        .into_iter()
        .filter_map(crate::platform::process::process_image_path)
    {
        let program = program.to_string_lossy().to_ascii_lowercase();
        for name in names {
            if program.contains(name) {
                found.insert((*name).to_string());
            }
        }
    }
    Some(found)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn names_in_use(_names: &[&str]) -> Option<HashSet<String>> {
    None
}

/// Windows refuses to open a file for writing with no sharing while a process runs, maps or holds
/// it, which is also when it cannot be deleted.
#[cfg(windows)]
fn is_unlocked(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .share_mode(0)
        .open(path)
        .is_ok()
}

#[cfg(not(windows))]
fn is_unlocked(_path: &Path) -> bool {
    true
}

#[cfg(test)]
#[path = "packages_tests.rs"]
mod tests;
