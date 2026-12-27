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
    transcript_scan::{cache, Place, Scanner, TranscriptLinks, TranscriptScan},
    SessionLinkRef,
};
use crate::constants::GXSERVER_VERSION;

/// A transcript that said nothing new is written down again once it grew this much, so a start
/// reads at most this again of it.
const WRITE_EVERY_BYTES: u64 = 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredScan {
    /// Another version of Ghostex can find something else in the same words, so it reads them all
    /// once itself.
    version: String,
    read_to: u64,
    len: u64,
    modified_ns: Option<u64>,
    place: Place,
    opened: Vec<String>,
    mentions: Vec<String>,
    linear_mentions: Vec<String>,
    user_github_mentions: Vec<String>,
    creating_calls: HashSet<String>,
    creating_without_id: bool,
    linear_urls: HashMap<String, String>,
}

impl StoredScan {
    fn of(scan: &TranscriptScan) -> Self {
        let Scanner {
            links,
            creating_calls,
            creating_without_id,
            linear_urls,
        } = &scan.scanner;
        let keys = |links: &[SessionLinkRef]| links.iter().map(SessionLinkRef::key).collect();
        Self {
            version: GXSERVER_VERSION.to_string(),
            read_to: scan.read_to,
            len: scan.len,
            modified_ns: scan
                .modified
                .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                .and_then(|at| u64::try_from(at.as_nanos()).ok()),
            place: scan.place.clone(),
            opened: keys(&links.opened),
            mentions: keys(&links.mentions),
            linear_mentions: links.linear_mentions.clone(),
            user_github_mentions: keys(&links.user_github_mentions),
            creating_calls: creating_calls.clone(),
            creating_without_id: *creating_without_id,
            linear_urls: linear_urls.clone(),
        }
    }

    /// `None` when another version wrote it, or a link does not read back as it was.
    fn scan(self) -> Option<TranscriptScan> {
        let links = |keys: Vec<String>| -> Option<Vec<SessionLinkRef>> {
            keys.iter()
                .map(|key| SessionLinkRef::from_key(key).filter(|link| link.key() == *key))
                .collect()
        };
        if self.version != GXSERVER_VERSION {
            return None;
        }
        let links = TranscriptLinks {
            opened: links(self.opened)?,
            mentions: links(self.mentions)?,
            linear_mentions: self.linear_mentions,
            user_github_mentions: links(self.user_github_mentions)?,
        };
        Some(TranscriptScan {
            read_to: self.read_to,
            len: self.len,
            modified: self
                .modified_ns
                .and_then(|at| SystemTime::checked_add(&UNIX_EPOCH, Duration::from_nanos(at))),
            place: self.place,
            missed_rows: false,
            written: Some((self.read_to, links.clone())),
            scanner: Scanner {
                links,
                creating_calls: self.creating_calls,
                creating_without_id: self.creating_without_id,
                linear_urls: self.linear_urls,
            },
        })
    }
}

/// BLOCKING. What was last written down of the transcript at `path`; `None` when nothing was that
/// this version can go on from.
pub(super) fn stored_link_scan(db: &Connection, path: &Path) -> Option<TranscriptScan> {
    let row: String = db
        .prepare_cached("SELECT rowJson FROM session_link_scans WHERE path = ?1")
        .ok()?
        .query_row([path.to_str()?], |row| row.get(0))
        .ok()?;
    let scan = serde_json::from_str::<StoredScan>(&row).ok()?.scan()?;
    for url in scan.scanner.linear_urls.values() {
        remember_linear_workspace(url);
    }
    Some(scan)
}

/// BLOCKING. Writes down what was read of the open sessions' transcripts since it was last written,
/// and once per run forgets the transcripts of sessions no longer open.
pub(crate) fn store_link_scans(db: &Connection, open: &HashSet<PathBuf>) -> rusqlite::Result<()> {
    static SWEPT: AtomicBool = AtomicBool::new(false);
    let mut changed: Vec<(&Path, StoredScan, TranscriptLinks)> = Vec::new();
    {
        let mut cache = cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for path in open {
            if let Some(scan) = cache.get(path).filter(|scan| scan.is_worth_writing()) {
                changed.push((path, StoredScan::of(scan), scan.scanner.links.clone()));
            }
        }
    }
    let sweep = !SWEPT.load(Ordering::Acquire);
    if changed.is_empty() && !sweep {
        return Ok(());
    }
    let transaction = db.unchecked_transaction()?;
    for (path, scan, _) in &changed {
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
    // Another pass may have read on meanwhile; what it found is written after the next one.
    for (path, stored, links) in changed {
        if let Some(scan) = cache.get_mut(path) {
            scan.written = Some((stored.read_to, links));
        }
    }
    Ok(())
}

impl TranscriptScan {
    fn is_worth_writing(&self) -> bool {
        let can_go_on = self.place.seam.is_some() && !self.missed_rows;
        can_go_on
            && self.written.as_ref().is_none_or(|(read_to, links)| {
                *links != self.scanner.links
                    || self.read_to.saturating_sub(*read_to) > WRITE_EVERY_BYTES
            })
    }
}

#[cfg(test)]
mod tests {
    use super::super::scan_transcript;
    use super::*;
    use crate::session_chat::SessionChatTranscriptAgent::Claude;

    fn row(role: &str, content: serde_json::Value) -> String {
        let message = serde_json::json!({"role": role, "content": content});
        serde_json::json!({"type": role, "message": message}).to_string() + "\n"
    }

    /// A transcript read in part before a restart gives what one read whole gives, also for a pull
    /// request whose creation ran across the restart and a row that was half written then; one that
    /// was rewritten since is read from its beginning.
    #[test]
    fn a_scan_goes_on_after_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("transcript.jsonl");
        let call = serde_json::json!([{"type": "tool_use", "id": "c1", "name": "Bash",
            "input": {"command": "gh pr create --fill"}}]);
        let result = serde_json::json!([{"type": "tool_result", "tool_use_id": "c1",
            "content": "https://github.com/maddada/ghostex/pull/7"}]);
        let before = row(
            "user",
            "GHX-12 and https://linear.app/acme/issue/THE-3/x".into(),
        ) + &row("assistant", call);
        let result = row("user", result);
        let after = row(
            "assistant",
            "see https://github.com/maddada/ghostex/issues/9".into(),
        );
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!(
            "../storage/migrations/0116_session_link_scans.sql"
        ))
        .unwrap();
        let open = HashSet::from([path.clone()]);
        let restart = || drop(cache().lock().unwrap().remove(&path));
        let scan = |full_reads: usize| {
            scan_transcript(&db, Claude, &path, "P1", "S1", &mut { full_reads })
        };

        std::fs::write(&path, before.clone() + &result[..40]).unwrap();
        assert!(scan(0).is_none(), "a first read counts as a full one");
        scan(1).unwrap();
        store_link_scans(&db, &open).unwrap();
        restart();
        let stored = stored_link_scan(&db, &path).unwrap();
        assert_eq!(stored.read_to, before.len() as u64);

        std::fs::write(&path, before.clone() + &result + &after).unwrap();
        let gone_on = scan(0).expect("read on without a full read");
        restart();
        db.execute("DELETE FROM session_link_scans", []).unwrap();
        let whole = scan(1).unwrap();
        assert_eq!(gone_on, whole);
        assert_eq!((whole.opened.len(), whole.linear_mentions.len()), (1, 2));

        store_link_scans(&db, &open).unwrap();
        restart();
        let rewritten = row("user", "nothing here".into()).repeat(40);
        assert!(rewritten.len() > before.len() + result.len() + after.len());
        std::fs::write(&path, rewritten).unwrap();
        assert!(
            scan(0).is_none(),
            "another text at the place is not read on"
        );
        assert_eq!(scan(1).unwrap(), TranscriptLinks::default());
    }

    /// Links from messages the user went back before are gone, as after a full read; going on after
    /// a resume is no rewind.
    #[test]
    fn a_rewind_since_the_last_look_reads_the_transcript_again() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("transcript.jsonl");
        let row = |id: &str, parent: &str, role: &str, text: &str| {
            let message = serde_json::json!({"role": role, "content": text});
            serde_json::json!({"type": role, "uuid": id, "parentUuid": parent, "message": message})
                .to_string()
                + "\n"
        };
        let hook = |id: &str, parent: &str| {
            serde_json::json!({"type": "attachment", "uuid": id, "parentUuid": parent,
                "attachment": {"type": "hook_success", "hookEvent": "SessionStart"}})
            .to_string()
                + "\n"
        };
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!(
            "../storage/migrations/0116_session_link_scans.sql"
        ))
        .unwrap();
        let scan = |full_reads: usize| {
            scan_transcript(&db, Claude, &path, "P1", "S1", &mut { full_reads })
        };

        let mut rows = row("p1", "", "user", "GHX-1") + &row("a1", "p1", "assistant", "done");
        std::fs::write(&path, &rows).unwrap();
        assert_eq!(scan(1).unwrap().linear_mentions, ["GHX-1"]);

        rows += &(row("p2", "a1", "user", "GHX-2") + &row("a2", "p2", "assistant", "done"));
        rows += &(hook("h1", "a2") + &hook("h2", "a2") + &row("p3", "h2", "user", "GHX-3"));
        rows += &row("a3", "p3", "assistant", "done");
        std::fs::write(&path, &rows).unwrap();
        let gone_on = scan(0).expect("nothing was taken back");
        assert_eq!(gone_on.linear_mentions, ["GHX-1", "GHX-2", "GHX-3"]);

        for rewind in [
            row("p4", "a1", "user", "GHX-4"),
            hook("h3", "a1") + &row("p5", "h3", "user", "GHX-5"),
        ] {
            std::fs::write(&path, rows.clone() + &rewind).unwrap();
            assert!(scan(0).is_none(), "a rewind needs a full read");
            let mentions = scan(1).unwrap().linear_mentions;
            assert_eq!(mentions.len(), 2, "{mentions:?}");
            assert_eq!(mentions[0], "GHX-1");
        }
    }
}
