//! Thread brief's briefs become work items, once: when the Work items version of the extension
//! (the one without its own server) is installed and on, every session's brief in the extension's
//! old store (`<extensions>/data/thread-brief/briefs.json`) turns into that session's items and
//! Topic, and the file is renamed `briefs.converted.json`, so it never runs twice and nothing is
//! lost.
//!
//! What each part becomes: the objective the Topic (the user's stays the user's); Next up items
//! Later, up next, in order; Done items Finished; Blocked items Waiting on what they waited on;
//! Parked items Later, parked.
//!
//! CDXC:Coordinators 2026-11-18 SEE-ALSO: session_work.rs (the user's decision to merge Briefs into
//! work items), ~/dev/_active/Ghostex-extensions/extensions/thread-brief/src/server.mjs in its 0.2.0
//! version (the store's shape).

use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::Connection;
use serde_json::Value;

use super::records::{now_iso, read_coordinator, read_thread, SessionKey};
use super::session_work::{read_topic, write_topic, TOPIC_MAX_CHARS, WORK_ITEMS_EXTENSION};
use super::work::{
    insert_new_work_item_in_tx, note_work_items_written, WorkEvent, WorkItem, WorkWait,
};

/// Set once this gxserver has looked: the conversion runs at most once per start.
static LOOKED: AtomicBool = AtomicBool::new(false);

/// The extension version that keeps work items instead of briefs: 0.3.0 and later.
fn keeps_work_items(version: &str) -> bool {
    let mut parts = version
        .split('.')
        .map(|part| part.parse::<u64>().unwrap_or(0));
    let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    (major, minor) >= (0, 3)
}

fn item_text(entry: &Value) -> String {
    entry
        .as_str()
        .or_else(|| entry["text"].as_str())
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn session_exists(db: &Connection, key: &SessionKey) -> bool {
    db.query_row(
        "SELECT 1 FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
        [&key.0, &key.1],
        |_| Ok(()),
    )
    .is_ok()
}

/// A coordinator or a coordinator's thread keeps no items of its own: a session promoted to
/// coordinator since its brief, or a thread, is left out.
fn is_coordinator_or_thread(db: &Connection, key: &SessionKey) -> bool {
    read_coordinator(db, &key.0, &key.1)
        .ok()
        .flatten()
        .is_some()
        || read_thread(db, &key.0, &key.1).ok().flatten().is_some()
}

/// A thread of a coordinator on another computer (`REMOTE_COORDINATOR_THREAD_KEY`).
fn is_remote_thread(db: &Connection, key: &SessionKey) -> bool {
    db.query_row(
        "SELECT runtimeSettingsJson FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
        [&key.0, &key.1],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    .is_some_and(|settings| {
        settings[super::REMOTE_COORDINATOR_THREAD_KEY]
            .as_str()
            .is_some_and(|reference| !reference.trim().is_empty())
    })
}

/// Where the last conversion's commit is noted, in the same transaction as its items: a start cut
/// off between the commit and the file's rename finishes the rename instead of converting again.
const CONVERTED_KEY: &str = "workItemsBriefsConverted";

/// One brief's items, written for `key`. Returns how many; `Err` on any failed write, which rolls
/// the whole conversion back.
fn import_brief(db: &Connection, key: &SessionKey, brief: &Value) -> Result<usize, ()> {
    // Finished items are stamped now, so the ones the brief had done stay under Finished today
    // instead of falling out of the panel's few days and the 14-day cleanup at once.
    let converted_at = now_iso();
    let at = brief["updatedAt"]
        .as_str()
        .filter(|at| chrono::DateTime::parse_from_rfc3339(at).is_ok())
        .map(str::to_string)
        .unwrap_or_else(now_iso);
    // A Topic is one line of at most 200 characters; a longer objective is cut to fit.
    let objective: String = item_text(&brief["objective"])
        .chars()
        .take(TOPIC_MAX_CHARS)
        .collect();
    if !objective.is_empty() && read_topic(db, key).is_null() {
        let by_user = brief["objectiveByUser"] == true;
        write_topic(db, key, &objective, by_user).map_err(|_| ())?;
    }
    let list = |field: &str| -> Vec<Value> {
        brief[field]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| !item_text(entry).is_empty())
            .collect()
    };
    let mut written = 0;
    let mut add =
        |title: String, status: &str, reason: &str, wait: Option<String>| -> Result<(), ()> {
            let finished = status == "finished";
            let mut item = WorkItem {
                number: 0,
                title: title.chars().take(200).collect(),
                status: status.to_string(),
                reason: reason.to_string(),
                waits: wait
                    .map(|on| {
                        vec![WorkWait {
                            on,
                            until: String::new(),
                            since: at.clone(),
                            every: String::new(),
                            over: String::new(),
                        }]
                    })
                    .unwrap_or_default(),
                history: vec![WorkEvent {
                    at: at.clone(),
                    kind: "add".to_string(),
                    text: "From the session's brief".to_string(),
                    status: status.to_string(),
                }],
                created_at: at.clone(),
                updated_at: if finished {
                    converted_at.clone()
                } else {
                    at.clone()
                },
                finished_at: finished.then(|| converted_at.clone()),
                ..WorkItem::default()
            };
            insert_new_work_item_in_tx(db, key, &mut item).map_err(|_| ())?;
            written += 1;
            Ok(())
        };
    for entry in list("blocked") {
        let on = item_text(&entry["waitingOn"]);
        let on = if on.is_empty() {
            "something outside".to_string()
        } else {
            on
        };
        add(item_text(&entry), "waiting", "", Some(on))?;
    }
    for entry in list("next") {
        add(item_text(&entry), "later", "next", None)?;
    }
    for entry in list("parked") {
        add(item_text(&entry), "later", "parked", None)?;
    }
    // Done is newest first in a brief; oldest first here, as the items were finished.
    for entry in list("done").into_iter().rev() {
        add(item_text(&entry), "finished", "", None)?;
    }
    Ok(written)
}

/// Where a converted file is kept: `briefs.converted.json`, or a dated name when an earlier
/// conversion's file is there.
fn converted_name(data: &std::path::Path) -> std::path::PathBuf {
    let kept = data.join("briefs.converted.json");
    if !kept.exists() {
        return kept;
    }
    data.join(format!(
        "briefs.converted-{}.json",
        chrono::Utc::now().format("%Y%m%d-%H%M%S")
    ))
}

/// Converts the old briefs once, when the Work items version of the extension is installed and
/// on. Called from the supervisor's tick (panel.rs).
pub(super) fn import_briefs_once(db: &Connection) {
    // Tests never reach the computer's real extensions folder.
    if cfg!(test) || LOOKED.load(Ordering::Relaxed) {
        return;
    }
    if !super::session_work::extension_on_cached() {
        return;
    }
    let paths = crate::paths::get_gxserver_paths(None);
    let extensions_dir = paths.extensions_dir.as_path();
    let installed = extensions_dir.join("installed").join(WORK_ITEMS_EXTENSION);
    let Ok(manifest) = crate::extensions::read_manifest(&installed, Some(WORK_ITEMS_EXTENSION))
    else {
        return;
    };
    if !keeps_work_items(&manifest.version) {
        return;
    }
    // One caller converts: the supervisor's tick and a request may both get here.
    if LOOKED.swap(true, Ordering::Relaxed) {
        return;
    }
    let data = extensions_dir.join("data").join(WORK_ITEMS_EXTENSION);
    let store = data.join("briefs.json");
    // Moved aside first, so a folder where the file cannot be renamed converts nothing (and a
    // later start converts nothing twice); put back if the conversion does not commit.
    let converting = data.join("briefs.converting.json");
    // A start cut off mid-way left it moved aside with nothing committed: it converts from there.
    if !converting.is_file() && std::fs::rename(&store, &converting).is_err() {
        return;
    }
    // Put back for a later tick to try again.
    let put_back = || {
        let _ = std::fs::rename(&converting, &store);
        LOOKED.store(false, Ordering::Relaxed);
    };
    // An earlier start committed this file's items and stopped before renaming it.
    let committed: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [CONVERTED_KEY],
            |row| row.get(0),
        )
        .ok();
    // The file's SHA-256 names the conversion its items came from.
    let fingerprint = std::fs::read(&converting)
        .map(|bytes| {
            use sha2::Digest as _;
            sha2::Sha256::digest(&bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        })
        .unwrap_or_default();
    if committed.as_deref() == Some(fingerprint.as_str()) {
        let _ = std::fs::rename(&converting, converted_name(&data));
        return;
    }
    let Some(briefs) = std::fs::read_to_string(&converting)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        // Not a brief store it can read: put back, and not tried again until the next start.
        let _ = std::fs::rename(&converting, &store);
        return;
    };
    // Every item and Topic in one immediate transaction (it holds the write lock from the
    // start): all of them or none.
    let Ok(transaction) =
        rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
    else {
        put_back();
        return;
    };
    let mut sessions = 0;
    let mut items = 0;
    for (reference, brief) in briefs["briefs"].as_object().into_iter().flatten() {
        let Some((project_id, session_id)) = reference.split_once(':') else {
            continue;
        };
        let key = (project_id.to_string(), session_id.to_string());
        if !session_exists(db, &key)
            || is_coordinator_or_thread(db, &key)
            || is_remote_thread(db, &key)
        {
            continue;
        }
        sessions += 1;
        match import_brief(db, &key, brief) {
            Ok(written) => items += written,
            Err(()) => {
                let _ = transaction.rollback();
                put_back();
                return;
            }
        }
    }
    let noted = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![CONVERTED_KEY, fingerprint, now_iso()],
    );
    if noted.is_err() || transaction.commit().is_err() {
        put_back();
        return;
    }
    if items > 0 {
        note_work_items_written();
    }
    let _ = std::fs::rename(&converting, converted_name(&data));
    eprintln!(
        "[gxserver] Work items: converted {sessions} session briefs into {items} work items once."
    );
}
