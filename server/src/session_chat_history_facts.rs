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
    time::SystemTime,
};

use serde_json::Value;

use crate::lru_map::LruMap;

/// How much of the file's end counts. Two maximum-sized chat records still leave room for the
/// preceding assistant/turn-context metadata row.
pub(crate) const WINDOW_BYTES: u64 = 6 * 1024 * 1024;
/// Files kept; past this the one asked about longest ago goes.
const KEPT_FILES: usize = 512;
/// Bytes before the reading place that must still be the same for a grown file to be read on from it.
const SEAM_BYTES: usize = 512;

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

/// One version of a file: its size and time, and on Unix the file itself, so a file put in its
/// place is read afresh.
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    length: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    file: (u64, u64),
}

impl Stamp {
    fn of(metadata: &std::fs::Metadata) -> Self {
        Self {
            length: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            file: {
                use std::os::unix::fs::MetadataExt;
                (metadata.dev(), metadata.ino())
            },
        }
    }

    fn grew_from(&self, old: &Self) -> bool {
        #[cfg(unix)]
        if self.file != old.file {
            return false;
        }
        self.length > old.length
    }
}

#[derive(Default)]
struct FollowedFile {
    stamp: Option<Stamp>,
    /// Where the first row not counted yet starts.
    read_to: u64,
    /// The bytes just before `read_to`.
    seam: Vec<u8>,
    facts: HistoryFacts,
    /// The facts with the file's last row, when that one has no line end yet.
    with_open_row: Option<HistoryFacts>,
}

impl FollowedFile {
    fn catch_up(&mut self, path: &Path) -> std::io::Result<Window> {
        let stamp = Stamp::of(&std::fs::metadata(path)?);
        if self.stamp.as_ref() == Some(&stamp) {
            return Ok(Window::of(stamp.length));
        }
        let mut file = File::open(path)?;
        // Taken before the read, which stops at its length: what lands meanwhile is the next look's.
        let stamp = Stamp::of(&file.metadata()?);
        let grew = self.stamp.take().is_some_and(|old| {
            stamp.grew_from(&old) && stamp.length - self.read_to <= WINDOW_BYTES
        });
        let added = match grew {
            true => self.added(&mut file, stamp.length)?,
            false => None,
        };
        let (bytes, first) = match added {
            Some(bytes) => (bytes, Some(self.seam.len())),
            None => {
                *self = Self::default();
                let start = Window::of(stamp.length).start;
                let bytes = read_range(&mut file, start, stamp.length)?;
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
        // Closed before the rows are parsed, so nobody who replaces the file waits for that.
        drop(file);
        // Without a first row, one row is longer than the window: `read_to` stays 0, so the next
        // look starts over.
        if let Some(first) = first {
            self.count(&bytes, first);
        }
        let window = Window::of(stamp.length);
        self.facts.forget_before(window);
        self.stamp = Some(stamp);
        Ok(window)
    }

    /// What was added, after the seam; `None` when the file is not the one read before with rows
    /// added.
    fn added(&self, file: &mut File, length: u64) -> std::io::Result<Option<Vec<u8>>> {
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
