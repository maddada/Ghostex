//! What the running loops ask of a chat's history file (its newest answer, limits and login errors,
//! the model it records, the size its context last had), kept up to date by reading only the rows the agent added.
//!
//! CDXC:ServerDaemon 2026-12-26 WHY:
//! Six readings (the model and effort, the notice's error, the usage limit, a refused or signed-out login, an open API failure) each read and parsed the last 6 MB of the file again after every new row, because their answers were only kept while the file did not change, and a working agent's file changes every few seconds. With 40 working agents that was a third of everything gxserver read (2,200 MB a minute, 2026-12-26). They now share one pass: a grown file is read from where the last look ended, each row is parsed once and every reading takes its part of it. Each fact keeps the place of its row, so one that has left the last 6 MB no longer counts, as when the whole tail was read. Anything but growth (another file at the path, a shorter one, a new time at the same length, or other bytes before the place) reads the whole tail again.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

use serde_json::Value;

use crate::lru_map::LruMap;
use crate::session_chat::{
    read_exact_at, read_transcript_file_version, read_transcript_file_version_from_file,
    TranscriptFileVersion,
};

/// How much of the file's end counts. Two maximum-sized chat records still leave room for the
/// preceding assistant/turn-context metadata row.
pub(crate) const WINDOW_BYTES: u64 = 6 * 1024 * 1024;
/// Files kept; past this the one asked about longest ago goes.
const KEPT_FILES: usize = 512;
/// Bytes before the reading place that must still be the same for a grown file to be read on from it.
const SEAM_BYTES: usize = 512;
/// Bytes at the start of the file checked on same-size mtime bumps to catch full in-place rewrites.
const HEAD_BYTES: usize = 64;

/// The part of the file that counts: the rows that start after `start`, or all of them from 0.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Window {
    start: u64,
    end: u64,
}

impl Window {
    fn of(length: u64) -> Self {
        Self {
            start: length.saturating_sub(WINDOW_BYTES),
            end: length,
        }
    }

    /// The last `bytes` of it.
    pub(crate) fn last(self, bytes: u64) -> Self {
        Self {
            start: self.start.max(self.end.saturating_sub(bytes)),
            ..self
        }
    }

    pub(crate) fn holds(self, at: u64) -> bool {
        self.start == 0 || at > self.start
    }
}

/// The newest row's value for one fact, with the place its row starts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Newest<T>(Option<(u64, T)>);

impl<T> Default for Newest<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> Newest<T> {
    pub(crate) fn set(&mut self, at: u64, value: T) {
        self.0 = Some((at, value));
    }

    pub(crate) fn clear(&mut self) {
        self.0 = None;
    }

    pub(crate) fn get(&self, window: Window) -> Option<&T> {
        self.0
            .as_ref()
            .filter(|(at, _)| window.holds(*at))
            .map(|(_, value)| value)
    }
}

/// One part per reading, each beside the code that asks for it.
#[derive(Clone, Default)]
pub(crate) struct HistoryFacts {
    pub(crate) notice: crate::session_chat_notice_progress::NoticeFacts,
    pub(crate) selection: crate::session_chat_options::SelectionFacts,
    pub(crate) refusals: crate::accounts::disabled::RefusalFacts,
    pub(crate) login: crate::accounts::login_expired::LoginFacts,
    pub(crate) failure: crate::accounts::api_errors::FailureFacts,
    pub(crate) compaction: crate::coordinators::IdleCompactionFacts,
    pub(crate) size: crate::acp::claude_last_size::SizeFacts,
}

impl HistoryFacts {
    fn line(&mut self, at: u64, line: &[u8]) {
        let Ok(record) = serde_json::from_str::<Value>(&String::from_utf8_lossy(line)) else {
            return;
        };
        self.selection.row(at, &record);
        self.compaction.row(at, &record);
        // A subagent's rows say nothing about the chat itself.
        if record["isSidechain"] == true {
            return;
        }
        self.notice.row(at, &record);
        self.refusals.row(at, &record);
        self.login.row(at, &record);
        self.failure.row(at, &record);
        self.size.row(at, &record);
    }

    fn forget_before(&mut self, window: Window) {
        self.notice.forget_before(window);
        self.failure.forget_before(window);
    }

    /// The facts of `text` read as one whole file.
    #[cfg(test)]
    pub(crate) fn of_text(text: &str) -> (Self, Window) {
        let mut facts = Self::default();
        let mut at = 0;
        for line in text.split('\n') {
            facts.line(at, line.as_bytes());
            at += line.len() as u64 + 1;
        }
        let end = text.len() as u64;
        (facts, Window { start: 0, end })
    }
}

#[derive(Default)]
struct FollowedFile {
    version: Option<TranscriptFileVersion>,
    /// Where the first row not counted yet starts.
    read_to: u64,
    /// Up to `HEAD_BYTES` from byte 0, verified on same-size mtime bumps.
    head: Vec<u8>,
    /// The bytes just before `read_to`.
    seam: Vec<u8>,
    facts: HistoryFacts,
    /// The facts with the file's last row, when that one has no line end yet.
    with_open_row: Option<HistoryFacts>,
}

impl FollowedFile {
    fn catch_up(&mut self, path: &Path) -> std::io::Result<Window> {
        let version = read_transcript_file_version(path)?;
        if self.version.as_ref() == Some(&version) {
            return Ok(Window::of(version.size));
        }
        let mut file = File::open(path)?;
        // Taken from the opened handle before the read, which stops at its length: what lands
        // meanwhile is the next look's.
        let version = read_transcript_file_version_from_file(&file)?;
        let can_continue = self.version.as_ref().is_some_and(|old| {
            version.identity == old.identity
                && version.size >= old.size
                && self.read_to > 0
                && self.read_to <= version.size
                && version.size - self.read_to <= WINDOW_BYTES
        });
        let added = match can_continue {
            true => self.added(&mut file, version.size)?,
            false => None,
        };
        if let Some(bytes) = added.as_ref() {
            if bytes.len() == self.seam.len() && self.with_open_row.is_none() {
                // Same-size mtime bump with identical head + tail seam: zero new bytes to parse.
                let length = version.size;
                let can_keep = read_transcript_file_version_from_file(&file)
                    .ok()
                    .is_some_and(|after| {
                        after.identity == version.identity
                            && (after == version || after.size > version.size)
                    });
                self.version = can_keep.then_some(version);
                return Ok(Window::of(length));
            }
        }
        let (bytes, first) = match added {
            Some(bytes) => (bytes, Some(self.seam.len())),
            None => {
                *self = Self::default();
                let start = Window::of(version.size).start;
                let bytes = read_range(&mut file, start, version.size)?;
                // The first row of a cut tail is only the end of one.
                let first = match start {
                    0 => Some(0),
                    _ => bytes
                        .iter()
                        .position(|byte| *byte == b'\n')
                        .map(|end| end + 1),
                };
                self.read_to = first.map_or(0, |first| start + first as u64);
                (bytes, first)
            }
        };
        let want_head = (version.size as usize).min(HEAD_BYTES);
        if self.head.len() < want_head {
            let mut head = vec![0u8; want_head];
            if read_exact_at(&file, &mut head, 0).is_ok() {
                self.head = head;
            }
        }
        let can_keep = read_transcript_file_version_from_file(&file)
            .ok()
            .is_some_and(|after| {
                after.identity == version.identity
                    && (after == version || after.size > version.size)
            });
        // Closed before the rows are parsed, so nobody who replaces the file waits for that.
        drop(file);
        // Without a first row, one row is longer than the window: `read_to` stays 0, so the next
        // look starts over.
        if let Some(first) = first {
            self.count(&bytes, first);
        }
        let window = Window::of(version.size);
        self.facts.forget_before(window);
        self.version = can_keep.then_some(version);
        Ok(window)
    }

    /// What was added, after the seam; `None` when the file is not the one read before with rows
    /// added (or unchanged bytes on a same-size mtime bump).
    fn added(&self, file: &mut File, length: u64) -> std::io::Result<Option<Vec<u8>>> {
        if !self.head.is_empty() {
            let mut head = vec![0u8; self.head.len()];
            if read_exact_at(file, &mut head, 0).is_err() || head != self.head {
                return Ok(None);
            }
        }
        let bytes = read_range(file, self.read_to - self.seam.len() as u64, length)?;
        Ok(bytes.starts_with(&self.seam).then_some(bytes))
    }

    /// Counts the rows of `bytes` from `first`, which lies at `read_to` in the file.
    fn count(&mut self, bytes: &[u8], first: usize) {
        let mut from = first;
        while let Some(length) = bytes[from..].iter().position(|byte| *byte == b'\n') {
            self.facts.line(self.read_to, &bytes[from..from + length]);
            from += length + 1;
            self.read_to += length as u64 + 1;
        }
        self.seam = bytes[from.saturating_sub(SEAM_BYTES)..from].to_vec();
        self.with_open_row = (from < bytes.len()).then(|| {
            let mut facts = self.facts.clone();
            facts.line(self.read_to, &bytes[from..]);
            facts
        });
    }
}

fn read_range(file: &mut File, from: u64, to: u64) -> std::io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::with_capacity((to - from) as usize);
    file.take(to - from).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// BLOCKING (a `stat`, and a read of the rows added since the last look). `read` over what the last
/// 6 MB of the history file at `path` say, or `None` when the file cannot be read.
pub(crate) fn history_facts<R>(
    path: &Path,
    read: impl FnOnce(&HistoryFacts, Window) -> R,
) -> Option<R> {
    static FILES: LazyLock<Mutex<LruMap<PathBuf, Arc<Mutex<FollowedFile>>>>> =
        LazyLock::new(|| Mutex::new(LruMap::new(KEPT_FILES)));
    let file = {
        let mut files = FILES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match files.get(path) {
            Some(file) => file.clone(),
            None => {
                let file = Arc::<Mutex<FollowedFile>>::default();
                files.insert(path.to_path_buf(), file.clone());
                file
            }
        }
    };
    let mut followed = file.lock().unwrap_or_else(|poisoned| {
        // A panic halfway left some rows counted: start over.
        file.clear_poison();
        let mut followed = poisoned.into_inner();
        *followed = FollowedFile::default();
        followed
    });
    let window = followed.catch_up(path).ok()?;
    let facts = followed.with_open_row.as_ref().unwrap_or(&followed.facts);
    Some(read(facts, window))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{Duration, UNIX_EPOCH};

    fn size_line(tokens: u64) -> String {
        format!(
            "{{\"type\":\"assistant\",\"timestamp\":\"2026-12-28T10:00:00.000Z\",\"message\":{{\"role\":\"assistant\",\"model\":\"claude-opus-4-6\",\"usage\":{{\"input_tokens\":{tokens},\"cache_read_input_tokens\":0,\"cache_creation_input_tokens\":0}}}}}}\n"
        )
    }

    fn bump_mtime(path: &Path, secs: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn history_facts_handles_same_size_mtime_bump_rewrite_swap_and_shrink() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("facts.jsonl");
        let line1 = size_line(11_111);
        std::fs::write(&path, &line1).unwrap();
        bump_mtime(&path, 1_798_420_000);

        let read_size = |p: &Path| crate::acp::claude_last_size::last_size(p);
        assert_eq!(read_size(&path), Some(11_111));

        // Same-size mtime bump with identical bytes preserves facts cleanly.
        bump_mtime(&path, 1_798_420_010);
        assert_eq!(read_size(&path), Some(11_111));

        // Append updates size incrementally.
        let line2 = size_line(22_222);
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(line2.as_bytes()).unwrap();
        }
        bump_mtime(&path, 1_798_420_020);
        assert_eq!(read_size(&path), Some(22_222));

        // Shrink/rewind returns to 11_111.
        std::fs::write(&path, &line1).unwrap();
        bump_mtime(&path, 1_798_420_030);
        assert_eq!(read_size(&path), Some(11_111));

        // Same-size in-place rewrite detected by head+tail seam.
        let rewritten = size_line(33_333);
        assert_eq!(rewritten.len(), line1.len());
        std::fs::write(&path, &rewritten).unwrap();
        bump_mtime(&path, 1_798_420_040);
        assert_eq!(read_size(&path), Some(33_333));

        // Atomic swap (inode replacement) with equal size & mtime.
        let swapped = size_line(44_444);
        assert_eq!(swapped.len(), rewritten.len());
        let tmp = dir.path().join("facts-swap.tmp");
        std::fs::write(&tmp, &swapped).unwrap();
        bump_mtime(&tmp, 1_798_420_040);
        std::fs::rename(&tmp, &path).unwrap();
        assert_eq!(read_size(&path), Some(44_444));
    }
}
