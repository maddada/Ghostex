//! Brings one file of another computer here, for Files' Download and the chat's. Blocking: run it
//! off the main thread.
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
//! goes on from the byte it had.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use ghostex_i18n::{tr, tr_args};
use serde_json::{Value, json};

use crate::app::helpers::download_names::{safe_file_name, take_free_name};

const PART_BYTES: u64 = 4 * 1024 * 1024;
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

fn other_kind() -> DownloadError {
    tr("Only pictures, videos, audio, PDFs and text can be downloaded from outside the project.")
        .into()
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
            let link = self.link()?.ok_or_else(other_kind)?;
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
                } else {
                    Err(other_kind())
                };
                match one_file {
                    // Text, pages and data have a browser link, which also finds a relative path.
                    Err(DownloadError::Failed(_)) => self
                        .action(json!({ "action": "browserLink", "path": path }))
                        .map_err(named_file_refused),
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
/// SEE-ALSO: `browser_link_target` in server/src/project_docs/browser_link.rs.
fn named_file_refused(error: DownloadError) -> DownloadError {
    match error {
        DownloadError::Failed(reason) if reason.contains("not on the session computer") => {
            DownloadError::NotFound
        }
        DownloadError::Failed(reason) if reason.contains("this kind of file") => other_kind(),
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
    let partial = folder.join(format!(".ghostex-{}.part", uuid::Uuid::new_v4().simple()));
    let mut target = None;
    let saved = (|| {
        let mut file = File::create_new(&partial).map_err(not_saved)?;
        fetch(source, before.0, &mut file, progress)?;
        file.sync_all().map_err(not_saved)?;
        drop(file);
        if when_connected(progress, Instant::now(), || source.stat())? != before {
            return Err(changed());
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
    while let Some(url) = &link {
        if done == size {
            return Ok(());
        }
        let before = done;
        let part = fetch_part(&agent, url, size, &mut done, file, progress);
        if done > before {
            last_byte = Instant::now();
            refused = false;
            progress.waiting.store(false, Ordering::Relaxed);
        }
        match part {
            Ok(PartEnd::Whole) => continue,
            Ok(PartEnd::NoFile) if done == 0 => {
                too_big = TOO_BIG_HIDDEN;
                break;
            }
            Ok(PartEnd::NoFile) if refused => return Err(DownloadError::NotFound),
            Ok(PartEnd::NoFile) => refused = true,
            Err(DownloadError::Dropped) => wait_for_computer(progress, last_byte)?,
            Err(error) => return Err(error),
        }
        // That link is no good any more: ask for a new one and go on from here.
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
        status => Err(format!("That computer answered {status}. Try again.").into()),
    }
}

enum PartEnd {
    /// The whole part came.
    Whole,
    /// The link serves no file: it ended with a restart, or the file is gone.
    NoFile,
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
    let expected = format!("bytes {done}-{end}/{size}");
    let mut answer = agent
        .get(url)
        .header("Range", &format!("bytes={done}-{end}"))
        .call()
        .map_err(|_| DownloadError::Dropped)?;
    match answer.status().as_u16() {
        206 => {
            let given = answer
                .headers()
                .get("content-range")
                .and_then(|range| range.to_str().ok());
            if given != Some(expected.as_str()) {
                return Err(changed());
            }
        }
        404 => return Ok(PartEnd::NoFile),
        200 | 416 => return Err(changed()),
        // The tunnel's own answer while the computer behind it is away.
        502..=504 => return Err(DownloadError::Dropped),
        status => return Err(format!("That computer answered {status}. Try again.").into()),
    }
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

    /// A computer whose link `/1` cuts off within the second part and then ends, as a Ghostex that
    /// restarts does; `/2` is the link it gives after that.
    fn computer(content: Vec<u8>, cut_at: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut ended = false;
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

    /// A download that goes on after a drop has every byte once, keeps the file that had its name,
    /// and one that fails leaves nothing behind.
    #[test]
    fn a_dropped_download_goes_on_and_never_harms_what_is_there() {
        let content: Vec<u8> = (0..PART_BYTES as usize + 900_000)
            .map(|at| (at.wrapping_mul(2_654_435_761) >> 7) as u8)
            .collect();
        let origin = computer(content.clone(), PART_BYTES as usize + 300_000);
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
}
