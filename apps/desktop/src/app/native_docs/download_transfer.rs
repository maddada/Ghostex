//! Saves one file in this computer's Downloads folder, for every Download in the app: one of another
//! computer, one that is here already, or bytes the app holds. Blocking: run it off the main thread.
//!
//! CDXC:Docs 2026-12-22 WHY:
//! The file is read through the link the phone and Open Externally use (`openLink`,
//! server/src/file_links/), a part at a time: gxserver reads a whole answer into memory, so a file
//! asked for without a range would cost that computer its full size. A link never serves hidden
//! files, and a computer from before links has none; both fall back to `readResource`, which stops
//! at 12 MB.
//!
//! CDXC:Docs 2026-12-28 WHY:
//! A chat also names files outside its project. Those come through the link to that one file the
//! phone (`openSessionFileLink`) and the browser rows (`browserLink`) ask for, so Download reads
//! nothing they could not. The computer's address changes when its connection comes back and its
//! links end when its Ghostex restarts, so after a drop both are asked for again and the download
//! goes on from the byte it had, once the last bytes it has are still the same there.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use ghostex_gx_chat_core::composer::links::private_secret_file;
use ghostex_i18n::{tr, tr_args};
use serde_json::{Value, json};

use crate::app::helpers::download_names::{safe_file_name, take_free_name};

const PART_BYTES: u64 = 4 * 1024 * 1024;
const COPY_PART_BYTES: u64 = 64 * 1024 * 1024;
/// How much of what came before a drop is read again before the download goes on.
const TAIL_BYTES: u64 = 64 * 1024;
/// `RESOURCE_MAX_BYTES` in server/src/project_docs/limits.rs.
const WHOLE_FILE_MAX_BYTES: u64 = 12 * 1024 * 1024;

/// How long a download waits for a connection that dropped, from the last byte that came.
const WAIT_FOR_COMPUTER: Duration = Duration::from_secs(120);
const TRY_AGAIN_EVERY: Duration = Duration::from_secs(2);
/// Part files of downloads that never ended (Ghostex was closed) are removed after this long.
const LEFTOVER_AGE: Duration = Duration::from_secs(24 * 60 * 60);

const TOO_BIG: &str =
    "Ghostex on that computer can only send files up to 12 MB. Update it there, then try again.";
const TOO_BIG_HIDDEN: &str = "Hidden files over 12 MB can't be downloaded.";

fn disk_full() -> DownloadError {
    tr("There isn't enough free space on this computer.").into()
}

/// A path from `~` or a folder the app couldn't tell, of a kind only a whole path gets a link for.
fn needs_whole_path() -> DownloadError {
    tr("Ask the agent for the file's full path, then download that.").into()
}

fn changed() -> DownloadError {
    tr("The file changed while it was downloading. Try again.").into()
}

/// Bytes here so far, the file's size (0 until known), whether the person cancelled, and whether
/// the connection is down and it waits for it.
#[derive(Default)]
pub(crate) struct DownloadProgress {
    pub(crate) bytes: AtomicU64,
    pub(crate) total: AtomicU64,
    pub(crate) cancelled: AtomicBool,
    pub(crate) waiting: AtomicBool,
    /// The largest file worth bringing, in bytes; 0 is any.
    pub(crate) most: u64,
}

pub(crate) enum DownloadError {
    Cancelled,
    /// The computer didn't answer: worth waiting for once a download is on its way.
    Dropped,
    /// The computer has no such file.
    NotFound,
    /// A kind of file no link serves outside the project.
    OtherKind,
    Failed(String),
    /// Over [`DownloadProgress::most`].
    TooLarge,
}

impl DownloadError {
    /// The toast's line, in the current language.
    pub(crate) fn reason(&self, computer: &str) -> String {
        let computer = &[("computer", computer)];
        match self {
            Self::Cancelled | Self::TooLarge => String::new(),
            Self::Dropped => tr_args("The connection to {computer} dropped. Try again.", computer),
            Self::NotFound => tr_args("This file isn't on {computer}.", computer),
            Self::OtherKind => {
                tr("This kind of file can only be downloaded from inside the project.").to_string()
            }
            Self::Failed(reason) => reason.clone(),
        }
    }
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
    /// Runs one Files action there (`{action, …}`) and gives its answer; an error is a computer
    /// that didn't answer, not one that refused.
    pub(crate) ask: &'a dyn Fn(Value) -> Result<Value, String>,
    /// That computer's gxserver as this one reaches it now, when it has a tunnel.
    pub(crate) origin: &'a dyn Fn() -> Option<String>,
    pub(crate) file: RemoteFile<'a>,
}

/// Where a file is on its computer.
#[derive(Clone, Copy)]
pub(crate) enum RemoteFile<'a> {
    /// In the project, as Files names it.
    Project(&'a str),
    /// As a chat names it: absolute, from the home folder, or relative to its session's folder.
    Named(&'a str),
}

impl DownloadSource<'_> {
    fn path(&self) -> &str {
        match self.file {
            RemoteFile::Project(path) | RemoteFile::Named(path) => path,
        }
    }

    fn action(&self, params: Value) -> Result<Value, DownloadError> {
        let answer = (self.ask)(params).map_err(|_| DownloadError::Dropped)?;
        match answer["error"].as_str() {
            Some(error) => Err(error.into()),
            None => Ok(answer),
        }
    }

    /// The file's size there, and its change time where Files tells it.
    fn stat(&self) -> Result<(u64, Value), DownloadError> {
        if let RemoteFile::Named(_) = self.file {
            let link = self.link()?.ok_or(DownloadError::OtherKind)?;
            return Ok((size_behind(&link)?, Value::Null));
        }
        let answer = self.action(json!({ "action": "stat", "path": self.path() }))?;
        let file = &answer["file"];
        if file["missing"] == true {
            return Err(DownloadError::NotFound);
        }
        let size = file["size"]
            .as_u64()
            .ok_or("That computer didn't say how big the file is.")?;
        Ok((size, file["modifiedAt"].clone()))
    }

    /// The address the file is read from now; `None` when that computer hands out no link to it.
    fn link(&self) -> Result<Option<String>, DownloadError> {
        let path = self.path();
        let asked = match self.file {
            RemoteFile::Project(_) => self.action(json!({ "action": "openLink", "path": path })),
            RemoteFile::Named(_) => {
                let absolute = path.starts_with('/') || path.get(1..2) == Some(":");
                let one_file = if absolute {
                    self.action(json!({ "action": "openSessionFileLink", "filePath": path }))
                        .map_err(|error| named_file_refused(error, absolute))
                } else {
                    Err(DownloadError::OtherKind)
                };
                match one_file {
                    // Text, pages, data, documents and archives have a browser link, which also
                    // finds a relative path and one a chat shortened.
                    Err(DownloadError::OtherKind | DownloadError::NotFound) => self
                        .action(json!({ "action": "browserLink", "path": path, "download": true }))
                        .map_err(|error| named_file_refused(error, absolute)),
                    answer => answer,
                }
            }
        };
        let answer = match (asked, self.file) {
            (Ok(answer), _) => answer,
            (Err(DownloadError::Failed(_)), RemoteFile::Project(_)) => return Ok(None),
            (Err(error), _) => return Err(error),
        };
        let link = answer["linkPath"]
            .as_str()
            .filter(|link| link.starts_with('/'));
        Ok(match (link, (self.origin)()) {
            (Some(link), Some(origin)) => Some(format!("{origin}{link}?raw=1")),
            _ => None,
        })
    }
}

/// gxserver's reasons speak of opening the file; Download says its own.
/// SEE-ALSO: `browser_link_target` in server/src/project_docs/browser_link.rs, `file_link_path` in
/// server/src/file_links/registry.rs.
fn named_file_refused(error: DownloadError, absolute: bool) -> DownloadError {
    match error {
        DownloadError::Failed(reason)
            if reason.contains("not on the session computer")
                || reason.contains("does not exist on this computer") =>
        {
            DownloadError::NotFound
        }
        DownloadError::Failed(reason) if reason.to_lowercase().contains("this kind of file") => {
            if absolute {
                DownloadError::OtherKind
            } else {
                needs_whole_path()
            }
        }
        error => error,
    }
}

/// Waits a moment for the computer to come back; an error once [`WAIT_FOR_COMPUTER`] has passed
/// since `last_byte`.
fn wait_for_computer(progress: &DownloadProgress, last_byte: Instant) -> Result<(), DownloadError> {
    if last_byte.elapsed() > WAIT_FOR_COMPUTER {
        return Err(DownloadError::Dropped);
    }
    progress.waiting.store(true, Ordering::Relaxed);
    let again = Instant::now() + TRY_AGAIN_EVERY;
    while Instant::now() < again {
        if progress.cancelled.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Asks until the computer answers.
fn when_connected<T>(
    progress: &DownloadProgress,
    last_byte: Instant,
    ask: impl Fn() -> Result<T, DownloadError>,
) -> Result<T, DownloadError> {
    loop {
        match ask() {
            Err(DownloadError::Dropped) => wait_for_computer(progress, last_byte)?,
            answer => return answer,
        }
    }
}

/// Saves the file in `folder` under its own name, or `name (1).ext` when that is taken, and says
/// where. A cancelled or failed download leaves nothing there.
pub(crate) fn download(
    source: &DownloadSource<'_>,
    folder: &Path,
    progress: &DownloadProgress,
) -> Result<PathBuf, DownloadError> {
    remove_leftovers(folder);
    let path = source.path().replace('\\', "/");
    let name = safe_file_name(path.rsplit('/').next().unwrap_or_default());
    let before = source.stat()?;
    progress.total.store(before.0, Ordering::Relaxed);
    if progress.most > 0 && before.0 > progress.most {
        return Err(DownloadError::TooLarge);
    }
    into_folder(folder, name, progress, |file| {
        fetch(source, before.0, file, progress)?;
        if when_connected(progress, Instant::now(), || source.stat())? != before {
            return Err(changed());
        }
        Ok(())
    })
}

/// Copies `source`, a file of this computer, into `folder` as [`download`] saves one of another
/// computer. A file that is there already stays as it is and is the answer.
pub(crate) fn copy_here(
    source: &Path,
    folder: &Path,
    progress: &DownloadProgress,
) -> Result<PathBuf, DownloadError> {
    // Asked before it is opened: opening a pipe would wait for its writer.
    let metadata = std::fs::metadata(source).map_err(not_read)?;
    if !metadata.is_file() {
        return Err(tr("Only files can be downloaded.").into());
    }
    refuse_private(&source.canonicalize().map_err(not_read)?)?;
    let same_folder = source
        .parent()
        .and_then(|parent| Some(parent.canonicalize().ok()? == folder.canonicalize().ok()?));
    if same_folder == Some(true) {
        return Ok(source.to_path_buf());
    }
    let mut from = File::open(source).map_err(not_read)?;
    remove_leftovers(folder);
    progress.total.store(metadata.len(), Ordering::Relaxed);
    let name = source.file_name().unwrap_or_default().to_string_lossy();
    into_folder(folder, safe_file_name(&name), progress, |file| {
        keep_rights(file, &metadata);
        // A part at a time, so it can be cancelled.
        loop {
            if progress.cancelled.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled);
            }
            let copied =
                std::io::copy(&mut (&mut from).take(COPY_PART_BYTES), file).map_err(not_saved)?;
            if copied == 0 {
                return Ok(());
            }
            progress.bytes.fetch_add(copied, Ordering::Relaxed);
        }
    })
}

/// Saves `text`, what Files shows of a file with unsaved edits, in `folder` under the file's
/// `name`. `original` is the file when it is on this computer.
pub(crate) fn save_edited(
    name: &str,
    original: Option<&Path>,
    text: &str,
    folder: &Path,
    progress: &DownloadProgress,
) -> Result<PathBuf, DownloadError> {
    // A file deleted under its edits has no real path any more, and its text is all there is.
    let original = original.and_then(|path| path.canonicalize().ok());
    if let Some(original) = &original {
        refuse_private(original)?;
    }
    remove_leftovers(folder);
    into_folder(folder, safe_file_name(name), progress, |file| {
        if let Some(metadata) = original.and_then(|path| path.metadata().ok()) {
            keep_rights(file, &metadata);
        }
        file.write_all(text.as_bytes()).map_err(not_saved)
    })
}

/// `real` is a path without links: one, or a `..`, may lead to a private lock-link file.
fn refuse_private(real: &Path) -> Result<(), DownloadError> {
    if private_secret_file(&real.to_string_lossy()) {
        return Err(tr("Private files can't be downloaded.").into());
    }
    Ok(())
}

/// Gives the copy no more rights than `original` has: a file only its owner may read stays that
/// way in Downloads. Before anything is written into it. A drive that keeps no rights of its own
/// (exFAT, NTFS, some network folders) refuses this and decides them itself, so the copy goes on.
fn keep_rights(copy: &File, original: &std::fs::Metadata) {
    #[cfg(unix)]
    if let Ok(copied) = copy.metadata() {
        use std::os::unix::fs::PermissionsExt as _;
        let new_file = copied.permissions().mode() & 0o777;
        // A program stays one, for its owner.
        let mode = original.permissions().mode() & (new_file | 0o100) & 0o777;
        if mode != new_file {
            let _ = copy.set_permissions(std::fs::Permissions::from_mode(mode));
        }
    }
    #[cfg(not(unix))]
    let _ = (copy, original);
}

/// Saves `bytes` in `folder` as [`download`] saves a file of another computer.
pub(crate) fn save_here(
    name: &str,
    bytes: &[u8],
    folder: &Path,
    progress: &DownloadProgress,
) -> Result<PathBuf, DownloadError> {
    remove_leftovers(folder);
    into_folder(folder, safe_file_name(name), progress, |file| {
        file.write_all(bytes).map_err(not_saved)
    })
}

/// Saves what `fill` writes in `folder` as `name`, or `name (1).ext` when that is taken. It has a
/// hidden name until it is whole, and leaves nothing there when it fails or is cancelled.
fn into_folder(
    folder: &Path,
    name: String,
    progress: &DownloadProgress,
    fill: impl FnOnce(&mut File) -> Result<(), DownloadError>,
) -> Result<PathBuf, DownloadError> {
    let partial = folder.join(format!(".ghostex-{}.part", uuid::Uuid::new_v4().simple()));
    let mut target = None;
    let saved = (|| {
        let mut file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&partial)
            .map_err(not_saved)?;
        fill(&mut file)?;
        file.sync_all().map_err(not_saved)?;
        drop(file);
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

/// Removes the hidden part files a closed Ghostex left behind.
fn remove_leftovers(folder: &Path) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let ours = name
            .strip_prefix(".ghostex-")
            .and_then(|name| name.strip_suffix(".part"))
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let old = || {
            let changed = entry.metadata().ok()?.modified().ok()?;
            Some(changed.elapsed().ok()? > LEFTOVER_AGE)
        };
        if ours && old() == Some(true) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn not_read(error: std::io::Error) -> DownloadError {
    match error.kind() {
        std::io::ErrorKind::NotFound => DownloadError::NotFound,
        _ => format!("Couldn't read the file: {error}").into(),
    }
}

fn not_saved(error: std::io::Error) -> DownloadError {
    match error.kind() {
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => disk_full(),
        _ => format!("Couldn't save the file on this computer: {error}").into(),
    }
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
    let agent = agent();
    let mut last_byte = Instant::now();
    let mut link = when_connected(progress, last_byte, || source.link())?;
    let mut too_big = TOO_BIG;
    let mut done = 0u64;
    // Whether a link asked for since the last byte was refused already.
    let mut refused = false;
    // Whether the bytes here have to be compared with the file there before more are added.
    let mut unsure = false;
    while let Some(url) = &link {
        if done == size {
            return Ok(());
        }
        let before = done;
        let same = if unsure {
            check_tail(&agent, url, size, done, file)
        } else {
            Ok(PartEnd::Whole)
        };
        let part = match same {
            Ok(PartEnd::Whole) => {
                unsure = false;
                fetch_part(&agent, url, size, &mut done, file, progress)
            }
            other => other,
        };
        if done > before {
            last_byte = Instant::now();
            refused = false;
            progress.waiting.store(false, Ordering::Relaxed);
        }
        match part {
            Ok(PartEnd::Whole) => continue,
            // Its Ghostex may have restarted since it gave the link.
            Ok(PartEnd::NoFile) if !refused => refused = true,
            Ok(PartEnd::NoFile) if done == 0 => {
                too_big = TOO_BIG_HIDDEN;
                break;
            }
            Ok(PartEnd::NoFile) => return Err(DownloadError::NotFound),
            Err(DownloadError::Dropped) => wait_for_computer(progress, last_byte)?,
            Err(error) => return Err(error),
        }
        // That link is no good any more: ask for a new one and go on from here.
        unsure = done > 0;
        link = when_connected(progress, last_byte, || source.link())?;
    }
    if done > 0 || matches!(source.file, RemoteFile::Named(_)) {
        return Err(DownloadError::NotFound);
    }
    if size > WHOLE_FILE_MAX_BYTES {
        return Err(too_big.into());
    }
    let answer = source.action(json!({ "action": "readResource", "path": source.path() }))?;
    let data = answer["dataBase64"]
        .as_str()
        .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok())
        .ok_or("That computer sent an answer Ghostex can't read.")?;
    if data.len() as u64 != size {
        return Err(changed());
    }
    file.write_all(&data).map_err(not_saved)?;
    progress.bytes.store(size, Ordering::Relaxed);
    Ok(())
}

fn agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        // A loopback address: the person's proxy has no part in it.
        .proxy(None)
        // Only that computer's own links are read, never an address it points on to.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_recv_body(Some(Duration::from_secs(120)))
        .build();
    ureq::Agent::new_with_config(config)
}

/// The size of the file behind a link, from the answer to its first byte.
fn size_behind(url: &str) -> Result<u64, DownloadError> {
    let answer = agent()
        .get(url)
        .header("Range", "bytes=0-0")
        .call()
        .map_err(|_| DownloadError::Dropped)?;
    match answer.status().as_u16() {
        206 => answer
            .headers()
            .get("content-range")
            .and_then(|range| range.to_str().ok())
            .and_then(|range| range.rsplit('/').next())
            .and_then(|total| total.parse().ok())
            .ok_or_else(|| "That computer didn't say how big the file is.".into()),
        // An empty file has no first byte to give.
        200 => Ok(0),
        404 => Err(DownloadError::NotFound),
        502..=504 => Err(DownloadError::Dropped),
        status => Err(format!("That computer answered {status}. Try again.").into()),
    }
}

enum PartEnd {
    /// The whole part came.
    Whole,
    /// The link serves no file: it ended with a restart, or the file is gone.
    NoFile,
}

/// Asks for the bytes `from` to `end` of `url`; `None` when the link serves no file.
fn ask_part(
    agent: &ureq::Agent,
    url: &str,
    from: u64,
    end: u64,
    size: u64,
) -> Result<Option<ureq::http::Response<ureq::Body>>, DownloadError> {
    let expected = format!("bytes {from}-{end}/{size}");
    let answer = agent
        .get(url)
        .header("Range", &format!("bytes={from}-{end}"))
        .call()
        .map_err(|_| DownloadError::Dropped)?;
    match answer.status().as_u16() {
        206 => {
            let given = answer
                .headers()
                .get("content-range")
                .and_then(|range| range.to_str().ok());
            if given == Some(expected.as_str()) {
                Ok(Some(answer))
            } else {
                Err(changed())
            }
        }
        404 => Ok(None),
        200 | 416 => Err(changed()),
        // The tunnel's own answer while the computer behind it is away.
        502..=504 => Err(DownloadError::Dropped),
        status => Err(format!("That computer answered {status}. Try again.").into()),
    }
}

/// Compares the last of the `done` bytes in `file` with the file there: one replaced by another of
/// the same size during a drop must not be joined with the old one's start.
fn check_tail(
    agent: &ureq::Agent,
    url: &str,
    size: u64,
    done: u64,
    file: &mut File,
) -> Result<PartEnd, DownloadError> {
    let length = done.min(TAIL_BYTES);
    let Some(mut answer) = ask_part(agent, url, done - length, done - 1, size)? else {
        return Ok(PartEnd::NoFile);
    };
    let mut there = Vec::new();
    answer
        .body_mut()
        .as_reader()
        .take(length)
        .read_to_end(&mut there)
        .map_err(|_| DownloadError::Dropped)?;
    if there.len() as u64 != length {
        return Err(DownloadError::Dropped);
    }
    let mut here = vec![0u8; there.len()];
    file.seek(SeekFrom::Start(done - length))
        .and_then(|_| file.read_exact(&mut here))
        .map_err(not_saved)?;
    if here != there {
        return Err(changed());
    }
    Ok(PartEnd::Whole)
}

/// Reads the next part of `url` after the `done` bytes already in `file`.
fn fetch_part(
    agent: &ureq::Agent,
    url: &str,
    size: u64,
    done: &mut u64,
    file: &mut File,
    progress: &DownloadProgress,
) -> Result<PartEnd, DownloadError> {
    let end = (*done + PART_BYTES).min(size) - 1;
    let Some(mut answer) = ask_part(agent, url, *done, end, size)? else {
        return Ok(PartEnd::NoFile);
    };
    let mut buffer = vec![0u8; 128 * 1024];
    let mut body = answer.body_mut().as_reader();
    while *done <= end {
        if progress.cancelled.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let read = body.read(&mut buffer).map_err(|_| DownloadError::Dropped)?;
        if read == 0 {
            return Err(DownloadError::Dropped);
        }
        file.write_all(&buffer[..read]).map_err(not_saved)?;
        *done += read as u64;
        progress.bytes.store(*done, Ordering::Relaxed);
    }
    Ok(PartEnd::Whole)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// A computer whose link `/1` cuts off at `cut_at` and then ends, as a Ghostex that restarts
    /// does (`None`: it has ended before the first byte); the links after it serve `later`.
    fn computer(content: Vec<u8>, later: Vec<u8>, cut_at: Option<usize>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut ended = cut_at.is_none();
            let cut_at = cut_at.unwrap_or_default();
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let first = lines.next().unwrap().unwrap();
                let mut range = (0usize, 0usize);
                for line in lines
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                {
                    if let Some(asked) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        let (from, to) = asked.split_once('-').unwrap();
                        range = (from.parse().unwrap(), to.parse().unwrap());
                    }
                }
                let old = first.starts_with("GET /1");
                if old && ended {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                    );
                    continue;
                }
                let content = if old { &content } else { &later };
                let part = &content[range.0..=range.1.min(content.len() - 1)];
                let _ = write!(
                    stream,
                    "HTTP/1.1 206 Partial Content\r\ncontent-range: bytes {}-{}/{}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    range.0,
                    range.1,
                    content.len(),
                    part.len()
                );
                ended = old && (range.0..=range.1).contains(&cut_at);
                let sent = if ended { cut_at - range.0 } else { part.len() };
                let _ = stream.write_all(&part[..sent]);
            }
        });
        origin
    }

    /// A private lock-link file is copied by no way in, and a plain file is numbered.
    #[test]
    fn a_private_file_is_never_copied() {
        let root = std::env::temp_dir().join(format!("ghostex-copy-{}", uuid::Uuid::new_v4()));
        let (secrets, out) = (root.join("secret-requests"), root.join("out"));
        std::fs::create_dir_all(&secrets).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let private = secrets.join("0123456789abcdef0123456789abcdef");
        std::fs::write(&private, "made up").unwrap();
        let climbing = out.join("..").join("secret-requests");
        let mut ways = vec![private.clone(), climbing.join(private.file_name().unwrap())];
        #[cfg(unix)]
        {
            let link = root.join("notes.txt");
            std::os::unix::fs::symlink(&private, &link).unwrap();
            ways.push(link);
        }
        for way in ways {
            assert!(copy_here(&way, &out, &DownloadProgress::default()).is_err());
            let edited = save_edited("notes.txt", Some(&way), "x", &out, &Default::default());
            assert!(edited.is_err());
        }
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);

        let plain = root.join("plan.txt");
        std::fs::write(&plain, "plan").unwrap();
        for name in ["plan.txt", "plan (1).txt"] {
            let saved = copy_here(&plain, &out, &DownloadProgress::default());
            assert_eq!(saved.ok(), Some(out.join(name)));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Downloading a file with unsaved edits saves them in the copy alone: the file keeps what it
    /// had, a copy that is there already too, and a file deleted meanwhile still gives its text.
    #[test]
    fn unsaved_edits_reach_the_copy_and_never_the_file() {
        let root = std::env::temp_dir().join(format!("ghostex-edits-{}", uuid::Uuid::new_v4()));
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let (file, taken) = (root.join("plan.md"), out.join("plan.md"));
        std::fs::write(&file, "on disk").unwrap();
        std::fs::write(&taken, "earlier").unwrap();
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        let save = |text: &str, progress: &DownloadProgress| {
            save_edited("plan.md", Some(&file), text, &out, progress).ok()
        };

        let saved = save("edited ä", &DownloadProgress::default()).unwrap();
        assert_eq!(saved, out.join("plan (1).md"));
        assert_eq!(read(&saved), "edited ä");
        assert_eq!(
            (read(&file), read(&taken)),
            ("on disk".into(), "earlier".into())
        );

        let cancelled = DownloadProgress::default();
        cancelled.cancelled.store(true, Ordering::Relaxed);
        assert_eq!(save("cancelled", &cancelled), None);
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
        assert_eq!(read(&file), "on disk");

        std::fs::remove_file(&file).unwrap();
        let saved = save("all there is", &DownloadProgress::default()).unwrap();
        assert_eq!(read(&saved), "all there is");
        assert!(!file.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// What only the owner may read stays so in Downloads, copied as it is or with unsaved edits.
    #[cfg(unix)]
    #[test]
    fn a_copy_gets_no_more_rights_than_the_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = std::env::temp_dir().join(format!("ghostex-rights-{}", uuid::Uuid::new_v4()));
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let set = |path: &Path, mode| {
            std::fs::write(path, "x").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let progress = DownloadProgress::default();

        let diary = root.join("diary.txt");
        set(&diary, 0o600);
        let copied = copy_here(&diary, &out, &progress).ok().unwrap();
        let edited = save_edited("diary.txt", Some(&diary), "new", &out, &progress);
        assert_eq!((mode(&copied), mode(&edited.ok().unwrap())), (0o600, 0o600));

        let tool = root.join("tool.sh");
        set(&tool, 0o755);
        let copied = copy_here(&tool, &out, &progress).ok().unwrap();
        assert_eq!(mode(&copied) & 0o700, 0o700);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A download that goes on after a drop has every byte once, keeps the file that had its name,
    /// and one that fails leaves nothing behind.
    #[test]
    fn a_dropped_download_goes_on_and_never_harms_what_is_there() {
        let content: Vec<u8> = (0..PART_BYTES as usize + 900_000)
            .map(|at| (at.wrapping_mul(2_654_435_761) >> 7) as u8)
            .collect();
        let origin = computer(
            content.clone(),
            content.clone(),
            Some(PART_BYTES as usize + 300_000),
        );
        let folder = std::env::temp_dir().join(format!("gx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("Résumé film.mp4"), b"mine").unwrap();
        let links = Mutex::new(0);
        let size = Mutex::new(content.len());
        let ask = |params: Value| -> Result<Value, String> {
            if params["action"] == "stat" {
                return Ok(json!({ "file": { "size": *size.lock().unwrap(), "modifiedAt": 1 } }));
            }
            let mut links = links.lock().unwrap();
            *links += 1;
            Ok(json!({ "linkPath": format!("/{links}") }))
        };
        let source = DownloadSource {
            ask: &ask,
            origin: &|| Some(origin.clone()),
            file: RemoteFile::Project("out/Résumé film.mp4"),
        };
        let saved = download(&source, &folder, &DownloadProgress::default())
            .map_err(|error| error.reason("it"))
            .unwrap();
        assert_eq!(saved, folder.join("Résumé film (1).mp4"));
        assert!(std::fs::read(&saved).unwrap() == content);
        let first = folder.join("Résumé film.mp4");
        assert_eq!(std::fs::read(first).unwrap(), b"mine");

        *size.lock().unwrap() += 1;
        assert!(download(&source, &folder, &DownloadProgress::default()).is_err());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&folder);
    }
    /// Every link of `origin` in turn, to a project file of `size` bytes, saved in a new folder.
    fn bring(origin: String, size: usize) -> (Result<Vec<u8>, String>, usize) {
        let folder = std::env::temp_dir().join(format!("gx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let links = Mutex::new(0);
        let ask = |params: Value| -> Result<Value, String> {
            if params["action"] == "stat" {
                return Ok(json!({ "file": { "size": size, "modifiedAt": 1 } }));
            }
            let mut links = links.lock().unwrap();
            *links += 1;
            Ok(json!({ "linkPath": format!("/{links}") }))
        };
        let source = DownloadSource {
            ask: &ask,
            origin: &|| Some(origin.clone()),
            file: RemoteFile::Project("film.mp4"),
        };
        let saved = download(&source, &folder, &DownloadProgress::default())
            .map(|path| std::fs::read(path).unwrap())
            .map_err(|error| error.reason("it"));
        let left = std::fs::read_dir(&folder).unwrap().count();
        let _ = std::fs::remove_dir_all(&folder);
        (saved, left)
    }

    /// A file replaced during a drop by one of the same size is never joined with the old start.
    #[test]
    fn a_file_replaced_during_a_drop_is_not_mixed_with_the_old_one() {
        let origin = computer(vec![1; 900_000], vec![2; 900_000], Some(300_000));
        let (saved, left) = bring(origin, 900_000);
        assert_eq!(saved, Err(changed().reason("it")));
        assert_eq!(left, 0);
    }

    #[test]
    fn a_restart_before_the_first_byte_asks_for_a_new_link() {
        let origin = computer(vec![3; 900_000], vec![3; 900_000], None);
        assert_eq!(bring(origin, 900_000), (Ok(vec![3; 900_000]), 1));
    }
}
