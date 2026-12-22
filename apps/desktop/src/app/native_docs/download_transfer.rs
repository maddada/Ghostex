//! Brings one file of another computer's project here. Blocking: run it off the main thread.
//!
//! CDXC:Docs 2026-12-22 WHY:
//! The file is read through the link the phone and Open Externally use (`openLink`,
//! server/src/file_links/), a part at a time: gxserver reads a whole answer into memory, so a file
//! asked for without a range would cost that computer its full size. A link never serves hidden
//! files, and a computer from before links has none; both fall back to `readResource`, which stops
//! at 12 MB.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};

use crate::app::helpers::download_names::{safe_file_name, take_free_name};

const PART_BYTES: u64 = 4 * 1024 * 1024;
/// `RESOURCE_MAX_BYTES` in server/src/project_docs/limits.rs.
const WHOLE_FILE_MAX_BYTES: u64 = 12 * 1024 * 1024;

const DROPPED: &str = "The connection to that computer dropped. Try again.";
const CHANGED: &str = "The file changed while it was downloading. Try again.";
const TOO_BIG: &str =
    "Ghostex on that computer can only send files up to 12 MB. Update it there, then try again.";
const TOO_BIG_HIDDEN: &str = "Hidden files over 12 MB can't be downloaded.";

/// Bytes here so far, the file's size (0 until known), and whether the person cancelled.
#[derive(Default)]
pub(crate) struct DownloadProgress {
    pub(crate) bytes: AtomicU64,
    pub(crate) total: AtomicU64,
    pub(crate) cancelled: AtomicBool,
}

pub(crate) enum DownloadError {
    Cancelled,
    Failed(String),
}

impl From<String> for DownloadError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<&str> for DownloadError {
    fn from(message: &str) -> Self {
        Self::Failed(message.to_string())
    }
}

/// The computer and file to download from.
pub(crate) struct DownloadSource<'a> {
    /// Runs one Files action there (`{action, …}`) and gives its answer.
    pub(crate) ask: &'a dyn Fn(Value) -> Result<Value, String>,
    /// That computer's gxserver as this one reaches it, when it has a tunnel.
    pub(crate) origin: Option<String>,
    /// The file as Files names it.
    pub(crate) path: &'a str,
}

impl DownloadSource<'_> {
    fn action(&self, action: &str) -> Result<Value, String> {
        let answer = (self.ask)(json!({ "action": action, "path": self.path }))?;
        match answer["error"].as_str() {
            Some(error) => Err(error.to_string()),
            None => Ok(answer),
        }
    }

    /// The file's size and change time there.
    fn stat(&self) -> Result<(u64, Value), DownloadError> {
        let answer = self.action("stat")?;
        let file = &answer["file"];
        if file["missing"] == true {
            return Err("The file is not on that computer any more.".into());
        }
        let size = file["size"]
            .as_u64()
            .ok_or("That computer didn't say how big the file is.")?;
        Ok((size, file["modifiedAt"].clone()))
    }
}

/// Saves the file in `folder` under its own name, or `name (1).ext` when that is taken, and says
/// where. A cancelled or failed download leaves nothing there.
pub(crate) fn download(
    source: &DownloadSource<'_>,
    folder: &Path,
    progress: &DownloadProgress,
) -> Result<PathBuf, DownloadError> {
    let name = safe_file_name(source.path.rsplit('/').next().unwrap_or_default());
    let before = source.stat()?;
    progress.total.store(before.0, Ordering::Relaxed);
    let partial = folder.join(format!(".ghostex-{}.part", uuid::Uuid::new_v4().simple()));
    let mut target = None;
    let saved = (|| {
        let mut file = File::create_new(&partial).map_err(not_saved)?;
        fetch(source, before.0, &mut file, progress)?;
        file.sync_all().map_err(not_saved)?;
        drop(file);
        if source.stat()? != before {
            return Err(CHANGED.into());
        }
        if progress.cancelled.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let path = target.insert(take_free_name(folder, name).map_err(not_saved)?);
        std::fs::rename(&partial, &path).map_err(not_saved)?;
        Ok(path.clone())
    })();
    if saved.is_err() {
        let _ = std::fs::remove_file(&partial);
        if let Some(target) = target {
            let _ = std::fs::remove_file(target);
        }
    }
    saved
}

fn not_saved(error: std::io::Error) -> DownloadError {
    format!("Couldn't save the file on this computer: {error}").into()
}

fn fetch(
    source: &DownloadSource<'_>,
    size: u64,
    file: &mut File,
    progress: &DownloadProgress,
) -> Result<(), DownloadError> {
    if size == 0 {
        return Ok(());
    }
    let link = source
        .action("openLink")
        .ok()
        .and_then(|answer| answer["linkPath"].as_str().map(str::to_string))
        .filter(|link| link.starts_with('/'));
    let mut too_big = TOO_BIG;
    if let (Some(origin), Some(link)) = (&source.origin, link) {
        if fetch_parts(&format!("{origin}{link}?raw=1"), size, file, progress)? {
            return Ok(());
        }
        too_big = TOO_BIG_HIDDEN;
    }
    if size > WHOLE_FILE_MAX_BYTES {
        return Err(too_big.into());
    }
    let answer = source.action("readResource")?;
    let data = answer["dataBase64"]
        .as_str()
        .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok())
        .ok_or("That computer sent an answer Ghostex can't read.")?;
    if data.len() as u64 != size {
        return Err(CHANGED.into());
    }
    file.write_all(&data).map_err(not_saved)?;
    progress.bytes.store(size, Ordering::Relaxed);
    Ok(())
}

/// Reads `url` a part at a time. `false`, with nothing written, when the link does not serve it.
fn fetch_parts(
    url: &str,
    size: u64,
    file: &mut File,
    progress: &DownloadProgress,
) -> Result<bool, DownloadError> {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        // A loopback address: the person's proxy has no part in it.
        .proxy(None)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_recv_body(Some(Duration::from_secs(120)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut buffer = vec![0u8; 128 * 1024];
    let mut done = 0u64;
    while done < size {
        let end = (done + PART_BYTES).min(size) - 1;
        let mut answer = agent
            .get(url)
            .header("Range", &format!("bytes={done}-{end}"))
            .call()
            .map_err(|_| DROPPED)?;
        match answer.status().as_u16() {
            206 => {
                let expected = format!("bytes {done}-{end}/{size}");
                let given = answer
                    .headers()
                    .get("content-range")
                    .and_then(|range| range.to_str().ok());
                if given != Some(expected.as_str()) {
                    return Err(CHANGED.into());
                }
            }
            404 if done == 0 => return Ok(false),
            404 | 416 => return Err(CHANGED.into()),
            status => return Err(format!("That computer answered {status}. Try again.").into()),
        }
        let mut body = answer.body_mut().as_reader();
        while done <= end {
            if progress.cancelled.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled);
            }
            let read = body.read(&mut buffer).map_err(|_| DROPPED)?;
            if read == 0 {
                return Err(DROPPED.into());
            }
            file.write_all(&buffer[..read]).map_err(not_saved)?;
            done += read as u64;
            progress.bytes.store(done, Ordering::Relaxed);
        }
    }
    Ok(true)
}
