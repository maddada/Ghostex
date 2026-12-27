//! What the transcripts said about their sessions' links, kept in the database between gxserver
//! runs (table `session_link_scans`), so a start reads on from the last place instead of reading
//! every open session's transcript from its beginning.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use super::{
    remember_linear_workspace,
    transcript_scan::{cache, CachedScan, Scanner, TranscriptLinks},
    SessionLinkRef,
};

/// Raise it when the scan finds something else in the same words: every transcript is then read in
/// full once more.
const SCAN_RULES: u32 = 1;
/// A transcript that said nothing new is written down again once it grew this much, so a start
/// reads at most this again of it.
const WRITE_EVERY_BYTES: u64 = 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredScan {
    rules: u32,
    length: u64,
    modified_ns: Option<u64>,
    opened: Vec<String>,
    mentions: Vec<String>,
    linear_mentions: Vec<String>,
    user_github_mentions: Vec<String>,
    creating_calls: HashSet<String>,
    creating_without_id: bool,
    linear_urls: HashMap<String, String>,
}

impl StoredScan {
    fn of(scan: &CachedScan) -> Self {
        let Scanner {
            links,
            creating_calls,
            creating_without_id,
            linear_urls,
        } = &scan.scanner;
        let keys = |links: &[SessionLinkRef]| links.iter().map(SessionLinkRef::key).collect();
        Self {
            rules: SCAN_RULES,
            length: scan.len,
            modified_ns: scan
                .modified
                .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                .and_then(|at| u64::try_from(at.as_nanos()).ok()),
            opened: keys(&links.opened),
            mentions: keys(&links.mentions),
            linear_mentions: links.linear_mentions.clone(),
            user_github_mentions: keys(&links.user_github_mentions),
            creating_calls: creating_calls.clone(),
            creating_without_id: *creating_without_id,
            linear_urls: linear_urls.clone(),
        }
    }

    /// `None` when it was written under other rules or names a link this version cannot read.
    fn scan(self) -> Option<CachedScan> {
        let links = |keys: Vec<String>| -> Option<Vec<SessionLinkRef>> {
            keys.iter()
                .map(|key| SessionLinkRef::from_key(key))
                .collect()
        };
        if self.rules != SCAN_RULES {
            return None;
        }
        let links = TranscriptLinks {
            opened: links(self.opened)?,
            mentions: links(self.mentions)?,
            linear_mentions: self.linear_mentions,
            user_github_mentions: links(self.user_github_mentions)?,
        };
        Some(CachedScan {
            len: self.length,
            modified: self
                .modified_ns
                .and_then(|at| SystemTime::checked_add(&UNIX_EPOCH, Duration::from_nanos(at))),
            written: Some((self.length, links.clone())),
            scanner: Scanner {
                links,
                creating_calls: self.creating_calls,
                creating_without_id: self.creating_without_id,
                linear_urls: self.linear_urls,
            },
        })
    }
}

/// BLOCKING, once per run: takes up what the last run wrote down.
pub(crate) fn restore_link_scans(db: &Connection) -> rusqlite::Result<()> {
    static RESTORED: AtomicBool = AtomicBool::new(false);
    if !RESTORED.load(Ordering::Acquire) {
        take_up(db)?;
        RESTORED.store(true, Ordering::Release);
    }
    Ok(())
}

fn take_up(db: &Connection) -> rusqlite::Result<()> {
    let mut statement = db.prepare("SELECT path, rowJson FROM session_link_scans")?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(String, String)>>>()?;
    let mut cache = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (path, row) in rows {
        let Some(scan) = serde_json::from_str::<StoredScan>(&row)
            .ok()
            .and_then(StoredScan::scan)
        else {
            continue;
        };
        for url in scan.scanner.linear_urls.values() {
            remember_linear_workspace(url);
        }
        cache.insert(PathBuf::from(path), scan);
    }
    Ok(())
}

/// BLOCKING. Writes down what was read of the open sessions' transcripts since it was last written,
/// and once per run forgets the transcripts of sessions no longer open.
pub(crate) fn store_link_scans(db: &Connection, open: &HashSet<PathBuf>) -> rusqlite::Result<()> {
    static SWEPT: AtomicBool = AtomicBool::new(false);
    let mut changed: Vec<(&Path, StoredScan)> = Vec::new();
    {
        let mut cache = cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for path in open {
            if let Some(scan) = cache.get(path).filter(|scan| scan.is_worth_writing()) {
                changed.push((path, StoredScan::of(scan)));
            }
        }
    }
    let sweep = !SWEPT.load(Ordering::Acquire);
    if changed.is_empty() && !sweep {
        return Ok(());
    }
    let transaction = db.unchecked_transaction()?;
    for (path, scan) in &changed {
        let (Some(path), Ok(row)) = (path.to_str(), serde_json::to_string(scan)) else {
            continue;
        };
        transaction.execute(
            "INSERT INTO session_link_scans (path, rowJson) VALUES (?1, ?2) \
             ON CONFLICT (path) DO UPDATE SET rowJson = excluded.rowJson",
            params![path, row],
        )?;
    }
    if sweep {
        let known = transaction
            .prepare("SELECT path FROM session_link_scans")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        for path in known {
            if !open.contains(Path::new(&path)) {
                transaction.execute("DELETE FROM session_link_scans WHERE path = ?1", [path])?;
            }
        }
    }
    transaction.commit()?;
    SWEPT.store(true, Ordering::Release);
    let mut cache = cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (path, stored) in changed {
        // A pass runs alone, so what was written is what the cache still holds.
        if let Some(scan) = cache.get_mut(path).filter(|scan| scan.len == stored.length) {
            scan.written = Some((scan.len, scan.scanner.links.clone()));
        }
    }
    Ok(())
}

impl CachedScan {
    fn is_worth_writing(&self) -> bool {
        self.written.as_ref().is_none_or(|(length, links)| {
            *links != self.scanner.links
                || self.len < *length
                || self.len - length > WRITE_EVERY_BYTES
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::scan_transcript;
    use super::*;
    use crate::session_chat::SessionChatTranscriptAgent::Claude;

    /// A transcript read in part before a restart gives what one read whole gives, also for a pull
    /// request whose creation ran across the restart.
    #[test]
    fn a_scan_goes_on_after_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("transcript.jsonl");
        let row = |role: &str, content: serde_json::Value| {
            let message = serde_json::json!({"role": role, "content": content});
            serde_json::json!({"type": role, "message": message}).to_string() + "\n"
        };
        let call = serde_json::json!([{"type": "tool_use", "id": "c1", "name": "Bash",
            "input": {"command": "gh pr create --fill"}}]);
        let result = serde_json::json!([{"type": "tool_result", "tool_use_id": "c1",
            "content": "https://github.com/maddada/ghostex/pull/7"}]);
        let before = row(
            "user",
            "GHX-12 and https://linear.app/acme/issue/THE-3/x".into(),
        ) + &row("assistant", call);
        let after = row("user", result)
            + &row(
                "assistant",
                "see https://github.com/maddada/ghostex/issues/9".into(),
            );
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!(
            "../storage/migrations/0115_session_link_scans.sql"
        ))
        .unwrap();
        let open = HashSet::from([path.clone()]);
        let restart = || cache().lock().unwrap().remove(&path);

        std::fs::write(&path, &before).unwrap();
        scan_transcript(Claude, &path, "P1", "S1").unwrap();
        store_link_scans(&db, &open).unwrap();
        restart();
        take_up(&db).unwrap();
        let taken_up = cache().lock().unwrap().get(&path).unwrap().len;
        assert_eq!(taken_up, before.len() as u64);
        std::fs::write(&path, before + &after).unwrap();
        let gone_on = scan_transcript(Claude, &path, "P1", "S1").unwrap();
        restart();
        let whole = scan_transcript(Claude, &path, "P1", "S1").unwrap();

        assert_eq!(gone_on, whole);
        assert_eq!((whole.opened.len(), whole.linear_mentions.len()), (1, 2));
    }
}
