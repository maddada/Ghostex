//! Parts on disk: `<store>/<part>/<version>/<platform>/`, each with a `part.json` saying which
//! contract it speaks, and a `.wanted` mark in the part's folder once it is in use here.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::{packing, DownloadFailureReason, Failure, Part, SealedPart};

/// The file every part carries, written by tooling/first-use-parts/build-part.sh.
pub const PART_FILE: &str = "part.json";
const WANTED_FILE: &str = ".wanted";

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

fn usable(folder: &Path, part: &Part) -> bool {
    let Some(holds) = part.holds() else {
        return false;
    };
    let contract = fs::read_to_string(folder.join(PART_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| Some(value.get("contract")?.as_str()?.to_string()));
    contract.as_deref() == Some(part.contract.as_str()) && folder.join(holds).is_file()
}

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
pub(crate) fn installed(
    root: &Path,
    part: &Part,
    sealed: Option<&SealedPart>,
) -> Option<InstalledPart> {
    if let Some(sealed) = sealed {
        let path = root
            .join(&part.name)
            .join(&sealed.version)
            .join(part.platform());
        if usable(&path, part) {
            return Some(InstalledPart {
                version: sealed.version.clone(),
                path,
                current: true,
            });
        }
    }
    versions(root, part)
        .into_iter()
        .find(|(_, folder)| usable(folder, part))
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

/// Removes what earlier attempts left behind, and every version but `keep`. Called only at a
/// start: a page, a program or a library from the old version may still be open until then.
pub(crate) fn tidy(root: &Path, part: &Part, keep: Option<&str>) {
    let Ok(entries) = fs::read_dir(root.join(&part.name)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let leftover = name.starts_with(".download-") || name.starts_with(".install-");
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

/// Checks the downloaded archive's size and SHA-256 against what the release sealed.
pub(crate) fn check_archive(archive: &Path, sealed: &SealedPart) -> Result<(), Failure> {
    let failed = |reason, message: String| Err(Failure::new(reason, message));
    let mut file = match fs::File::open(archive) {
        Ok(file) => file,
        Err(error) => return failed(DownloadFailureReason::Other, error.to_string()),
    };
    let mut hasher = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                size += read as u64;
                hasher.update(&buffer[..read]);
            }
            Err(error) => return failed(DownloadFailureReason::Other, error.to_string()),
        }
    }
    if size != sealed.size_bytes {
        return failed(
            DownloadFailureReason::Server,
            format!("{size} of {} bytes arrived", sealed.size_bytes),
        );
    }
    let digest = hex::encode(hasher.finalize());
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
    if !usable(&working.staging, part) {
        return Err(Failure::new(
            DownloadFailureReason::Checksum,
            format!(
                "{} {} does not hold what this Ghostex needs",
                part.name, sealed.version
            ),
        ));
    }
    let path = root
        .join(&part.name)
        .join(&sealed.version)
        .join(part.platform());
    let moved = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| match fs::remove_dir_all(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => fs::rename(&working.staging, &path),
        });
    moved.map_err(|error| other(format!("Could not install {}: {error}", part.title)))?;
    Ok(InstalledPart {
        version: sealed.version.clone(),
        path,
        current: true,
    })
}
