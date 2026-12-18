//! What the remote screen window asks the viewed computer beside the stream, over plain HTTP under
//! the stream's own ticket address (server/src/remote_screen/proxy.rs): how long an answer takes,
//! a screenshot, and its shared files (apps/screen-helper/vendor/voxl-server-0.4.0/src/files.rs and
//! record.rs). Every call blocks; run them off the main thread.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

const QUICK: Duration = Duration::from_secs(5);
const SCREENSHOT: Duration = Duration::from_secs(30);
/// A screenshot is one PNG of a screen; anything larger is not one.
const SCREENSHOT_LIMIT: u64 = 128 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct ScreenLink {
    agent: ureq::Agent,
    /// The viewer address, ending in a slash.
    base: String,
    /// A connection is open already, so a question costs one trip and not the connection's too.
    warm: Arc<AtomicBool>,
}

/// One entry of a shared folder.
#[derive(Clone, Debug)]
pub(super) struct SharedFile {
    pub(super) name: String,
    pub(super) folder: bool,
    pub(super) size: u64,
    pub(super) modified_ms: u64,
}

/// Bytes moved so far, and whether the person stopped it.
#[derive(Default)]
pub(super) struct Progress {
    pub(super) bytes: AtomicU64,
    pub(super) stopped: AtomicBool,
}

impl ScreenLink {
    /// `viewer_url`: the address the stream's page is on, with or without a query.
    pub(super) fn new(viewer_url: &str) -> Self {
        let base = viewer_url.split(['?', '#']).next().unwrap_or_default();
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            // A loopback address: the person's proxy has no part in it.
            .proxy(None)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            base: format!("{}/", base.trim_end_matches('/')),
            warm: Arc::new(AtomicBool::new(false)),
        }
    }

    fn url(&self, path: &str, query: &[(&str, &str)]) -> String {
        let mut url = format!("{}{path}", self.base);
        if !query.is_empty() {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(query)
                .finish();
            url = format!("{url}?{query}");
        }
        url
    }

    fn ask(&self, path: &str) -> Result<(), String> {
        let mut answer = self
            .agent
            .get(self.url(path, &[]))
            .config()
            .timeout_global(Some(QUICK))
            .build()
            .call()
            .map_err(|error| error.to_string())?;
        // Read to its end, so the connection is kept for the next question.
        let _ = answer.body_mut().read_to_string();
        answer
            .status()
            .is_success()
            .then_some(())
            .ok_or_else(|| answer.status().to_string())
    }

    /// How long the computer takes to answer: one trip there and back.
    pub(super) fn delay(&self) -> Result<Duration, String> {
        if !self.warm.load(Ordering::Relaxed) {
            self.ask("healthz")?;
        }
        let asked = Instant::now();
        let answer = self.ask("healthz");
        self.warm.store(answer.is_ok(), Ordering::Relaxed);
        answer.map(|()| asked.elapsed())
    }

    /// The whole screen as a PNG, at the size it is streamed.
    pub(super) fn screenshot(&self) -> Result<Vec<u8>, String> {
        let mut answer = self
            .agent
            .get(self.url("screenshot", &[]))
            .config()
            .timeout_global(Some(SCREENSHOT))
            .build()
            .call()
            .map_err(|error| error.to_string())?;
        if !answer.status().is_success() {
            return Err(refusal(&mut answer));
        }
        answer
            .body_mut()
            .with_config()
            .limit(SCREENSHOT_LIMIT)
            .read_to_vec()
            .map_err(|error| error.to_string())
    }

    /// What is in a shared folder (`""` is the shared root): folders by name, then files, newest
    /// first.
    pub(super) fn list(&self, path: &str) -> Result<Vec<SharedFile>, String> {
        let mut answer = self
            .agent
            .get(self.url("files/list", &[("path", path)]))
            .config()
            .timeout_global(Some(SCREENSHOT))
            .build()
            .call()
            .map_err(|error| error.to_string())?;
        if !answer.status().is_success() {
            return Err(refusal(&mut answer));
        }
        let text = answer
            .body_mut()
            .read_to_string()
            .map_err(|error| error.to_string())?;
        let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
        let mut files: Vec<SharedFile> = value["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                Some(SharedFile {
                    name: entry["name"].as_str()?.to_string(),
                    folder: entry["dir"].as_bool() == Some(true),
                    size: entry["size"].as_u64().unwrap_or(0),
                    modified_ms: entry["mtime"].as_u64().unwrap_or(0),
                })
            })
            .collect();
        files.sort_by(|a, b| {
            b.folder.cmp(&a.folder).then_with(|| {
                if a.folder {
                    a.name.to_lowercase().cmp(&b.name.to_lowercase())
                } else {
                    b.modified_ms.cmp(&a.modified_ms)
                }
            })
        });
        Ok(files)
    }

    /// Saves a shared file (a folder arrives as a zip) into `folder` and answers where it is.
    pub(super) fn download(
        &self,
        path: &str,
        save_as: &str,
        folder: &Path,
        progress: &Progress,
    ) -> Result<PathBuf, String> {
        let mut answer = self
            .agent
            .get(self.url("files/download", &[("path", path)]))
            .call()
            .map_err(|error| error.to_string())?;
        if !answer.status().is_success() {
            return Err(refusal(&mut answer));
        }
        // The name is taken now, so another download of the same file gets its own. Written under
        // a name beside it until it is whole.
        let target =
            take_free_name(folder, safe_file_name(save_as)).map_err(|error| error.to_string())?;
        let partial = target.with_file_name(format!(
            ".{}.part",
            target.file_name().unwrap_or_default().to_string_lossy()
        ));
        let saved = (|| {
            let mut file = std::fs::File::create(&partial)?;
            let mut from = answer.body_mut().as_reader();
            copy_with_progress(&mut from, &mut file, progress)?;
            file.flush()?;
            std::fs::rename(&partial, &target)
        })();
        match saved {
            Ok(()) => Ok(target),
            Err(error) => {
                let _ = std::fs::remove_file(&partial);
                let _ = std::fs::remove_file(&target);
                Err(error.to_string())
            }
        }
    }

    /// Sends a file of this computer into a shared folder.
    pub(super) fn upload(
        &self,
        file: &Path,
        folder: &str,
        progress: Arc<Progress>,
    ) -> Result<(), String> {
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(|| "That file has no name.".to_string())?;
        let from = std::fs::File::open(file).map_err(|error| error.to_string())?;
        let mut answer = self
            .agent
            .put(self.url("files/upload", &[("path", folder), ("name", &name)]))
            .header("x-voxl-upload", "1")
            .content_type("application/octet-stream")
            .send(ureq::SendBody::from_owned_reader(CountedReader {
                from,
                progress,
            }))
            .map_err(|error| error.to_string())?;
        if answer.status().is_success() {
            Ok(())
        } else {
            Err(refusal(&mut answer))
        }
    }
}

struct CountedReader {
    from: std::fs::File,
    progress: Arc<Progress>,
}

impl Read for CountedReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.progress.stopped.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("Stopped"));
        }
        let read = self.from.read(buffer)?;
        self.progress
            .bytes
            .fetch_add(read as u64, Ordering::Relaxed);
        Ok(read)
    }
}

fn copy_with_progress(
    from: &mut impl Read,
    to: &mut impl Write,
    progress: &Progress,
) -> std::io::Result<()> {
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        if progress.stopped.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("Stopped"));
        }
        let read = from.read(&mut buffer)?;
        if read == 0 {
            return Ok(());
        }
        to.write_all(&buffer[..read])?;
        progress.bytes.fetch_add(read as u64, Ordering::Relaxed);
    }
}

/// The helper's own reason (`{"error": …}`), else the status.
fn refusal(answer: &mut ureq::http::Response<ureq::Body>) -> String {
    let status = answer.status();
    answer
        .body_mut()
        .read_to_string()
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value["error"].as_str().map(str::to_string))
        .unwrap_or_else(|| status.to_string())
}

/// The other computer names the file, so nothing in the name may lead out of the folder.
fn safe_file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_matches('.').to_string();
    if name.is_empty() {
        "download".to_string()
    } else {
        name
    }
}

/// Makes an empty file called `name` in `folder`, or `name (1).ext` and on when that is taken.
fn take_free_name(folder: &Path, name: String) -> std::io::Result<PathBuf> {
    let (stem, extension) = match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at..]),
        _ => (name.as_str(), ""),
    };
    let mut number = 0;
    loop {
        let path = folder.join(match number {
            0 => name.clone(),
            number => format!("{stem} ({number}){extension}"),
        });
        match std::fs::File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}
