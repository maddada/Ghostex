//! The answers of a transcript that grew since it was indexed, from its added rows alone.
//!
//! CDXC:PromptSearch 2026-12-27 WHY:
//! Every finished turn indexes its chat's answers for Find, and that read the whole transcript again for one new answer. Transcripts are tens of megabytes and only their ends stay in the computer's memory, so on a computer with 40 working agents this was a quarter of everything gxserver read from the disk (240 MB a minute, issue #2587). Claude Code and Codex only add rows to a transcript, so the reading goes on where it ended. Anything else (another file at the path, one that did not grow, other bytes before the place, a chat that got another title or folder, a transcript something else indexed since) reads the whole file again.

use std::{
    collections::{HashSet, VecDeque},
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde_json::Value;

use super::{
    answers::{claude_row, codex_row, TranscriptSource, TurnAccumulator, MAX_LINE_BYTES},
    parse_line, Record,
};
use crate::agent::Agent;

/// Transcripts remembered; past this the one indexed longest ago goes.
const REMEMBERED: usize = 128;
/// Bytes before the reading place that must still be the same.
const SEAM_BYTES: usize = 512;

/// The size and time (ns) under which a transcript is marked as indexed.
pub(crate) type Stamp = (u64, i64);

/// Where the reading of a transcript ended, and what the rows before that place said.
pub(crate) struct ReadSoFar {
    /// What the caller knew of the chat then: rows take their title and folder from it.
    asked: (Agent, String, String, String),
    #[cfg(unix)]
    file: (u64, u64),
    length: u64,
    /// What the store was marked with for these answers. Another mark means something else stored
    /// this transcript since (a full catch-up, which names the chat by what the file says).
    stamp: Stamp,
    /// Where the first row not counted yet starts.
    read_to: u64,
    /// The bytes just before `read_to`.
    seam: Vec<u8>,
    turns: TurnAccumulator,
    /// The session, folder and title the stored answers carry.
    stored_as: (String, String, String),
    /// `favorites::key_for_kind` of every answer whose turn is over.
    pub(crate) stored: HashSet<u64>,
}

/// The answers to store: all of the transcript's, or with `ReadSoFar::stored` the ones since.
pub(crate) struct Answers {
    pub(crate) records: Vec<Record>,
    /// How many of `records` belong to turns that are over.
    over: usize,
    /// The mark the store must still hold for the answers stored before to count.
    pub(crate) stored_under: Option<Stamp>,
    pub(crate) so_far: ReadSoFar,
}

impl Answers {
    /// What to remember once `records` are stored; `key` is a record's key in the store. `None`
    /// when the turn still going on has the same answer as one that is over: they share a row, and
    /// if the turn ends with other words only the whole transcript says what the row was before.
    pub(crate) fn stored(self, key: impl Fn(&Record) -> u64) -> Option<ReadSoFar> {
        let mut so_far = self.so_far;
        let (over, open) = self.records.split_at(self.over);
        so_far.stored.extend(over.iter().map(&key));
        let shared = open
            .iter()
            .any(|answer| so_far.stored.contains(&key(answer)));
        (!shared).then_some(so_far)
    }
}

fn row_reader(agent: Agent) -> Option<fn(&mut TurnAccumulator, &Value)> {
    match agent {
        Agent::Claude => Some(claude_row),
        Agent::Codex => Some(codex_row),
        _ => None,
    }
}

fn asked(source: &TranscriptSource) -> (Agent, String, String, String) {
    (
        source.agent,
        source.session_id.clone(),
        source.project.clone(),
        source.title.clone(),
    )
}

impl ReadSoFar {
    /// Every answer of the transcript. `None` for an agent whose transcripts are read whole each
    /// time, or a file that cannot be read.
    pub(crate) fn whole(source: &TranscriptSource) -> Option<Answers> {
        let row = row_reader(source.agent)?;
        let file = File::open(&source.path).ok()?;
        let metadata = file.metadata().ok()?;
        let mut so_far = Self {
            asked: asked(source),
            #[cfg(unix)]
            file: file_id(&metadata),
            length: metadata.len(),
            stamp: (source.size, source.mtime_ns),
            read_to: 0,
            seam: Vec::new(),
            turns: TurnAccumulator::new(source),
            stored_as: Default::default(),
            stored: HashSet::new(),
        };
        let open_row = so_far.read_rows(file, row);
        Some(so_far.answers(open_row, row))
    }

    /// The answers since the last reading; `None` when the whole transcript has to be read.
    pub(crate) fn added(mut self, source: &TranscriptSource) -> Option<Answers> {
        let row = row_reader(source.agent)?;
        if self.asked != asked(source) || self.turns.timeless {
            return None;
        }
        let mut file = File::open(&source.path).ok()?;
        let metadata = file.metadata().ok()?;
        #[cfg(unix)]
        if file_id(&metadata) != self.file {
            return None;
        }
        if metadata.len() <= self.length {
            return None;
        }
        file.seek(SeekFrom::Start(self.read_to - self.seam.len() as u64))
            .ok()?;
        let mut before = vec![0; self.seam.len()];
        file.read_exact(&mut before).ok()?;
        if before != self.seam {
            return None;
        }
        self.length = metadata.len();
        self.turns.fallback_ts = source.mtime_sec;
        let stamp = std::mem::replace(&mut self.stamp, (source.size, source.mtime_ns));
        let stored_as = std::mem::take(&mut self.stored_as);
        let open_row = self.read_rows(file, row);
        let mut answers = self.answers(open_row, row);
        answers.stored_under = Some(stamp);
        // The answers stored before carry these too.
        (answers.so_far.stored_as == stored_as && !answers.so_far.turns.timeless).then_some(answers)
    }

    /// Counts the rows of `file` from where it stands, and returns the last one when it has no line
    /// end yet.
    fn read_rows(&mut self, file: File, row: fn(&mut TurnAccumulator, &Value)) -> Vec<u8> {
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let mut line = Vec::with_capacity(8 * 1024);
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line).is_err() || line.last() != Some(&b'\n') {
                return line;
            }
            self.read_to += line.len() as u64;
            self.seam
                .extend_from_slice(&line[line.len().saturating_sub(SEAM_BYTES)..]);
            let extra = self.seam.len().saturating_sub(SEAM_BYTES);
            self.seam.drain(..extra);
            read_row(&mut self.turns, &line, row);
        }
    }

    fn answers(mut self, open_row: Vec<u8>, row: fn(&mut TurnAccumulator, &Value)) -> Answers {
        let done = std::mem::take(&mut self.turns.out);
        let over = done.len();
        let mut turns = self.turns.clone();
        turns.out = done;
        read_row(&mut turns, &open_row, row);
        self.stored_as = (
            turns.session_id.clone(),
            turns.project.clone(),
            turns.title.clone(),
        );
        Answers {
            records: turns.finish(),
            over,
            stored_under: None,
            so_far: self,
        }
    }
}

fn read_row(turns: &mut TurnAccumulator, line: &[u8], row: fn(&mut TurnAccumulator, &Value)) {
    if line.is_empty() || line.len() > MAX_LINE_BYTES {
        return;
    }
    if let Some(value) = parse_line(line) {
        row(turns, &value);
    }
}

#[cfg(unix)]
fn file_id(metadata: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (metadata.dev(), metadata.ino())
}

/// The store's file, the transcript and how far it was read.
type Remembered = (PathBuf, PathBuf, ReadSoFar);

fn remembered() -> MutexGuard<'static, VecDeque<Remembered>> {
    static REMEMBERED_FILES: Mutex<VecDeque<Remembered>> = Mutex::new(VecDeque::new());
    REMEMBERED_FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// How far `transcript` was read for `store`. Taken out: whoever stores the answers puts it back.
pub(crate) fn take(store: &Path, transcript: &Path) -> Option<ReadSoFar> {
    let mut all = remembered();
    let at = all
        .iter()
        .position(|(of, path, _)| of == store && path == transcript)?;
    all.remove(at).map(|(_, _, so_far)| so_far)
}

pub(crate) fn remember(store: &Path, transcript: &Path, so_far: Option<ReadSoFar>) {
    let mut all = remembered();
    all.retain(|(of, path, _)| of != store || path != transcript);
    let Some(so_far) = so_far else {
        return;
    };
    if all.len() >= REMEMBERED {
        all.pop_front();
    }
    all.push_back((store.to_path_buf(), transcript.to_path_buf(), so_far));
}
