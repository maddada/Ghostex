//! Parts on disk: `<store>/<part>/<version>/<platform>/`, each with a `part.json` saying which
//! contract it speaks and an `installed.json` saying what its files are, and a `.wanted` mark in the
//! part's folder once it is in use here.

use std::fs;
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::{packing, DownloadFailureReason, Failure, Part, SealedPart};

/// The file every part carries, written by tooling/first-use-parts/build-part.sh.
pub const PART_FILE: &str = "part.json";
const WANTED_FILE: &str = ".wanted";
/// What the install put in a version's folder, written last.
const RECORD_FILE: &str = "installed.json";

/// One file of an installed part.
///
/// CDXC:FirstUseParts 2026-12-27 WHY: a power cut or a full disk can leave a part's file empty or
/// half there, and loading half a library ends the whole app on Linux (a bus error, no error to
/// catch), at every start for the code colours. So trying to load it is no test. The sizes are
/// compared whenever a part is looked for, and the contents once in a run before it is used
/// ([`intact`]). This finds damage, not tampering: the signature covers the download.
#[derive(Serialize, Deserialize)]
struct FileRecord {
    /// Below the folder, with `/` on every platform.
    path: String,
    size: u64,
    sha256: String,
}

/// `<os>-<arch>`, as the component store names platforms.
pub fn platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    format!("{os}-{arch}")
}

/// A part that is ready to use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledPart {
    pub version: String,
    /// The folder its files are in.
    pub path: PathBuf,
    /// Whether this is the version the app sealed. An older one is used while that one downloads.
    pub current: bool,
}

/// The part is whole as far as its files' sizes say, and this build understands it.
fn usable(folder: &Path, part: &Part) -> bool {
    understood(folder, part)
        && recorded(folder).is_some_and(|files| {
            files.iter().all(|file| {
                fs::metadata(folder.join(&file.path)).is_ok_and(|found| found.len() == file.size)
            })
        })
}

/// Whether the folder holds what this build expects of the part, in the contract it speaks.
fn understood(folder: &Path, part: &Part) -> bool {
    let Some(holds) = part.holds() else {
        return false;
    };
    let contract = fs::read_to_string(folder.join(PART_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| Some(value.get("contract")?.as_str()?.to_string()));
    contract.as_deref() == Some(part.contract.as_str()) && folder.join(holds).is_file()
}

fn recorded(folder: &Path) -> Option<Vec<FileRecord>> {
    serde_json::from_slice(&fs::read(folder.join(RECORD_FILE)).ok()?).ok()
}

/// Whether every file still has the contents that were installed. Reads them all, which takes some
/// milliseconds. A file that can't be opened right now says nothing about its contents.
pub(crate) fn intact(folder: &Path) -> bool {
    recorded(folder).is_some_and(|files| {
        files.iter().all(|file| {
            fs::File::open(folder.join(&file.path)).map_or(true, |mut opened| {
                digest(&mut opened).map_or_else(
                    |error| held(&error),
                    |(size, sha256)| size == file.size && sha256 == file.sha256,
                )
            })
        })
    })
}

/// Whether Windows refused only because another program has the file open, as a virus scanner does
/// for a moment with files that were just written.
fn held(error: &std::io::Error) -> bool {
    // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION.
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// Tries `step` again for up to 1.5 seconds while another program holds the file.
fn patiently<T>(step: impl Fn() -> std::io::Result<T>) -> std::io::Result<T> {
    for wait in [50, 100, 200, 400, 750] {
        match step() {
            Err(error) if held(&error) => std::thread::sleep(Duration::from_millis(wait)),
            done => return done,
        }
    }
    step()
}

/// Sees a file onto the disk, on the filesystems that can.
fn flush(file: &fs::File) -> std::io::Result<()> {
    match file.sync_all() {
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::Unsupported | ErrorKind::InvalidInput
            ) =>
        {
            Ok(())
        }
        done => done,
    }
}

/// Records the unpacked files and sees them onto the disk, so the folder never gets its final name
/// before its contents are there.
fn record(staging: &Path) -> std::io::Result<()> {
    let mut folders = vec![staging.to_path_buf()];
    let mut files = Vec::new();
    let mut next = 0;
    while let Some(folder) = folders.get(next).cloned() {
        next += 1;
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                folders.push(entry.path());
                continue;
            }
            let file = entry.path();
            let path = file
                .strip_prefix(staging)
                .unwrap_or(&file)
                .iter()
                .map(|name| name.to_str())
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| std::io::Error::other("a file's name is not UTF-8"))?
                .join("/");
            // Windows flushes only a file that was opened for writing. One that is still held by
            // then can be read, and goes without the flush.
            let opened = patiently(|| {
                fs::OpenOptions::new()
                    .read(true)
                    .write(cfg!(windows))
                    .open(&file)
            });
            let (mut opened, writable) = match opened {
                Err(error) if held(&error) => (patiently(|| fs::File::open(&file))?, false),
                opened => (opened?, true),
            };
            let (size, sha256) = digest(&mut opened)?;
            if writable {
                flush(&opened)?;
            }
            files.push(FileRecord { path, size, sha256 });
        }
    }
    let mut written = fs::File::create(staging.join(RECORD_FILE))?;
    written.write_all(&serde_json::to_vec(&files)?)?;
    flush(&written)?;
    folders.iter().for_each(|folder| flush_folder(folder));
    Ok(())
}

/// Best effort: some filesystems refuse to flush a folder.
#[cfg(unix)]
fn flush_folder(folder: &Path) {
    if let Ok(folder) = fs::File::open(folder) {
        let _ = folder.sync_all();
    }
}

#[cfg(not(unix))]
fn flush_folder(_folder: &Path) {}

/// The version folders of a part, newest first.
fn versions(root: &Path, part: &Part) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(SystemTime, String, PathBuf)> = fs::read_dir(root.join(&part.name))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let version = entry.file_name().into_string().ok()?;
            if version.starts_with('.') || !entry.path().is_dir() {
                return None;
            }
            let folder = entry.path().join(part.platform());
            let at = fs::metadata(folder.join(PART_FILE))
                .and_then(|file| file.modified())
                .unwrap_or(UNIX_EPOCH);
            Some((at, version, folder))
        })
        .collect();
    found.sort_by(|left, right| right.0.cmp(&left.0));
    found
        .into_iter()
        .map(|(_, version, folder)| (version, folder))
        .collect()
}

/// The part to use now: the sealed version, else the newest older one with the same contract.
/// `trusted` says no to a folder whose files were found damaged.
pub(crate) fn installed(
    root: &Path,
    part: &Part,
    sealed: Option<&SealedPart>,
    trusted: &dyn Fn(&Path) -> bool,
) -> Option<InstalledPart> {
    if let Some(sealed) = sealed {
        let path = root
            .join(&part.name)
            .join(&sealed.version)
            .join(part.platform());
        if usable(&path, part) && trusted(&path) {
            return Some(InstalledPart {
                version: sealed.version.clone(),
                path,
                current: true,
            });
        }
    }
    versions(root, part)
        .into_iter()
        .find(|(_, folder)| usable(folder, part) && trusted(folder))
        .map(|(version, path)| InstalledPart {
            version,
            path,
            current: false,
        })
}

pub(crate) fn is_wanted(root: &Path, part: &Part) -> bool {
    root.join(&part.name).join(WANTED_FILE).is_file()
}

pub(crate) fn mark_wanted(root: &Path, part: &Part) -> std::io::Result<()> {
    let folder = root.join(&part.name);
    fs::create_dir_all(&folder)?;
    let mark = folder.join(WANTED_FILE);
    if !mark.exists() {
        fs::write(mark, "")?;
    }
    Ok(())
}

/// Whether this computer has met the part before (its folder is there, wanted or not).
pub(crate) fn is_known(root: &Path, part: &Part) -> bool {
    root.join(&part.name).is_dir()
}

pub(crate) fn mark_known(root: &Path, part: &Part) -> std::io::Result<()> {
    fs::create_dir_all(root.join(&part.name))
}

/// Removes what earlier runs left behind, and every version but `keep`. Called only at a start: a
/// page, a program or a library from the old version may still be open until then. A download of
/// this run may have begun already, and keeps its files.
pub(crate) fn tidy(root: &Path, part: &Part, keep: Option<&str>) {
    let Ok(entries) = fs::read_dir(root.join(&part.name)) else {
        return;
    };
    let own = format!("{}-", std::process::id());
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let leftover = [".download-", ".install-"]
            .iter()
            .filter_map(|kind| name.strip_prefix(kind))
            .any(|stamp| !stamp.starts_with(&own));
        let old = !name.starts_with('.') && keep.is_some_and(|keep| name != keep);
        if !leftover && !old {
            continue;
        }
        // Windows refuses while something still has a file open; the next start tries again.
        let _ = if entry.path().is_dir() {
            fs::remove_dir_all(entry.path())
        } else {
            fs::remove_file(entry.path())
        };
    }
}

/// Files an install makes on its way, removed however it ends.
pub(crate) struct Working {
    pub(crate) archive: PathBuf,
    pub(crate) staging: PathBuf,
}

impl Working {
    pub(crate) fn new(root: &Path, part: &Part) -> Result<Self, Failure> {
        let folder = root.join(&part.name);
        fs::create_dir_all(&folder).map_err(|error| {
            Failure::new(
                DownloadFailureReason::Other,
                format!("Could not make {}: {error}", folder.display()),
            )
        })?;
        let stamp = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        Ok(Self {
            archive: folder.join(format!(".download-{stamp}")),
            staging: folder.join(format!(".install-{stamp}")),
        })
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.archive);
        let _ = fs::remove_dir_all(&self.staging);
    }
}

/// A file's size and SHA-256.
fn digest(file: &mut fs::File) -> std::io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok((size, hex::encode(hasher.finalize()))),
            read => {
                size += read as u64;
                hasher.update(&buffer[..read]);
            }
        }
    }
}

/// Checks the downloaded archive's size and SHA-256 against what the release sealed.
pub(crate) fn check_archive(archive: &Path, sealed: &SealedPart) -> Result<(), Failure> {
    let failed = |reason, message: String| Err(Failure::new(reason, message));
    let mut file = match fs::File::open(archive) {
        Ok(file) => file,
        Err(error) => return failed(DownloadFailureReason::Other, error.to_string()),
    };
    let (size, digest) = match digest(&mut file) {
        Ok(found) => found,
        Err(error) => return failed(DownloadFailureReason::Other, error.to_string()),
    };
    if size != sealed.size_bytes {
        return failed(
            DownloadFailureReason::Server,
            format!("{size} of {} bytes arrived", sealed.size_bytes),
        );
    }
    if digest != sealed.sha256 {
        return failed(
            DownloadFailureReason::Checksum,
            format!("SHA-256 {digest}, expected {}", sealed.sha256),
        );
    }
    Ok(())
}

/// Unpacks a checked archive and moves it into place.
pub(crate) fn place(
    root: &Path,
    part: &Part,
    sealed: &SealedPart,
    working: &Working,
) -> Result<InstalledPart, Failure> {
    let other = |message: String| Failure::new(DownloadFailureReason::Other, message);
    packing::unpack_plain(&working.archive, &working.staging)
        .map_err(|error| other(format!("Could not unpack {}: {error}", part.title)))?;
    // A download made by an app can carry macOS's quarantine flag; the signature is checked by now.
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&working.staging)
        .stdin(std::process::Stdio::null())
        .status();
    if !understood(&working.staging, part) {
        return Err(Failure::new(
            DownloadFailureReason::Checksum,
            format!(
                "{} {} does not hold what this Ghostex needs",
                part.name, sealed.version
            ),
        ));
    }
    record(&working.staging)
        .map_err(|error| other(format!("Could not save {}: {error}", part.title)))?;
    let version = root.join(&part.name).join(&sealed.version);
    let path = version.join(part.platform());
    // The desktop and the `ghostex` command can fetch the same part at once. The one that comes
    // second keeps the first one's copy, which may be running by now.
    if usable(&path, part) && intact(&path) {
        return Ok(InstalledPart {
            version: sealed.version.clone(),
            path,
            current: true,
        });
    }
    let moved = fs::create_dir_all(&version).and_then(|()| {
        patiently(|| match fs::remove_dir_all(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => fs::rename(&working.staging, &path),
        })
    });
    moved.map_err(|error| other(format!("Could not install {}: {error}", part.title)))?;
    flush_folder(&version);
    flush_folder(&root.join(&part.name));
    Ok(InstalledPart {
        version: sealed.version.clone(),
        path,
        current: true,
    })
}
