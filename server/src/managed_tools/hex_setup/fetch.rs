//! Hex's files from its maker's release service: the manifest, and downloads that carry on where
//! they stopped and are checked by size and SHA-256 before anything opens them.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{Run, Stop};
use crate::managed_tools::hex::{manifest_target, Target};
use crate::managed_tools::{download, paths};

/// The Anomaly release service Hex's own updater and installers use.
const RELEASE_ORIGIN: &str = "https://anoma.ly";
const MANIFEST_PATH: &str = "/release/hex/desktop/stable.json";
/// A download that hears nothing for this long counts as offline.
const READ_TIMEOUT: Duration = Duration::from_secs(20);
const REPORT_EVERY: Duration = Duration::from_millis(200);

/// HTTPS only, redirects included.
fn agent() -> ureq::Agent {
    crate::http_agent::config()
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(READ_TIMEOUT))
        .max_redirects(8)
        .user_agent("Ghostex")
        .build()
        .into()
}

/// Where unfinished downloads wait, apart from the scratch folders other installs clean up.
pub(super) fn saved_dir() -> PathBuf {
    paths::tools_root().join("hex-setup")
}

/// Every part file's size together.
pub(super) fn saved_bytes() -> u64 {
    fs::read_dir(saved_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "part"))
        .filter_map(|entry| entry.metadata().ok())
        .map(|meta| meta.len())
        .sum()
}

pub(super) fn manifest() -> Result<Value, Stop> {
    let url = format!("{RELEASE_ORIGIN}{MANIFEST_PATH}");
    let response = agent().get(&url).call().map_err(stop)?;
    crate::http_agent::read_json(response).map_err(|error| {
        Stop::failed(
            "download",
            "Hex's download list couldn't be read. Try again.",
        )
        .detail(error.to_string())
    })
}

/// `name`'s file in the manifest. Its URL must stay on the release service.
pub(super) fn target(manifest: &Value, name: &str) -> Result<Target, Stop> {
    let target = manifest_target(manifest, name, RELEASE_ORIGIN).map_err(|error| {
        Stop::failed("download", "Hex has no download for this computer.").detail(error)
    })?;
    if !target.url.starts_with(&format!("{RELEASE_ORIGIN}/")) {
        return Err(Stop::unverified("The download list named another website."));
    }
    Ok(target)
}

/// A request that failed: no answer means offline, an HTTP status is the service's own problem.
fn stop(error: ureq::Error) -> Stop {
    match error {
        ureq::Error::StatusCode(code) => Stop::failed(
            "download",
            "Hex's download service isn't working right now. Try again in a few minutes.",
        )
        .detail(format!("anoma.ly answered HTTP {code}.")),
        // Waiting doesn't help with these: a certificate that isn't the site's, or a redirect that
        // left HTTPS.
        error if untrusted(&error) => Stop::failed(
            "download",
            "This network doesn't let Ghostex reach anoma.ly safely. Try another network.",
        )
        .detail(error.to_string()),
        other => Stop::Offline(other.to_string()),
    }
}

fn untrusted(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::RequireHttpsOnly(_) | ureq::Error::Rustls(_) | ureq::Error::Tls(_) => true,
        // How rustls reports a failed handshake through the stream it reads.
        ureq::Error::Io(error) => error.kind() == std::io::ErrorKind::InvalidData,
        _ => false,
    }
}

/// Downloads `target`, from where an earlier try stopped, and checks its size and SHA-256. The
/// answer is the finished file in `dir`, which the caller moves or deletes.
pub(super) fn fetch(target: &Target, dir: &Path, run: &Run) -> Result<PathBuf, Stop> {
    let part = dir.join(format!("{}.part", target.sha256));
    let written = |error: std::io::Error| {
        Stop::failed(
            "disk",
            "Ghostex couldn't save the download on this computer.",
        )
        .detail(format!("{}: {error}", part.display()))
    };
    fs::create_dir_all(dir).map_err(written)?;
    // Parts of an older release are of no use anymore.
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path != part && path.extension().is_some_and(|ext| ext == "part") {
            let _ = fs::remove_file(path);
        }
    }
    let mut have = fs::metadata(&part).map(|meta| meta.len()).unwrap_or(0);
    if have > target.size {
        let _ = fs::remove_file(&part);
        have = 0;
    }
    run.app_bytes(have, target.size);
    if have < target.size {
        let request = agent().get(&target.url);
        let response = if have > 0 {
            request.header("range", format!("bytes={have}-"))
        } else {
            request
        }
        .call()
        .map_err(stop)?;
        // A server that ignores the range sends the whole file again.
        if response.status().as_u16() != 206 {
            have = 0;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .append(have > 0)
            .truncate(have == 0)
            .open(&part)
            .map_err(written)?;
        // One byte over the published size is enough to refuse the file.
        let mut reader = response
            .into_body()
            .into_reader()
            .take(target.size - have + 1);
        let mut buffer = vec![0u8; 256 * 1024];
        let mut reported = Instant::now();
        loop {
            run.check()?;
            let read = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) => return Err(Stop::Offline(error.to_string())),
            };
            file.write_all(&buffer[..read]).map_err(written)?;
            have += read as u64;
            if reported.elapsed() >= REPORT_EVERY {
                reported = Instant::now();
                run.app_bytes(have, target.size);
            }
        }
        file.sync_all().map_err(written)?;
        if have < target.size {
            return Err(Stop::Offline("The download was cut short.".to_string()));
        }
    }
    run.app_bytes(target.size, target.size);
    let matches = have == target.size
        && download::sha256_file(&part).is_ok_and(|actual| actual == target.sha256);
    if !matches {
        let _ = fs::remove_file(&part);
        return Err(Stop::unverified(
            "The file's checksum isn't the one Hex's maker published.",
        ));
    }
    Ok(part)
}

/// A small file of the release (the Linux signature), checked the same way.
pub(super) fn fetch_small(target: &Target) -> Result<Vec<u8>, Stop> {
    let mut bytes = Vec::new();
    agent()
        .get(&target.url)
        .call()
        .map_err(stop)?
        .into_body()
        .into_reader()
        .take(64 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|error| Stop::Offline(error.to_string()))?;
    use sha2::Digest as _;
    if hex::encode(sha2::Sha256::digest(&bytes)) != target.sha256 {
        return Err(Stop::unverified(
            "The signature's checksum isn't the one Hex's maker published.",
        ));
    }
    Ok(bytes)
}

/// Moves the checked download to `to` atomically (across filesystems: writes a sibling temp file
/// beside `to`, flushes it, then renames into place).
pub(super) fn place(part: &Path, to: &Path) -> Result<(), Stop> {
    let copy = || -> std::io::Result<()> {
        if fs::rename(part, to).is_err() {
            let parent = to.parent().unwrap_or(Path::new("."));
            fs::create_dir_all(parent)?;
            let temp = to.with_file_name(format!(
                ".{}.part-{}",
                to.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("hex"),
                uuid::Uuid::new_v4()
            ));
            let moved = (|| -> std::io::Result<()> {
                let mut src = File::open(part)?;
                let mut dst = File::create(&temp)?;
                std::io::copy(&mut src, &mut dst)?;
                dst.sync_all()?;
                drop(dst);
                fs::rename(&temp, to)
            })();
            if moved.is_err() {
                let _ = fs::remove_file(&temp);
                return moved;
            }
            fs::remove_file(part)?;
        }
        Ok(())
    };
    copy().map_err(|error| {
        Stop::failed(
            "disk",
            "Ghostex couldn't save the download on this computer.",
        )
        .detail(error.to_string())
    })
}
