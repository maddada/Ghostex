//! What was made before the folder, and what the minute's pass missed: a slow run over Media Gen's
//! gallery, the Live pages and the chats, newest first. It works a fifth of the time at most,
//! keeps its place, and starts nothing twice. The gallery and the pages are gone over once per
//! start, and again only after one of them was missed.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::chats::{self, Transcript};
use super::keep::{Chat, Keeper};
use super::{media, pages};
use crate::domain::DomainRepository;

/// The run rests this many times as long as it worked.
const REST_PER_WORK: u32 = 4;
const SHORTEST_REST: Duration = Duration::from_millis(20);
const LONGEST_REST: Duration = Duration::from_secs(20);
/// The least rest while others need the processor.
const REST_WHILE_BUSY: Duration = Duration::from_secs(2);
/// Between two looks for chats that closed before the minute's pass had read their last answer.
const LOOK_AGAIN: Duration = Duration::from_secs(10 * 60);
/// Messages read at a time.
const PAGE_ROWS: usize = 100;
/// The newest chat the last whole run began with.
const CHATS_DONE: &str = "chatsReadUpTo";

/// A page or a result did not come in: the line was full, or the disk.
static MISSED: AtomicBool = AtomicBool::new(false);

pub(super) fn note_missed() {
    MISSED.store(true, Ordering::Relaxed);
}

/// How far the run is, for the line under the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Progress {
    pub(super) done: bool,
    /// Results, pages and chats still to look at.
    pub(super) left: usize,
}

pub(super) struct OldFiles {
    next: Instant,
    /// `None` between two runs.
    run: Option<Run>,
    /// Whether a whole run is behind it.
    done: bool,
}

struct Run {
    media: VecDeque<String>,
    pages: VecDeque<String>,
    chats: VecDeque<(String, String)>,
    reading: Option<Reading>,
    /// What [`CHATS_DONE`] becomes at the end.
    up_to: Option<String>,
}

/// A chat being read from its end to where it was read before.
struct Reading {
    chat: Chat,
    transcript: Transcript,
    from: u64,
    before: u64,
    len: u64,
}

impl OldFiles {
    pub(super) fn new(first: Instant) -> Self {
        Self {
            next: first,
            run: None,
            done: false,
        }
    }

    pub(super) fn next_at(&self) -> Instant {
        self.next
    }

    pub(super) fn pause(&mut self, rest: Duration) {
        self.next = Instant::now() + rest;
    }

    /// Leaves out what the run is at.
    pub(super) fn skip(&mut self) {
        if let Some(run) = self.run.as_mut() {
            run.reading = None;
        }
        self.pause(LONGEST_REST);
    }

    pub(super) fn progress(&self) -> Progress {
        Progress {
            done: self.done,
            left: self.run.as_ref().filter(|_| !self.done).map_or(0, |run| {
                run.media.len()
                    + run.pages.len()
                    + run.chats.len()
                    + usize::from(run.reading.is_some())
            }),
        }
    }

    /// One result, one page, or one bit of one chat.
    pub(super) fn step(
        &mut self,
        keeper: Keeper<'_>,
        repository: &DomainRepository<'_>,
        since_ms: i64,
    ) {
        let begun = Instant::now();
        let first = !self.done;
        let run = self
            .run
            .get_or_insert_with(|| Run::begin(keeper, repository, first));
        let more = run.step(keeper, repository, since_ms);
        if more {
            let least = if is_busy() {
                REST_WHILE_BUSY
            } else {
                SHORTEST_REST
            };
            return self.pause((begun.elapsed() * REST_PER_WORK).clamp(least, LONGEST_REST));
        }
        if let Some(up_to) = run.up_to.take() {
            let _ = keeper.index.set_state(CHATS_DONE, &up_to);
        }
        self.run = None;
        self.done = true;
        self.pause(LOOK_AGAIN);
    }
}

impl Run {
    fn begin(keeper: Keeper<'_>, repository: &DomainRepository<'_>, first: bool) -> Self {
        let all = MISSED.swap(false, Ordering::Relaxed) || first;
        let not_here = |look: fn(Keeper<'_>) -> Vec<String>| -> VecDeque<String> {
            if all {
                look(keeper).into()
            } else {
                VecDeque::new()
            }
        };
        let done = keeper.index.state(CHATS_DONE).unwrap_or_default();
        let chats = repository.sessions_changed_since(&done).unwrap_or_default();
        Self {
            media: not_here(media::not_copied),
            pages: not_here(pages::not_taken),
            up_to: chats.first().map(|(_, _, at)| at.clone()),
            chats: chats
                .into_iter()
                .map(|(project_id, session_id, _)| (project_id, session_id))
                .collect(),
            reading: None,
        }
    }

    /// `false` when there is nothing left.
    fn step(
        &mut self,
        keeper: Keeper<'_>,
        repository: &DomainRepository<'_>,
        since_ms: i64,
    ) -> bool {
        if let Some(id) = self.media.pop_front() {
            media::keep(keeper, repository, &id);
        } else if let Some(id) = self.pages.pop_front() {
            pages::keep(keeper, repository, &id);
        } else if let Some(reading) = self.reading.as_mut() {
            if !reading.step(keeper, since_ms) {
                self.reading = None;
            }
        } else if let Some((project_id, session_id)) = self.chats.pop_front() {
            self.reading = repository
                .get_session(&project_id, &session_id)
                .ok()
                .flatten()
                .and_then(|session| Reading::begin(keeper, repository, &session));
        } else {
            return false;
        }
        true
    }
}

impl Reading {
    /// `None` for a chat with nothing new.
    fn begin(
        keeper: Keeper<'_>,
        repository: &DomainRepository<'_>,
        session: &Value,
    ) -> Option<Self> {
        let transcript = chats::transcript_of(session)?;
        let len = std::fs::metadata(&transcript.path).ok()?.len();
        // A shorter file is another one: written anew, or rewound.
        let from = keeper
            .index
            .read_to(&transcript.path)
            .filter(|read_to| *read_to <= len)
            .unwrap_or(0);
        if from == len {
            return None;
        }
        Some(Self {
            chat: chats::chat_of(keeper.paths, repository, session)?,
            transcript,
            from,
            before: len,
            len,
        })
    }

    /// Reads one page. `false` when the chat is read, and only then its place is kept, so a stop
    /// in between begins this one chat again.
    fn step(&mut self, keeper: Keeper<'_>, since_ms: i64) -> bool {
        let page = crate::session_chat_history::read_history(
            self.transcript.agent,
            &self.transcript.path,
            self.before,
            PAGE_ROWS,
            true,
            false,
            &self.chat.project_id,
            &self.chat.session_id,
        );
        let Ok(mut page) = page else {
            return false;
        };
        let next = page
            .get("beforeOffset")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let more = page.get("hasMore").and_then(Value::as_bool) == Some(true);
        let mut rows = match page.get_mut("messages").map(Value::take) {
            Some(Value::Array(rows)) => rows,
            _ => Vec::new(),
        };
        rows.retain(|row| {
            row.get("byteOffset")
                .and_then(Value::as_u64)
                .is_none_or(|offset| offset >= self.from)
        });
        chats::take_in(keeper, self.chat.clone(), &self.transcript, rows, since_ms);
        if more && next < self.before && next > self.from {
            self.before = next;
            return true;
        }
        let _ = keeper.index.set_read_to(&self.transcript.path, self.len);
        false
    }
}

/// Whether more wants to run than this computer has processors.
fn is_busy() -> bool {
    #[cfg(unix)]
    {
        let mut load = [0f64; 1];
        // SAFETY: `load` has room for the one average asked for.
        let read = unsafe { libc::getloadavg(load.as_mut_ptr(), 1) };
        let processors = std::thread::available_parallelism().map_or(4, usize::from);
        read == 1 && load[0] > processors as f64
    }
    #[cfg(not(unix))]
    false
}
