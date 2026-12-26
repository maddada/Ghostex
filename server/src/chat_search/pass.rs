//! One transaction for all the chats a pass reads.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use super::indexer::Indexer;
use crate::session_chat::SessionChatTranscriptAgent;

/// Words wait no longer than this for the chats read after them.
const LONGEST_WAIT: Duration = Duration::from_millis(250);
/// A chat that gained more than this can take longer to read: nothing waits for it.
const MUCH_GAINED: u64 = 256 * 1024;

/// The transaction of a pass.
#[derive(Default)]
pub(super) struct Pass {
    open: Option<Open>,
}

struct Open {
    begun: Instant,
    /// The transcripts read in it.
    transcripts: Vec<i64>,
    /// `Indexer::newest_at` before it.
    newest_at: i64,
}

impl Indexer {
    /// `catch_up` for each of `chats`. Returns whether any of them gained something.
    ///
    /// CDXC:Sessions 2026-12-27 WHY:
    /// Every commit writes a new piece of both word indexes and the pages around it, however few words it adds. With one transaction a chat, 40 working agents made the index write 34 MB a minute for well under 1 MB of words (issue #2587).
    pub(super) fn catch_up_together(
        &mut self,
        chats: Vec<(i64, PathBuf, SessionChatTranscriptAgent)>,
    ) -> bool {
        self.pass = Some(Pass::default());
        let mut indexed_any = false;
        for (id, path, agent) in chats {
            indexed_any |= self.catch_up(id, &path, agent);
            let open = self.pass.as_ref().and_then(|pass| pass.open.as_ref());
            if open.is_some_and(|open| open.begun.elapsed() >= LONGEST_WAIT) {
                self.commit_pass();
            }
        }
        self.commit_pass();
        self.pass = None;
        indexed_any
    }

    /// Begins to write what transcript `id` gained (`gained` bytes), in the pass's transaction if
    /// there is one.
    pub(super) fn begin(
        &mut self,
        id: i64,
        gained: u64,
        agent: SessionChatTranscriptAgent,
    ) -> bool {
        // An OpenCode chat is first brought up to date from OpenCode's own database.
        if gained > MUCH_GAINED || agent == SessionChatTranscriptAgent::OpenCode {
            self.commit_pass();
        }
        let newest_at = self.newest_at;
        let Some(pass) = &mut self.pass else {
            return self.db.execute_batch("BEGIN").is_ok();
        };
        if pass.open.is_none() {
            if self.db.execute_batch("BEGIN").is_err() {
                return false;
            }
            pass.open = Some(Open {
                begun: Instant::now(),
                transcripts: Vec::new(),
                newest_at,
            });
        }
        if let Some(open) = &mut pass.open {
            open.transcripts.push(id);
        }
        true
    }

    /// Ends what `begin` began, and answers whether it is stored. In a pass it is stored with the
    /// others, and all of them are forgotten if that fails.
    pub(super) fn commit(&mut self) -> bool {
        if self.pass.is_none() {
            return self.db.execute_batch("COMMIT").is_ok();
        }
        let still_open = !self.db.is_autocommit();
        if !still_open {
            self.forget_pass();
        }
        still_open
    }

    pub(super) fn roll_back(&mut self) {
        let _ = self.db.execute_batch("ROLLBACK");
        self.forget_pass();
    }

    fn commit_pass(&mut self) {
        let Some(pass) = self.pass.as_mut().filter(|pass| pass.open.is_some()) else {
            return;
        };
        if self.db.execute_batch("COMMIT").is_ok() {
            pass.open = None;
        } else {
            self.roll_back();
        }
    }

    /// Nothing of the open transaction was stored: its chats are read again from where the index
    /// says, by the next sweep.
    fn forget_pass(&mut self) {
        let Some(open) = self.pass.as_mut().and_then(|pass| pass.open.take()) else {
            return;
        };
        self.newest_at = open.newest_at;
        for id in &open.transcripts {
            self.transcripts.remove(id);
            self.verified.remove(id);
            self.readers.remove(id);
        }
        for known in self
            .sessions
            .values_mut()
            .flat_map(|chats| chats.values_mut())
        {
            let read = known.transcript.as_ref().map(|(id, _, _)| id);
            if read.is_some_and(|id| open.transcripts.contains(id)) {
                known.updated_at.clear();
            }
        }
        self.rows_stamp = None;
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fmt::Write, path::Path};

    use super::*;
    use crate::{chat_search::store, server::tests::helpers::test_app_state};

    fn add(path: &Path, chat: usize, messages: std::ops::Range<usize>) {
        let mut rows = std::fs::read_to_string(path).unwrap_or_default();
        for number in messages {
            let text = format!("chat{chat} word{number}");
            writeln!(
                rows,
                r#"{{"type":"user","uuid":"u{chat}-{number}","timestamp":"2026-12-27T00:00:00.000Z","message":{{"role":"user","content":"{text}"}}}}"#
            )
            .unwrap();
        }
        std::fs::write(path, rows).unwrap();
    }

    /// A disk that is full for a moment, in the middle of a pass and wherever in it: words of any
    /// chat that were read but not stored would never be found again.
    #[test]
    fn no_words_are_lost_when_the_disk_is_full_for_a_moment() {
        let folder = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(folder.path().to_path_buf()));
        let mut indexer = Indexer::new(test_app_state(paths)).unwrap();
        let agent = SessionChatTranscriptAgent::Claude;
        let chats: Vec<_> = (0..3)
            .map(|chat| {
                let path = folder.path().join(format!("chat{chat}.jsonl"));
                add(&path, chat, 0..3);
                let id = store::insert_transcript(&indexer.db, &path.to_string_lossy(), "claude");
                (id.unwrap(), path, agent)
            })
            .collect();
        let mut written = 3;
        let pages = |indexer: &Indexer| -> i64 {
            let count = "PRAGMA page_count";
            indexer.db.query_row(count, [], |row| row.get(0)).unwrap()
        };
        let limit = |indexer: &Indexer, pages: i64| {
            let set = format!("PRAGMA max_page_count = {pages}");
            indexer.db.query_row(&set, [], |_| Ok(())).unwrap();
        };
        indexer.catch_up_together(chats.clone());
        let mut full = 0;
        for free in 0..24 {
            // The one in the middle has more than one commit's worth of messages.
            for (chat, more) in [(0, 5), (1, 450), (2, 5)] {
                add(&chats[chat].1, chat, written..written + more);
            }
            written += 450;
            let now = pages(&indexer);
            limit(&indexer, now + free);
            indexer.catch_up_together(chats.clone());
            full += usize::from(stored(&indexer) != all(&chats));
            limit(&indexer, 1 << 30);
            indexer.catch_up_together(chats.clone());
            assert!(
                stored(&indexer) == all(&chats),
                "words lost with {free} free pages"
            );
        }
        assert!(full > 5, "the disk was full {full} times");
    }

    /// The words the index finds.
    fn stored(indexer: &Indexer) -> BTreeSet<String> {
        let mut messages = indexer
            .db
            .prepare("SELECT rowid, text FROM messages")
            .unwrap();
        let mut found = indexer
            .db
            .prepare("SELECT count(*) FROM short_fts WHERE rowid = ?1")
            .unwrap();
        let rows = messages
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get(1)?)))
            .unwrap();
        rows.map(Result::unwrap)
            .filter(|(row, _)| found.query_row([row], |row| row.get::<_, i64>(0)).unwrap() == 1)
            .map(|(_, text)| text)
            .collect()
    }

    fn all(chats: &[(i64, PathBuf, SessionChatTranscriptAgent)]) -> BTreeSet<String> {
        let words = |path: &PathBuf| -> Vec<String> {
            let rows = std::fs::read_to_string(path).unwrap();
            rows.lines()
                .map(|row| {
                    let row: serde_json::Value = serde_json::from_str(row).unwrap();
                    row["message"]["content"].as_str().unwrap().to_string()
                })
                .collect()
        };
        chats.iter().flat_map(|(_, path, _)| words(path)).collect()
    }
}
