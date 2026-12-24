//! Small files that hold what the user chose agents may do (Autopilot's choices, a workspace's
//! connector rules). Each save keeps an exact copy as `<file>.bak`; a file that can't be read is
//! set aside and the copy, or the strictest choices, stand in for it.
//!
//! CDXC:Settings 2026-12-24 WHY:
//! What someone saved stays in force when its file can't be read: the last save comes back from the copy, and with no good copy the strictest choices hold until the person sets them again. The damaged file stays beside the new one and the bell says so. This does not use `ghostex_paths::settings_file::save`, because its `.bak` is the file as it was up to an hour ago, which is right for a big file saved often. Here the copy has to be the very last save.

use std::collections::HashSet;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use ghostex_paths::durable_file::{retry_while_busy, write_durably};
use serde::{de::DeserializeOwned, Serialize};

use crate::notification_feed::store::{
    bounded_notification_body, insert_notification_feed_row, NewNotificationFeedRow,
    NOTIFICATION_FEED_KIND_SECURITY, SECURITY_NOTIFICATION_PROJECT_ID,
    SECURITY_NOTIFICATION_SESSION_PREFIX,
};
use crate::paths::GxserverPaths;

pub(crate) enum Read<T> {
    /// No such file: nothing was ever chosen.
    Missing,
    Saved(T),
    /// The file was damaged. It is kept as `kept`, and `value` is saved in its place.
    Repaired {
        value: T,
        /// `value` is the last save, not the strictest choices.
        last_save: bool,
        kept: PathBuf,
    },
    /// The file can't be opened, or couldn't be put right. `value` holds until it can; nothing may
    /// be saved over the file.
    Unreadable {
        value: T,
        last_save: bool,
    },
}

fn copy_of(path: &Path) -> PathBuf {
    let mut copy = path.as_os_str().to_os_string();
    copy.push(".bak");
    PathBuf::from(copy)
}

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    serde_json::from_slice(bytes).ok()
}

/// Reads `path`, putting a damaged file right first. The caller holds its own lock, so no other
/// save of the same file runs meanwhile.
pub(crate) fn read<T: DeserializeOwned + Serialize>(
    path: &Path,
    strictest: impl FnOnce() -> T,
) -> Read<T> {
    let copy = copy_of(path);
    let stand_in = || match fs::read(&copy).ok().and_then(|bytes| parse(&bytes)) {
        Some(value) => (value, true),
        None => (strictest(), false),
    };
    let bytes = match retry_while_busy(|| fs::read(path)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Read::Missing,
        Err(error) => {
            log_once(path, &error.to_string());
            let (value, last_save) = stand_in();
            return Read::Unreadable { value, last_save };
        }
    };
    if let Some(value) = parse(&bytes) {
        // A file saved before copies were kept, or by an older Ghostex since.
        if fs::read(&copy).ok().as_deref() != Some(bytes.as_slice()) {
            keep_copy(path, &bytes);
        }
        return Read::Saved(value);
    }
    let (value, last_save) = stand_in();
    let repaired = ghostex_paths::settings_file::keep_corrupt_copy(path, &bytes).and_then(|kept| {
        save(path, &value)?;
        Ok(kept)
    });
    match repaired {
        Ok(kept) => {
            eprintln!(
                "{} was damaged ({} bytes); kept it as {}.",
                path.display(),
                bytes.len(),
                kept.display()
            );
            Read::Repaired {
                value,
                last_save,
                kept,
            }
        }
        Err(error) => {
            log_once(path, &format!("damaged, and not put right: {error}"));
            Read::Unreadable { value, last_save }
        }
    }
}

/// Saves `value` as `path`, then as its copy.
pub(crate) fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let bytes = serde_json::to_vec_pretty(value)?;
    write_durably(path, &bytes)?;
    keep_copy(path, &bytes);
    Ok(())
}

/// An old copy must not outlive a newer save, so one that can't be replaced is removed.
fn keep_copy(path: &Path, bytes: &[u8]) {
    let copy = copy_of(path);
    if let Err(error) = write_durably(&copy, bytes) {
        eprintln!("Could not save {}: {error}", copy.display());
        let _ = fs::remove_file(&copy);
    }
}

/// These files are read again and again while they can't be opened.
fn log_once(path: &Path, problem: &str) {
    if first_time(&format!("log {}", path.display())) {
        eprintln!("Could not read {}: {problem}", path.display());
    }
}

fn first_time(key: &str) -> bool {
    static SAID: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    SAID.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashSet::new)
        .insert(key.to_string())
}

/// What a save is told while the file can't be read.
pub(crate) fn cannot_open(path: &Path) -> String {
    format!(
        "Check that you can open {}, then try again.",
        path.display()
    )
}

/// Puts a row in the bell, off this thread: the caller may be in the middle of a read of the
/// database. `id` names the file, so a newer row replaces its unread one.
pub(crate) fn tell(paths: &GxserverPaths, id: &str, title: &str, body: String) {
    let paths = paths.clone();
    let session_id = format!("{SECURITY_NOTIFICATION_SESSION_PREFIX}{id}");
    let title = title.to_string();
    std::thread::spawn(move || {
        let added = crate::storage::open_gxserver_database(&paths)
            .map_err(|error| error.to_string())
            .and_then(|db| {
                insert_notification_feed_row(
                    &db,
                    NewNotificationFeedRow {
                        project_id: SECURITY_NOTIFICATION_PROJECT_ID.to_string(),
                        session_id,
                        kind: NOTIFICATION_FEED_KIND_SECURITY,
                        title,
                        subtitle: "This computer".to_string(),
                        body: bounded_notification_body(&body),
                        agent_name: None,
                        attention_event_id: None,
                    },
                )
                .map_err(|error| error.message)
            });
        match added {
            Ok(_) => {
                if let Some(state) = crate::collab_shim::sidecar::app_state() {
                    crate::notification_feed::broadcast_notification_feed_changed(&state);
                }
            }
            Err(error) => eprintln!("Could not tell about a saved choices file: {error}"),
        }
    });
}

/// [`tell`], once until Ghostex restarts.
pub(crate) fn tell_once(paths: &GxserverPaths, id: &str, title: &str, body: String) {
    if first_time(&format!("tell {id}")) {
        tell(paths, id, title, body);
    }
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}
