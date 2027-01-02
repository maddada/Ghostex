//! The indexer: one low-priority thread that keeps the chat search index up to date with every
//! agent session's transcript, reading only the bytes each file grew by.
//!
//! Every [`HOT_INTERVAL`] it checks the transcripts of running sessions and of sessions whose row
//! changed; every [`FULL_INTERVAL`] it checks every session's transcript (one `stat` each when
//! nothing changed) and forgets sessions that were deleted. The first full pass is the backfill,
//! newest sessions first, so recent chats are searchable within seconds of the start.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use ghostex_gx_chat_core::protocol::ChatRole;
use ghostex_gx_chat_core::transcript::message_numbers::{is_own_prompt, shown_text};
use ghostex_gx_chat_core::transcript::noise::is_hidden_message;
use ghostex_gx_chat_core::transcript::prose::prose_markdown;
use rusqlite::{params, Connection};
use serde_json::Value;

use super::pass::Pass;
use super::rebuild;
use super::session_rows::{listed_sessions, SessionRow};
use super::store::{self, IndexedWords, NewMessage, TranscriptRow};
use crate::domain::DomainRepository;
use crate::presentation::DbFileStamp;
use crate::server::{read_runtime_text, AppState};
use crate::session_chat::{
    boundary_fingerprint, read_incremental_transcript_messages, read_transcript_file_version,
    resolve_session_chat_transcript_agent, resolve_session_chat_transcript_path,
    session_chat_line_decoder, SessionChatBlock, SessionChatIncrementalState, SessionChatMessage,
    SessionChatTranscriptAgent,
};
use crate::session_chat_follower::session_chat_agent_for_session;
use crate::storage::open_gxserver_database;

const HOT_INTERVAL: Duration = Duration::from_secs(2);
const FULL_INTERVAL: Duration = Duration::from_secs(60);
const MAX_IDLE_FULL_INTERVAL: Duration = Duration::from_secs(300);
const COLD_FALLBACK: Duration = Duration::from_secs(45);
const MAX_IDLE_COLD_FALLBACK: Duration = Duration::from_secs(300);
/// Maximum time a cached missing-transcript entry suppresses re-statting before revalidating even
/// when its parent directory's mtime appears unchanged (guards coarse filesystem mtime granularity).
const MISSING_RECHECK_INTERVAL: Duration = Duration::from_secs(60);
const SHUTDOWN_POLL_SLICE: Duration = Duration::from_secs(5);
const READER_IDLE_TTL: Duration = Duration::from_secs(60);
const MAX_OPEN_READERS: usize = 32;
/// A reply longer than this is indexed by its start only: long code dumps make the index large and
/// are rarely what someone searches for.
const MAX_MESSAGE_BYTES: usize = 32 * 1024;
/// Messages written per transaction.
const COMMIT_EVERY: usize = 400;
/// Session rows resolved per index commit (`Indexer::resolve_changed`).
const RESOLVE_COMMIT_EVERY: usize = 200;
/// Pauses that keep the backfill gentle on a busy computer, on top of the thread's background
/// priority: after every commit, and after each transcript of a full pass as long as reading it
/// took (at most [`MAX_FILE_PAUSE`]), so the backfill uses at most about half of one core.
const BATCH_PAUSE: Duration = Duration::from_millis(20);
const MAX_FILE_PAUSE: Duration = Duration::from_millis(500);
/// A message this much older than the newest one in the index was added out of order.
const LATE_AFTER_MS: i64 = 24 * 60 * 60 * 1_000;

/// What the index knows about a session row, so an unchanged row is never read again.
pub(super) struct KnownSession {
    pub(super) updated_at: String,
    pub(super) transcript: Option<(i64, PathBuf, SessionChatTranscriptAgent)>,
}

/// Change-detection stamp for `state.db`'s agent session list: when unchanged, sweeps skip
/// opening `state.db`, scanning/JSON-filtering `sessions`, resolving rows, and pruning deletions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SessionRowsStamp {
    db_path: String,
    db_stamp: DbFileStamp,
    sessions_write_gen: u64,
    outside_chats: bool,
}

/// Cached progress for one transcript id so unchanged `catch_up` checks avoid querying
/// `chat-search.sqlite3` or formatting identity strings on Unix.
pub(super) struct CachedTranscript {
    row: TranscriptRow,
    #[cfg(unix)]
    unix_dev_ino: Option<(u64, u64)>,
}

impl CachedTranscript {
    fn from_row(row: TranscriptRow) -> Self {
        #[cfg(unix)]
        let unix_dev_ino = parse_unix_dev_ino(&row.identity);
        Self {
            row,
            #[cfg(unix)]
            unix_dev_ino,
        }
    }

    #[cfg(unix)]
    fn matches_unix_metadata(&self, metadata: &std::fs::Metadata) -> bool {
        use std::os::unix::fs::MetadataExt;
        let mtime_ms = (i128::from(metadata.mtime()) * 1_000
            + i128::from(metadata.mtime_nsec()) / 1_000_000) as i64;
        self.unix_dev_ino == Some((metadata.dev(), metadata.ino()))
            && self.row.size == metadata.len()
            && self.row.mtime_ms == mtime_ms
    }
}

#[cfg(unix)]
fn parse_unix_dev_ino(identity: &str) -> Option<(u64, u64)> {
    let (dev, ino) = identity.split_once(':')?;
    Some((dev.parse().ok()?, ino.parse().ok()?))
}

fn dir_mtime(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).ok()?.modified().ok()
}

/// Cached miss for a transcript path that returned `NotFound`: `parent_mtime` is always sampled
/// strictly *before* confirming absence so a concurrent creation cannot be cached as a miss, and
/// `checked_at` bounds how long equal timestamps can suppress revalidation.
struct MissingTranscript {
    parent: PathBuf,
    parent_mtime: Option<SystemTime>,
    checked_at: Instant,
}

#[derive(Clone, Copy, Default)]
struct SweepOutcome {
    rows_changed: bool,
    indexed_any: bool,
    /// `true` only when the sweep ran its transcript pass to completion (not aborted by DB error
    /// or shutdown), so `note_full_sweep` never reports an unread index as ready.
    completed: bool,
}

pub(super) struct Indexer {
    state: Arc<AppState>,
    pub(super) db: Connection,
    /// Known sessions indexed by `project_id -> session_id` so lookups borrow `&str` without cloning.
    pub(super) sessions: HashMap<String, HashMap<String, KnownSession>>,
    /// Cached `transcripts` table rows by transcript id (sole writer is this thread).
    pub(super) transcripts: HashMap<i64, CachedTranscript>,
    /// Last `state.db` session list stamp and rows, avoiding full `sessions` scans while unchanged.
    pub(super) rows_stamp: Option<SessionRowsStamp>,
    rows_checked_at: Option<Instant>,
    cached_rows: Vec<SessionRow>,
    /// Indices into `cached_rows` whose `live` flag is true (running or sleeping/Native chats).
    live_indices: Vec<usize>,
    /// Whether `cached_rows` changed since the last full sweep pruned deleted sessions.
    rows_dirty_for_full: bool,
    /// Transcripts whose file was missing (`NotFound`), paired with their parent directory, its
    /// pre-check mtime, and check instant so sweeps skip redundant stats without missing creations.
    missing_transcripts: HashMap<i64, MissingTranscript>,
    /// Open readers of recently active transcripts, keyed by transcript id with last-used instant
    /// so idle readers are evicted instead of accumulating indefinitely.
    pub(super) readers: HashMap<i64, (SessionChatIncrementalState, Instant)>,
    /// Transcripts whose stored read position was checked against the file this run.
    pub(super) verified: HashSet<i64>,
    /// Set while several chats are read in one transaction (pass.rs).
    pub(super) pass: Option<Pass>,
    last_full: Option<Instant>,
    /// The time of the newest message in the index: ones a day older than it that arrive now are
    /// out of order (store.rs `create`).
    pub(super) newest_at: i64,
    /// Numbering the rows again failed (a full disk, a locked file): not tried again this run.
    renumber_failed: bool,
    words: IndexedWords,
    stop: Stop,
}

/// Whether gxserver is shutting down.
struct Stop {
    shutdown: tokio::sync::broadcast::Receiver<()>,
    /// Latched once a shutdown signal is observed so subsequent checkpoints never miss an already
    /// consumed broadcast message while `AppState` still holds the sender.
    stopped: bool,
}

impl Stop {
    fn requested(&mut self) -> bool {
        if !self.stopped
            && !matches!(
                self.shutdown.try_recv(),
                Err(tokio::sync::broadcast::error::TryRecvError::Empty)
            )
        {
            self.stopped = true;
        }
        self.stopped
    }
}

/// `db`, or the index built again from it when it [`store::needs_rebuild`].
fn rebuilt_if_needed(
    state: &AppState,
    db: Connection,
    stop: &mut Stop,
) -> rusqlite::Result<Connection> {
    let file = store::database_file(&state.paths);
    rebuild::remove_unfinished(&file);
    if !store::needs_rebuild(&db) {
        return Ok(db);
    }
    let started = Instant::now();
    if !rebuild::build(&file, &db, &mut || stop.requested())? {
        return Ok(db);
    }
    let _ = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    drop(db);
    let swapped = super::while_no_search_reads(state, || rebuild::swap(&file));
    if let Err(error) = swapped {
        rebuild::remove_unfinished(&file);
        eprintln!("[chat-search] the new index could not take its place: {error}");
    } else {
        eprintln!("[chat-search] index rebuilt in {:?}", started.elapsed());
    }
    store::open(&file)
}

impl Indexer {
    pub(super) fn new(state: Arc<AppState>) -> rusqlite::Result<Self> {
        lower_thread_priority();
        let mut stop = Stop {
            shutdown: state.shutdown_tx.subscribe(),
            stopped: false,
        };
        let file = store::database_file(&state.paths);
        let db = store::open(&file)?;
        let already_current_schema =
            store::version(&db).is_ok_and(|version| version == store::SCHEMA_VERSION);
        let mut renumber_failed = false;
        let db = match rebuilt_if_needed(&state, db, &mut stop) {
            Err(rusqlite::Error::SqliteFailure(error, _))
                if matches!(
                    error.code,
                    rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
                ) =>
            {
                // Nothing to rebuild from: every chat is read again.
                super::while_no_search_reads(&state, || store::remove(&file));
                store::open(&file)?
            }
            Err(error) if already_current_schema => {
                // Full disk or transient I/O error during an optional compaction/renumber rebuild:
                // keep serving and indexing on the healthy existing v3 DB instead of killing the
                // indexer thread.
                eprintln!("[chat-search] skipping rebuild on existing index: {error}");
                rebuild::remove_unfinished(&file);
                renumber_failed = true;
                store::open(&file)?
            }
            opened => opened?,
        };
        store::reclaim_and_optimize(&db);
        let mut sessions: HashMap<String, HashMap<String, KnownSession>> = HashMap::new();
        {
            let mut statement = db.prepare(
                "SELECT s.projectId, s.sessionId, s.updatedAt, s.transcriptId, t.path, t.agent
                 FROM sessions s LEFT JOIN transcripts t ON t.id = s.transcriptId",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            })?;
            for row in rows.flatten() {
                let (project_id, session_id, updated_at, id, path, agent) = row;
                let transcript = match (id, path, agent) {
                    (Some(id), Some(path), Some(agent)) => {
                        resolve_session_chat_transcript_agent(Some(&agent))
                            .map(|agent| (id, PathBuf::from(path), agent))
                    }
                    _ => None,
                };
                sessions.entry(project_id).or_default().insert(
                    session_id,
                    KnownSession {
                        updated_at,
                        transcript,
                    },
                );
            }
        }
        let transcripts = store::load_all_transcripts(&db)?
            .into_iter()
            .map(|(id, row)| (id, CachedTranscript::from_row(row)))
            .collect();
        Ok(Self {
            newest_at: store::newest_message_at(&db)?,
            renumber_failed,
            words: IndexedWords::default(),
            db,
            sessions,
            transcripts,
            rows_stamp: None,
            rows_checked_at: None,
            cached_rows: Vec::new(),
            live_indices: Vec::new(),
            rows_dirty_for_full: true,
            missing_transcripts: HashMap::new(),
            readers: HashMap::new(),
            verified: HashSet::new(),
            pass: None,
            last_full: None,
            stop,
            state,
        })
    }

    /// Runs until gxserver shuts down. Driven by dirty notifications with adaptive idle backoff
    /// so an idle server does not repeatedly query SQLite or scan historical transcripts.
    pub(super) fn run(mut self) {
        let mut seen_gen = super::dirty_generation();
        let mut last_sweep = Instant::now();
        let mut cold_interval = COLD_FALLBACK;
        let mut full_interval = FULL_INTERVAL;
        let mut first_run = true;
        while !self.shutting_down() {
            let full = self
                .last_full
                .is_none_or(|last| last.elapsed() >= full_interval);
            let current_gen = super::dirty_generation();
            let dirty = first_run || current_gen != seen_gen;
            let cold_due = last_sweep.elapsed() >= cold_interval;
            if full || dirty || cold_due {
                let was_first = first_run;
                first_run = false;
                seen_gen = current_gen;
                let started = Instant::now();
                let outcome = self.sweep(full);
                self.evict_idle_readers();
                last_sweep = Instant::now();
                if full && outcome.completed {
                    self.last_full = Some(started);
                    super::note_full_sweep(started.elapsed());
                    if !self.renumber_failed && store::needs_rebuild(&self.db) && !self.renumber() {
                        return;
                    }
                }
                if outcome.rows_changed || outcome.indexed_any {
                    cold_interval = COLD_FALLBACK;
                    full_interval = FULL_INTERVAL;
                } else if dirty && !was_first {
                    cold_interval = COLD_FALLBACK;
                    full_interval = FULL_INTERVAL;
                } else if outcome.completed && !was_first {
                    if cold_due && !full {
                        cold_interval = (cold_interval * 2).min(MAX_IDLE_COLD_FALLBACK);
                    }
                    if full {
                        full_interval = (full_interval * 2).min(MAX_IDLE_FULL_INTERVAL);
                    }
                }
                // Brief coalesce pause after a dirty sweep (or aborted scan) so bursts batch and
                // transient DB errors never spin in a tight loop.
                if (dirty || !outcome.completed) && !self.shutting_down() {
                    std::thread::sleep(HOT_INTERVAL);
                }
                continue;
            }
            let remaining_cold = cold_interval.saturating_sub(last_sweep.elapsed());
            let remaining_full = self
                .last_full
                .map(|last| full_interval.saturating_sub(last.elapsed()))
                .unwrap_or(Duration::ZERO);
            let wait = remaining_cold.min(remaining_full).min(SHUTDOWN_POLL_SLICE);
            if !wait.is_zero() {
                super::wait_dirty(seen_gen, wait);
            }
        }
    }

    fn evict_idle_readers(&mut self) {
        let now = Instant::now();
        self.readers.retain(|_, (_, last_used)| {
            now.saturating_duration_since(*last_used) < READER_IDLE_TTL
        });
        while self.readers.len() > MAX_OPEN_READERS {
            let Some(oldest_id) = self
                .readers
                .iter()
                .min_by_key(|(_, (_, last_used))| *last_used)
                .map(|(id, _)| *id)
            else {
                break;
            };
            self.readers.remove(&oldest_id);
        }
    }

    fn shutting_down(&mut self) -> bool {
        self.stop.requested()
    }

    /// Numbers the rows by time again after many old messages were added (store.rs `create`).
    /// `false` when the index cannot be opened any more.
    fn renumber(&mut self) -> bool {
        let Ok(placeholder) = Connection::open_in_memory() else {
            return true;
        };
        let db = std::mem::replace(&mut self.db, placeholder);
        let file = store::database_file(&self.state.paths);
        match rebuilt_if_needed(&self.state, db, &mut self.stop).or_else(|_| store::open(&file)) {
            Ok(db) => {
                self.db = db;
                self.renumber_failed = store::needs_rebuild(&self.db);
            }
            Err(error) => {
                eprintln!("[chat-search] index unavailable: {error}");
                return false;
            }
        }
        true
    }

    fn current_rows_stamp(&self) -> SessionRowsStamp {
        let db_path = self
            .state
            .paths
            .state_db_file
            .to_string_lossy()
            .into_owned();
        let db_stamp = DbFileStamp::read(&db_path);
        let sessions_write_gen = crate::domain::sessions_write_generation();
        let outside_chats = crate::agent_data_access::outside_chats_allowed(&self.state.paths);
        SessionRowsStamp {
            db_path,
            db_stamp,
            sessions_write_gen,
            outside_chats,
        }
    }

    fn known_session(&self, project_id: &str, session_id: &str) -> Option<&KnownSession> {
        self.sessions
            .get(project_id)
            .and_then(|by_session| by_session.get(session_id))
    }

    fn sweep(&mut self, full: bool) -> SweepOutcome {
        let stamp = self.current_rows_stamp();
        let mut outcome = SweepOutcome::default();
        // Frequent dirty hints follow transcript appends. A WAL write to unrelated
        // tables must not force a registry scan on each one. Still recheck outside
        // writers during periodic sweeps, including the cold fallback.
        let unchanged = self.rows_stamp.as_ref().is_some_and(|old| {
            old == &stamp
                || (!full
                    && old.db_path == stamp.db_path
                    && old.outside_chats == stamp.outside_chats
                    && old.sessions_write_gen == stamp.sessions_write_gen
                    && self
                        .rows_checked_at
                        .is_some_and(|at| at.elapsed() < COLD_FALLBACK))
        });
        let changed_indices: Vec<usize> = if unchanged {
            if full && self.rows_dirty_for_full && self.forget_deleted_from_cached() {
                self.rows_dirty_for_full = false;
            }
            Vec::new()
        } else {
            let Ok(domain) = open_gxserver_database(&self.state.paths) else {
                return outcome;
            };
            let Some(rows) = listed_sessions(&domain, stamp.outside_chats) else {
                return outcome;
            };
            let rows_differ = self.cached_rows != rows;
            if rows_differ {
                let live_indices: Vec<usize> = rows
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, row)| row.live.then_some(idx))
                    .collect();
                self.cached_rows = rows;
                self.live_indices = live_indices;
                self.rows_dirty_for_full = true;
                outcome.rows_changed = true;
            }
            if full && self.rows_dirty_for_full && self.forget_deleted_from_cached() {
                self.rows_dirty_for_full = false;
            }
            let Some(changed) = self.resolve_changed_cached(&domain) else {
                return outcome;
            };
            if !changed.is_empty() {
                outcome.rows_changed = true;
            }
            self.rows_stamp = Some(stamp);
            self.rows_checked_at = Some(Instant::now());
            changed
        };

        let mut done: HashSet<i64> = HashSet::new();

        if !full {
            // Non-full sweep: visit only changed rows and live (running/sleeping) rows rather than
            // iterating thousands of unchanged closed sessions.
            let candidate_count = changed_indices.len() + self.live_indices.len();
            let mut visited: Vec<usize> = Vec::with_capacity(candidate_count);
            visited.extend(changed_indices);
            visited.extend(self.live_indices.iter().copied());
            let mut chats = Vec::with_capacity(visited.len());
            for idx in visited {
                let Some(transcript) = self.cached_rows.get(idx).and_then(|row| {
                    self.known_session(&row.project_id, &row.session_id)
                        .and_then(|known| known.transcript.clone())
                }) else {
                    continue;
                };
                if done.insert(transcript.0) {
                    chats.push(transcript);
                }
            }
            outcome.indexed_any = self.catch_up_together(chats);
            outcome.completed = true;
            return outcome;
        }

        // Full sweep: newest first (the domain list is ordered by updatedAt), so recent chats are
        // searchable first during the backfill.
        let total = self.cached_rows.len();
        let mut last_live = Instant::now();
        for position in 0..total {
            if position % 50 == 0 {
                super::note_progress(position, total);
            }
            if last_live.elapsed() >= HOT_INTERVAL {
                // A backfill takes minutes: the running chats stay current meanwhile.
                if self.shutting_down() {
                    return outcome;
                }
                if self.catch_up_live() {
                    outcome.indexed_any = true;
                }
                last_live = Instant::now();
            }
            let Some((id, path, agent)) = self.cached_rows.get(position).and_then(|row| {
                self.known_session(&row.project_id, &row.session_id)
                    .and_then(|known| known.transcript.clone())
            }) else {
                continue;
            };
            if !done.insert(id) {
                continue;
            }
            let started = Instant::now();
            if self.catch_up(id, &path, agent) {
                outcome.indexed_any = true;
                std::thread::sleep(started.elapsed().min(MAX_FILE_PAUSE));
            }
        }
        super::note_progress(total, total);
        outcome.completed = true;
        outcome
    }

    /// Reads what the live sessions' transcripts gained.
    fn catch_up_live(&mut self) -> bool {
        let chats = self
            .live_indices
            .iter()
            .filter_map(|&idx| {
                let row = self.cached_rows.get(idx)?;
                self.known_session(&row.project_id, &row.session_id)?
                    .transcript
                    .clone()
            })
            .collect();
        self.catch_up_together(chats)
    }

    /// Resolves every row in `self.cached_rows` that is new or changed since the last sweep and
    /// returns their indices for the sweep to read. Stages session/transcript cache updates until
    /// each SQLite batch transaction commits, and returns `None` on shutdown or any read/write/commit
    /// failure so uncommitted transcript IDs are never published and the sweep retries without
    /// accepting the rows stamp.
    fn resolve_changed_cached(&mut self, domain: &Connection) -> Option<Vec<usize>> {
        let changed: Vec<usize> = self
            .cached_rows
            .iter()
            .enumerate()
            .filter_map(|(idx, row)| {
                self.known_session(&row.project_id, &row.session_id)
                    .is_none_or(|known| known.updated_at != row.updated_at)
                    .then_some(idx)
            })
            .collect();
        if changed.is_empty() {
            return Some(changed);
        }
        let server_id = self.state.metadata.server_id.clone();
        let mut resolved = Vec::with_capacity(changed.len());
        for batch in changed.chunks(RESOLVE_COMMIT_EVERY) {
            if self.shutting_down() {
                return None;
            }
            let mut staged_sessions: Vec<(usize, String, String, KnownSession)> =
                Vec::with_capacity(batch.len());
            let mut staged_transcripts: Vec<(i64, CachedTranscript)> = Vec::new();
            let mut staged_transcript_ids: HashSet<i64> = HashSet::new();
            {
                let Ok(tx) = self.db.unchecked_transaction() else {
                    return None;
                };
                for &idx in batch {
                    let row = &self.cached_rows[idx];
                    let project_id = row.project_id.clone();
                    let session_id = row.session_id.clone();
                    let updated_at = row.updated_at.clone();
                    let session = DomainRepository::new(domain, server_id.as_str())
                        .get_session(&project_id, &session_id)
                        .ok()?;
                    let transcript = match session.as_ref().and_then(transcript_of) {
                        Some((path, agent)) => {
                            let id = store::insert_transcript(
                                &tx,
                                &path.to_string_lossy(),
                                agent_label(agent),
                            )
                            .ok()?;
                            if !self.transcripts.contains_key(&id)
                                && staged_transcript_ids.insert(id)
                            {
                                let loaded = store::transcript_by_id(&tx, id).ok()?;
                                if let Some(transcript_row) = loaded {
                                    staged_transcripts
                                        .push((id, CachedTranscript::from_row(transcript_row)));
                                }
                            }
                            Some((id, path, agent))
                        }
                        None => None,
                    };
                    tx.prepare_cached(
                        "INSERT INTO sessions (projectId, sessionId, updatedAt, transcriptId)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(projectId, sessionId) DO UPDATE
                           SET updatedAt = excluded.updatedAt, transcriptId = excluded.transcriptId",
                    )
                    .and_then(|mut stmt| {
                        stmt.execute(params![
                            &project_id,
                            &session_id,
                            &updated_at,
                            transcript.as_ref().map(|(id, _, _)| *id)
                        ])
                    })
                    .ok()?;
                    staged_sessions.push((
                        idx,
                        project_id,
                        session_id,
                        KnownSession {
                            updated_at,
                            transcript,
                        },
                    ));
                }
                if tx.commit().is_err() {
                    return None;
                }
            }
            for (id, cached) in staged_transcripts {
                self.transcripts.entry(id).or_insert(cached);
            }
            for (idx, project_id, session_id, known) in staged_sessions {
                self.sessions
                    .entry(project_id)
                    .or_default()
                    .insert(session_id, known);
                resolved.push(idx);
            }
        }
        Some(resolved)
    }

    /// Drops sessions that are gone from gxserver, and the transcripts only they read.
    /// Returns `true` only when every DELETE, orphan cleanup, and COMMIT succeeds; in-memory
    /// caches are updated strictly after COMMIT so failed attempts retry cleanly.
    fn forget_deleted_from_cached(&mut self) -> bool {
        let seen: HashSet<(&str, &str)> = self
            .cached_rows
            .iter()
            .map(|row| (row.project_id.as_str(), row.session_id.as_str()))
            .collect();
        let mut gone: Vec<(String, String)> = Vec::new();
        for (project_id, by_session) in &self.sessions {
            for session_id in by_session.keys() {
                if !seen.contains(&(project_id.as_str(), session_id.as_str())) {
                    gone.push((project_id.clone(), session_id.clone()));
                }
            }
        }
        if gone.is_empty() {
            return true;
        }
        {
            let Ok(tx) = self.db.unchecked_transaction() else {
                return false;
            };
            for (project_id, session_id) in &gone {
                if tx
                    .execute(
                        "DELETE FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
                        params![project_id, session_id],
                    )
                    .is_err()
                {
                    return false;
                }
            }
            if store::drop_orphans(&tx).is_err() {
                return false;
            }
            if tx.commit().is_err() {
                return false;
            }
        }
        store::reclaim_and_optimize(&self.db);
        for (project_id, session_id) in &gone {
            if let Some(by_session) = self.sessions.get_mut(project_id) {
                by_session.remove(session_id);
                if by_session.is_empty() {
                    self.sessions.remove(project_id);
                }
            }
        }
        let live: HashSet<i64> = self
            .sessions
            .values()
            .flat_map(|by_session| by_session.values())
            .filter_map(|known| known.transcript.as_ref().map(|(id, _, _)| *id))
            .collect();
        self.readers.retain(|id, _| live.contains(id));
        self.transcripts.retain(|id, _| live.contains(id));
        self.verified.retain(|id| live.contains(id));
        self.missing_transcripts.retain(|id, _| live.contains(id));
        true
    }

    fn ensure_cached_transcript(&mut self, id: i64) -> Option<&CachedTranscript> {
        if !self.transcripts.contains_key(&id) {
            let row = store::transcript_by_id(&self.db, id).ok().flatten()?;
            self.transcripts.insert(id, CachedTranscript::from_row(row));
        }
        self.transcripts.get(&id)
    }

    /// Records a missing transcript only after sampling its parent directory mtime *before*
    /// confirming absence via `symlink_metadata`, eliminating the TOCTOU window where a file
    /// created between `NotFound` and the directory stat would be cached under the post-creation
    /// directory mtime.
    fn record_missing_transcript(&mut self, id: i64, path: &Path) {
        let Some(parent) = path.parent() else {
            return;
        };
        let parent_mtime = dir_mtime(parent);
        if std::fs::symlink_metadata(path)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            self.missing_transcripts.insert(
                id,
                MissingTranscript {
                    parent: parent.to_path_buf(),
                    parent_mtime,
                    checked_at: Instant::now(),
                },
            );
        }
    }

    /// Indexes what `path` gained since the last read. Returns whether it read anything.
    pub(super) fn catch_up(
        &mut self,
        id: i64,
        path: &Path,
        agent: SessionChatTranscriptAgent,
    ) -> bool {
        if let Some(missing) = self.missing_transcripts.get(&id) {
            if missing.checked_at.elapsed() < MISSING_RECHECK_INTERVAL
                && dir_mtime(&missing.parent) == missing.parent_mtime
            {
                return false;
            }
            self.missing_transcripts.remove(&id);
        }

        let is_verified = self.verified.contains(&id);

        #[cfg(unix)]
        {
            let metadata = match std::fs::metadata(path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    if error.kind() == std::io::ErrorKind::NotFound {
                        self.record_missing_transcript(id, path);
                    }
                    return false;
                }
            };
            let Some(cached) = self.ensure_cached_transcript(id) else {
                return false;
            };
            if cached.matches_unix_metadata(&metadata) {
                if is_verified {
                    return false;
                }
                if agent != SessionChatTranscriptAgent::OpenCode {
                    let read_to = cached.row.read_to;
                    let boundary_matches = read_to == 0
                        || boundary_fingerprint(path, read_to).ok().as_deref()
                            == Some(cached.row.boundary.as_str());
                    if boundary_matches {
                        self.verified.insert(id);
                        return false;
                    }
                }
            }
        }

        let Some(mut row) = self
            .ensure_cached_transcript(id)
            .map(|cached| cached.row.clone())
        else {
            return false;
        };
        let version = match read_transcript_file_version(path) {
            Ok(version) => version,
            Err(error) => {
                if error.kind() == std::io::ErrorKind::NotFound {
                    self.record_missing_transcript(id, path);
                }
                return false;
            }
        };
        let mtime_ms = version.mtime_ms as i64;
        if row.identity == version.identity && row.size == version.size && row.mtime_ms == mtime_ms
        {
            if is_verified {
                return false;
            }
            if agent != SessionChatTranscriptAgent::OpenCode {
                let boundary_matches = row.read_to == 0
                    || boundary_fingerprint(path, row.read_to).ok().as_deref()
                        == Some(row.boundary.as_str());
                if boundary_matches {
                    self.verified.insert(id);
                    return false;
                }
            }
        }
        // A different file at that path, a shorter one, or one whose bytes before where the index
        // stopped changed (rewritten in place, checked once per run): read it again from the start.
        let rewritten = row.identity != version.identity
            || version.size < row.read_to
            || (!is_verified
                && row.read_to > 0
                && boundary_fingerprint(path, row.read_to).ok().as_deref()
                    != Some(row.boundary.as_str()));
        // One transaction per stretch of rows: committing often is what a background thread's
        // throttled disk writes make slow. A crash mid-way leaves rows a later read writes again
        // under the same ids.
        let gained = version
            .size
            .saturating_sub(if rewritten { 0 } else { row.read_to });
        if !self.begin(id, gained, agent) {
            return false;
        }
        if rewritten {
            if store::clear_messages(&self.db, id).is_err() {
                self.roll_back();
                return false;
            }
            self.readers.remove(&id);
            row.read_to = 0;
        }
        self.verified.insert(id);
        let mut reader = self
            .readers
            .remove(&id)
            .map(|(state, _)| state)
            .unwrap_or_else(|| SessionChatIncrementalState::starting_at(row.read_to));
        if agent == SessionChatTranscriptAgent::OpenCode {
            crate::session_chat_opencode::refresh_for_path(path);
        }
        let db = &self.db;
        let mut last_at = 0i64;
        let mut late = 0i64;
        let late_before = self.newest_at - LATE_AFTER_MS;
        let words = &mut self.words;
        let mut pending = 0usize;
        // A full disk ends the transaction: nothing may be written outside of one, least of all how
        // far the transcript was read.
        let mut write = |messages: Vec<SessionChatMessage>| {
            if db.is_autocommit() {
                return;
            }
            for message in &messages {
                if let Some((role, text)) = indexed_text(message) {
                    let at = message.timestamp.unwrap_or(0);
                    last_at = last_at.max(at);
                    let new = store::insert_message(
                        db,
                        words,
                        &NewMessage {
                            transcript_id: id,
                            message_id: &message.id,
                            role,
                            at_ms: at,
                            text: &text,
                        },
                    );
                    // Without this message, how far the transcript was read must not be stored.
                    if new.as_ref().is_err_and(could_not_be_written) {
                        let _ = db.execute_batch("ROLLBACK");
                        return;
                    }
                    late += i64::from(at < late_before && matches!(new, Ok(true)));
                    pending += 1;
                }
            }
            if pending >= COMMIT_EVERY {
                if db.execute_batch("COMMIT").is_err() {
                    let _ = db.execute_batch("ROLLBACK");
                    return;
                }
                std::thread::sleep(BATCH_PAUSE);
                let _ = db.execute_batch("BEGIN");
                pending = 0;
            }
        };
        let read = read_incremental_transcript_messages(
            path,
            &mut reader,
            session_chat_line_decoder(agent),
            Some(&mut write),
            None,
            None,
            None,
        );
        match read {
            Ok(messages) => write(messages),
            Err(_) => {
                if rewritten {
                    self.verified.remove(&id);
                }
                let _ = self.commit();
                return false;
            }
        }
        let read_to = reader.resume_offset();
        let saved = TranscriptRow {
            identity: version.identity.clone(),
            read_to,
            boundary: if read_to > 0 {
                boundary_fingerprint(path, read_to).unwrap_or_default()
            } else {
                String::new()
            },
            size: version.size,
            mtime_ms,
        };
        let saved_ok = !db.is_autocommit()
            && store::save_progress(db, id, &saved, last_at).is_ok()
            && (late == 0 || store::add_late_messages(db, late).is_ok());
        let commit_ok = self.commit();
        if saved_ok && commit_ok {
            self.newest_at = self.newest_at.max(last_at);
            self.transcripts
                .insert(id, CachedTranscript::from_row(saved));
            self.readers.insert(id, (reader, Instant::now()));
        } else {
            self.transcripts.remove(&id);
            self.verified.remove(&id);
        }
        true
    }
}

/// A full or failing disk, not something about the message.
fn could_not_be_written(error: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode::{DiskFull, OutOfMemory, SystemIoFailure};
    matches!(
        error.sqlite_error_code(),
        Some(DiskFull | SystemIoFailure | OutOfMemory)
    )
}

/// The transcript a session's chat reads, as the open-questions ledger finds it.
fn transcript_of(session: &Value) -> Option<(PathBuf, SessionChatTranscriptAgent)> {
    let agent =
        resolve_session_chat_transcript_agent(session_chat_agent_for_session(session).as_deref())?;
    let path = resolve_session_chat_transcript_path(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    Some((path, agent))
}

fn agent_label(agent: SessionChatTranscriptAgent) -> &'static str {
    match agent {
        SessionChatTranscriptAgent::Antigravity => "antigravity",
        SessionChatTranscriptAgent::Claude => "claude",
        SessionChatTranscriptAgent::Codex => "codex",
        SessionChatTranscriptAgent::CommandCode => "command-code",
        SessionChatTranscriptAgent::Copilot => "copilot",
        SessionChatTranscriptAgent::Cursor => "cursor",
        SessionChatTranscriptAgent::Dsh => "dsh",
        SessionChatTranscriptAgent::Empryo => "empryo",
        SessionChatTranscriptAgent::Freebuff => "freebuff",
        SessionChatTranscriptAgent::Acp => "acp",
        SessionChatTranscriptAgent::Grok => "grok",
        SessionChatTranscriptAgent::Hermes => "hermes",
        SessionChatTranscriptAgent::Muse => "muse",
        SessionChatTranscriptAgent::OpenCode => "opencode",
        SessionChatTranscriptAgent::Pi => "pi",
        SessionChatTranscriptAgent::Zcode => "zcode",
    }
}

/// What the index stores for a row: the words the user wrote (as the chat shows them, without
/// Ghostex's notes) or the words of the agent's reply, never tool calls, tool output or rows the
/// chat hides. `0` is the user, `1` the agent.
fn indexed_text(message: &SessionChatMessage) -> Option<(i64, String)> {
    if message.queued
        || !message
            .blocks
            .iter()
            .any(|block| matches!(block, SessionChatBlock::Text { .. }))
    {
        return None;
    }
    let row = crate::session_chat::to_chat_message(message);
    let (role, text) = match row.role {
        ChatRole::User if is_own_prompt(&row) => (0, shown_text(&row)),
        ChatRole::Assistant if !is_hidden_message(&row) => (1, prose_markdown(&row.blocks)),
        _ => return None,
    };
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut end = text.len().min(MAX_MESSAGE_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Some((role, text[..end].to_string()))
}

/// Puts this thread in the background band: macOS throttles its CPU and disk use while anything
/// else wants them; Linux gives it the lowest nice value.
pub(crate) fn lower_thread_priority() {
    #[cfg(target_os = "macos")]
    unsafe {
        libc::setpriority(libc::PRIO_DARWIN_THREAD, 0, libc::PRIO_DARWIN_BG);
    }
    #[cfg(target_os = "linux")]
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid);
        libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, 19);
    }
}
