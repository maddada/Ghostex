//! What a worker tells its coordinator on purpose (`ghostex coordinator tell <kind> "<text>"`), the
//! wait it stands in, and whether Ghostex already asked it about a turn that ended without a word.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User: "we need explicit sending messages from the worker to the coordinator instead of waking up coordinator based on thread just stopping work with no sub workers under it working". On the page about it they picked "Yes, with the safety net": the end of a worker's turn wakes nobody; the worker sends one message with a kind. A worker that stops without a word is asked once by Ghostex, and its coordinator hears of it only when no answer comes. This changes the 2026-10-24 rule in thread_messages.rs (a worker never writes to its coordinator), which was about messages of any form with no sender: these have one form and name the sender. Plain `agents send` to the coordinator stays refused.
//! WHY: on one day 1,178 of 1,613 turns that thread reports started in one coordinator ended with only "ok", most of them for workers that were still waiting for something.
//! SEE-ALSO: thread_rules.rs (`thread_was_told`: only a worker that knows the command is held to it; every other one reports as before), stop_guard.rs (asks Claude and Codex before they stop), server/coordinator_runtime/deliver.rs (the turn's end), server/coordinator_runtime/thread_note_http.rs (the message itself).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::records::{now_iso, sql_error, SessionKey};
use super::stall::test_scaled;
use crate::domain::DomainStateError;

/// The command a worker's rules name; a worker whose rules hold it is one that tells.
pub const TELL_COMMAND: &str = "ghostex coordinator tell";
/// Said in the answer to a create, so a coordinator on another computer tells the worker about the
/// command only when its Ghostex has it; an older one does not say this.
pub const KNOWS_WORKER_WORDS: &str = "knowsWorkerWords";
/// `{ "<projectId>:<sessionId>": Words }` of the open threads.
const WORDS_KEY: &str = "coordinators.workerWords.v1";
/// How long a worker that was asked may take before its coordinator hears that it stopped.
const ANSWER_WITHIN_MS: i64 = 5 * 60_000;
/// How long a wait stands when the worker names no time, and at most.
pub const DEFAULT_WAIT_MS: i64 = 60 * 60_000;
pub const MAX_WAIT_MS: i64 = 12 * 60 * 60_000;

/// A message is a sentence or two; more belongs on a page or in the worker's chat.
pub const WORKER_WORD_MAX_CHARS: usize = 1_200;

/// The kinds of message. A decision for the user is no kind of its own: that is an ask or a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WordKind {
    Done,
    Question,
    Stuck,
    Start,
    Waiting,
}

impl WordKind {
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word.trim().to_ascii_lowercase().as_str() {
            "done" => Self::Done,
            "question" => Self::Question,
            "stuck" => Self::Stuck,
            "start" => Self::Start,
            "waiting" => Self::Waiting,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Question => "question",
            Self::Stuck => "stuck",
            Self::Start => "start",
            Self::Waiting => "waiting",
        }
    }

    /// Whether the coordinator is woken for it. A wait only shows under In progress.
    pub fn wakes(self) -> bool {
        self != Self::Waiting
    }

    /// Whether it reaches the coordinator even while other reports are held for it.
    pub fn is_urgent(self) -> bool {
        matches!(self, Self::Question | Self::Stuck)
    }

    /// What the message says before the worker's own words.
    pub fn heading(self) -> &'static str {
        match self {
            Self::Done => "Done",
            Self::Question => "Question for you",
            Self::Stuck => "Stuck",
            Self::Start => "Please start something",
            Self::Waiting => "Waiting",
        }
    }
}

/// What a worker waits for, and until when that needs no word.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StandingWait {
    pub reason: String,
    pub until_ms: i64,
}

impl StandingWait {
    fn since(at: i64, reason: &str, wait_ms: Option<i64>) -> Self {
        let wait_ms = wait_ms.unwrap_or(DEFAULT_WAIT_MS);
        Self {
            reason: reason.to_string(),
            until_ms: at + wait_ms.clamp(60_000, MAX_WAIT_MS),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Words {
    /// Said since its last turn ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    word: Option<WordKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wait: Option<StandingWait>,
    /// When Ghostex asked it about a silent stop, until it says something or its coordinator hears.
    #[serde(skip_serializing_if = "Option::is_none")]
    asked_at_ms: Option<i64>,
    /// The wait is Ghostex's own, for a job the worker left running: it ends with the job.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    job_wait: bool,
    /// A report its coordinator should have got could not be delivered yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    owed: bool,
    /// A message of its own could not be delivered: the end of its turn is reported instead.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unsent: bool,
    /// A worker on another computer whose brief named the command.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    tells: bool,
}

/// What a worker's turn left behind when it ended.
#[derive(Clone, Copy, Debug, Default)]
pub struct TurnLeft {
    /// It finished its item, asked the user or answered them, in this turn.
    pub other_word: bool,
    /// A job of its own still runs in the background, and starts it again when it ends.
    pub job_runs: bool,
}

/// What the end of a worker's turn means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnEnd {
    /// It said what there is to say, or still stands in the wait it named: nobody is woken.
    Told,
    /// It stopped without a word: ask it once.
    Ask,
    /// It was asked and stopped without a word again: its coordinator hears of it.
    Silent,
    /// Its coordinator still has to hear: a report or a message of its own was not delivered. The
    /// end of this turn is reported with what the worker wrote last.
    Owed,
}

impl Words {
    fn waits(&self, now: i64) -> bool {
        self.wait.as_ref().is_some_and(|wait| now < wait.until_ms)
    }

    fn turn_ended(&mut self, left: TurnLeft, now: i64) -> TurnEnd {
        if self.owed || self.unsent {
            return TurnEnd::Owed;
        }
        if self.word.take().is_some() || left.other_word {
            self.asked_at_ms = None;
            return TurnEnd::Told;
        }
        if std::mem::take(&mut self.job_wait) {
            self.wait = None;
        }
        if self.waits(now) {
            return TurnEnd::Told;
        }
        self.wait = None;
        if left.job_runs {
            self.asked_at_ms = None;
            self.job_wait = true;
            self.wait = Some(StandingWait {
                reason: "a job of its own in the background".to_string(),
                until_ms: now + DEFAULT_WAIT_MS,
            });
            return TurnEnd::Told;
        }
        // Kept until its coordinator really heard (`note_report_sent`).
        if self.asked_at_ms.is_some() {
            return TurnEnd::Silent;
        }
        self.asked_at_ms = Some(now);
        TurnEnd::Ask
    }

    fn overdue(&self, now: i64) -> Option<Overdue> {
        match self.asked_at_ms {
            Some(asked) => {
                (now - asked >= test_scaled(ANSWER_WITHIN_MS)).then_some(Overdue::NoAnswer)
            }
            None => (self.wait.is_some() && !self.waits(now)).then_some(Overdue::WaitOver),
        }
    }
}

/// Changes are read, made and written under this lock: a worker's message, its Stop hook and the
/// supervisor can come at the same moment.
static CHANGING: Mutex<()> = Mutex::new(());

fn row_key(thread: &SessionKey) -> String {
    format!("{}:{}", thread.0, thread.1)
}

/// An entry this Ghostex can't read, such as a kind of message a newer one added, is left out by
/// itself: its worker's next word replaces it (`write_one`), and the others stay readable.
fn read_all(db: &Connection) -> Result<BTreeMap<String, Words>, DomainStateError> {
    let all: BTreeMap<String, Value> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [WORDS_KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(sql_error)?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    Ok(all
        .into_iter()
        .filter_map(|(key, words)| Some((key, serde_json::from_value(words).ok()?)))
        .collect())
}

fn change<T>(
    db: &Connection,
    thread: &SessionKey,
    edit: impl FnOnce(&mut Words) -> T,
) -> Result<T, DomainStateError> {
    let _changing = CHANGING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = row_key(thread);
    let mut words = read_all(db)?.remove(&key).unwrap_or_default();
    let before = words.clone();
    let answer = edit(&mut words);
    if words != before {
        write_one(db, &key, &words)?;
    }
    Ok(answer)
}

/// Writes one worker's words and leaves the others as they are, so a write that didn't take
/// `CHANGING` (`put_words`, inside a transaction) and this one never undo each other.
fn write_one(db: &Connection, key: &str, words: &Words) -> Result<(), DomainStateError> {
    let path = format!("$.\"{key}\"");
    if *words == Words::default() {
        db.execute(
            "UPDATE metadata SET value = json_remove(value, ?2), updatedAt = ?3
             WHERE key = ?1 AND json_valid(value)",
            rusqlite::params![WORDS_KEY, path, now_iso()],
        )
    } else {
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, json_object(?4, json(?5)), ?3)
             ON CONFLICT(key) DO UPDATE SET updatedAt = excluded.updatedAt, value =
             CASE WHEN json_valid(value) THEN json_set(value, ?2, json(?5)) ELSE excluded.value END",
            rusqlite::params![
                WORDS_KEY,
                path,
                now_iso(),
                key,
                serde_json::to_string(words).unwrap_or_default(),
            ],
        )
    }
    .map(|_| ())
    .map_err(sql_error)
}

/// How every worker stands with its coordinator, to go along when that one moves to another
/// computer (coordinator_move/workers.rs): only the coordinator's computer knows it, so a wait
/// left behind would never be asked about.
pub(crate) fn words_to_take_along(db: &Connection) -> HashMap<SessionKey, Value> {
    let mut all: HashMap<SessionKey, Words> = read_all(db)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(key, words)| {
            let (project, session) = key.rsplit_once(':')?;
            Some(((project.to_string(), session.to_string()), words))
        })
        .collect();
    for thread in super::threads_told(db, TELL_COMMAND) {
        all.entry(thread).or_default().tells = true;
    }
    all.into_iter()
        .map(|(thread, words)| (thread, serde_json::json!(words)))
        .collect()
}

/// Writes down what came along for `thread`, instead of anything older there. Runs in the write
/// that links it, so it must not wait for `CHANGING`. Answers whether the worker knows the command.
pub(crate) fn put_words(
    db: &Connection,
    thread: &SessionKey,
    came: Option<&Value>,
) -> Result<bool, DomainStateError> {
    let words: Words = came
        .and_then(|words| serde_json::from_value(words.clone()).ok())
        .unwrap_or_default();
    write_one(db, &row_key(thread), &words)?;
    Ok(words.tells)
}

/// The worker known as `from` followed its coordinator to this computer as `thread`. What it waits
/// for goes on; a job it left running ended with the move, and it was told so. `unsent` is what it
/// said that never got here (server/coordinator_remote_note.rs); answers what of that its
/// coordinator has to read.
pub(crate) fn words_follow(
    db: &Connection,
    from: &SessionKey,
    thread: &SessionKey,
    unsent: &[Value],
) -> Result<Vec<String>, DomainStateError> {
    let mut words = read_all(db)?.remove(&row_key(from)).unwrap_or_default();
    if std::mem::take(&mut words.job_wait) {
        words.wait = None;
    }
    words.tells = false;
    let mut to_read = Vec::new();
    for entry in unsent {
        let body = &entry["body"];
        let (Some(kind), Some(note)) = (
            body["kind"].as_str().and_then(WordKind::parse),
            body["note"].as_str(),
        ) else {
            continue;
        };
        words.wait = None;
        words.asked_at_ms = None;
        if kind.wakes() {
            to_read.push(super::word_report_body(kind, note));
        } else {
            let at = entry["at"].as_i64().unwrap_or_default();
            words.wait = Some(StandingWait::since(at, note, body["waitMs"].as_i64()));
        }
    }
    write_one(db, &row_key(from), &Words::default())?;
    write_one(db, &row_key(thread), &words)?;
    Ok(to_read)
}

/// The worker said something that was sent, queued or noted: a message of `kind`, or a wait for
/// `wait_ms`. Never before that: a word that got lost must not count as said.
pub fn note_word(
    db: &Connection,
    thread: &SessionKey,
    kind: WordKind,
    text: &str,
    wait_ms: Option<i64>,
    now: i64,
) -> Result<(), DomainStateError> {
    change(db, thread, |words| {
        words.word = Some(kind);
        words.unsent = false;
        words.asked_at_ms = None;
        words.job_wait = false;
        words.wait = (kind == WordKind::Waiting).then(|| StandingWait::since(now, text, wait_ms));
    })
}

/// The worker's newest word came after the end of its turn was settled: it must not stand for a
/// later turn.
pub fn note_word_was_late(db: &Connection, thread: &SessionKey) {
    let _ = change(db, thread, |words| words.word = None);
}

/// The worker's message could not be delivered.
pub fn note_unsent_word(db: &Connection, thread: &SessionKey) -> Result<(), DomainStateError> {
    change(db, thread, |words| {
        words.unsent = true;
        words.wait = None;
        words.job_wait = false;
    })
}

/// Its turn ended on a failure it can't get past (accounts/refused_request.rs), which its
/// coordinator hears of at once: nothing it said or waited for before is due any more.
pub fn note_turn_failed(db: &Connection, thread: &SessionKey) {
    let _ = change(db, thread, |words| {
        *words = Words {
            tells: words.tells,
            ..Default::default()
        };
    });
}

/// Settles the end of a turn; see [`TurnEnd`].
pub fn note_turn_ended(
    db: &Connection,
    thread: &SessionKey,
    left: TurnLeft,
    now: i64,
) -> Result<TurnEnd, DomainStateError> {
    change(db, thread, |words| words.turn_ended(left, now))
}

/// Before an agent with a Stop hook stops: whether to send it back for a word. Counts as asking, so
/// a second silent stop is told to its coordinator. The turn itself is settled when it has ended.
pub fn ask_before_stop(
    db: &Connection,
    thread: &SessionKey,
    now: i64,
) -> Result<bool, DomainStateError> {
    change(db, thread, |words| {
        // A turn whose end is reported anyway needs no word.
        let reported = words.owed || words.unsent;
        let asks =
            !reported && words.word.is_none() && words.asked_at_ms.is_none() && !words.waits(now);
        if asks {
            words.asked_at_ms = Some(now);
        }
        asks
    })
}

/// What an idle worker's clock says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overdue {
    /// The time it named for its wait is over and it did nothing since: ask it.
    WaitOver,
    /// It was asked and did not answer in time: its coordinator hears of it.
    NoAnswer,
}

/// What the supervisor needs of every worker at once, from one read.
#[derive(Default)]
pub struct WordsNow {
    /// The workers something is due for while they sit idle. Reading changes nothing: a report
    /// that can't go out yet stays due (`note_asked`, `note_report_sent`).
    pub overdue: HashMap<SessionKey, Overdue>,
    /// What the others wait for.
    pub waits: HashMap<SessionKey, String>,
}

pub fn words_now(db: &Connection, now: i64) -> WordsNow {
    let mut words_now = WordsNow::default();
    for (key, words) in read_all(db).unwrap_or_default() {
        let Some((project, session)) = key.rsplit_once(':') else {
            continue;
        };
        let thread = (project.to_string(), session.to_string());
        if let Some(overdue) = words.overdue(now) {
            words_now.overdue.insert(thread, overdue);
        } else if words.waits(now) && !words.job_wait {
            if let Some(wait) = words.wait {
                words_now.waits.insert(thread, wait.reason);
            }
        }
    }
    words_now
}

/// An idle worker was asked, because the time of its wait is over.
pub fn note_asked(db: &Connection, thread: &SessionKey, now: i64) {
    let _ = change(db, thread, |words| {
        words.wait = None;
        words.job_wait = false;
        words.asked_at_ms = Some(now);
    });
}

/// Its coordinator got a report about it, or (`delivered` false) should have and will.
pub fn note_report_sent(db: &Connection, thread: &SessionKey, delivered: bool) {
    let _ = change(db, thread, |words| {
        words.owed = !delivered;
        if delivered {
            words.unsent = false;
            words.asked_at_ms = None;
            words.word = None;
        }
    });
}

/// The wait a worker stands in now, for the board and the scout.
pub fn standing_wait(db: &Connection, thread: &SessionKey, now: i64) -> Option<StandingWait> {
    read_all(db)
        .ok()?
        .remove(&row_key(thread))
        .filter(|words| words.waits(now))?
        .wait
}

/// Forgets the threads that are not open any more. `open` is asked after the words were read, so
/// one linked meanwhile keeps its own.
pub fn keep_words_of(db: &Connection, open: impl FnOnce() -> Option<HashSet<SessionKey>>) {
    let _changing = CHANGING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Ok(all) = read_all(db) else { return };
    let Some(open) = open() else { return };
    let open: HashSet<String> = open.iter().map(row_key).collect();
    for key in all.keys().filter(|key| !open.contains(*key)) {
        let _ = write_one(db, key, &Words::default());
    }
}

/// Whether the newest prompt of a turn is words the user typed in that chat: they read the answer
/// there, and its end needs no word to the coordinator.
pub fn is_users_own_prompt(text: &str) -> bool {
    !text.contains(super::THREAD_BRIEF_OPENING)
        && super::extract_recordable_request_text(text).is_some()
}

/// Who a prompt says to reply to, when another agent sent it.
pub fn prompt_reply_to(text: &str) -> Option<String> {
    text.lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("Reply to: "))
        .map(|reference| reference.trim().to_string())
}

/// Whether a worker has finished all its items and its newest prompt came from anyone but its
/// coordinator (`reply_to`, [`prompt_reply_to`]): an answer to a neighbour or a late result that
/// its coordinator need not hear of. `server_id` is empty for a worker on this computer.
pub fn is_past_its_work(
    db: &Connection,
    coordinator: &SessionKey,
    server_id: &str,
    thread: &SessionKey,
    reply_to: Option<&str>,
) -> bool {
    let coordinators = format!(":{}:{}", coordinator.0, coordinator.1);
    if reply_to.is_some_and(|reference| format!(":{reference}").ends_with(&coordinators)) {
        return false;
    }
    let items = super::list_work_items(db, coordinator).unwrap_or_default();
    let mut its_own = items
        .iter()
        .filter(|item| {
            item.dropped_at.is_none()
                && item.threads.iter().any(|worker| {
                    worker.server_id.eq_ignore_ascii_case(server_id)
                        && worker.project_id == thread.0
                        && worker.session_id == thread.1
                })
        })
        .peekable();
    its_own.peek().is_some()
        && its_own.all(|item| item.finished_at.is_some() || item.status == "finished")
}

/// A worker on another computer is kept here under its computer too.
pub fn remote_words_key(key: &(String, String, String)) -> SessionKey {
    (format!("{}:{}", key.0, key.1), key.2.clone())
}

/// The brief of a worker on another computer named the command (its own computer keeps no record of
/// its rules here, as thread_rules.rs does for one on this computer).
pub fn note_remote_tells(db: &Connection, key: &(String, String, String)) {
    let _ = change(db, &remote_words_key(key), |words| words.tells = true);
}

pub fn remote_tells(db: &Connection, key: &(String, String, String)) -> bool {
    read_all(db).is_ok_and(|all| {
        all.get(&row_key(&remote_words_key(key)))
            .is_some_and(|words| words.tells)
    })
}

const STOPPED_WITHOUT_A_WORD: &str =
    "Ghostex: you stopped without telling your coordinator anything.";
const WAIT_IS_OVER: &str = "Ghostex: the time you gave for your wait is over.";

/// What a worker is asked when it stopped without a word, or when the time of its wait is over.
/// SEE-ALSO: packages/gx-chat-core/src/transcript/internal_wake.rs knows both by their words.
pub fn ask_for_a_word(wait_is_over: bool) -> String {
    let why = if wait_is_over {
        WAIT_IS_OVER
    } else {
        STOPPED_WITHOUT_A_WORD
    };
    format!("{why} Are you done, waiting or stuck? Done: `ghostex coordinator item done \"<summary>\" --landed <where>`. Waiting: `ghostex coordinator tell waiting \"<for what>\" --for <30m|2h>`. Stuck, a question or something to start: `ghostex coordinator tell stuck|question|start \"<one or two sentences>\"`. Run one of them, or carry on if there is work left. Nobody reads your final message by itself.")
}

/// Whether a prompt is that question.
pub fn is_ask_for_a_word(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with(STOPPED_WITHOUT_A_WORD) || text.starts_with(WAIT_IS_OVER)
}

/// What a coordinator reads about a worker that said nothing after that question either. Its
/// report shows `shown`; what it wrote before it was asked usually says more.
pub fn silent_note(wrote_before: Option<&str>, shown: Option<&str>) -> String {
    let note = "It has not told you how it stands, also after Ghostex asked it.";
    match wrote_before.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) if shown.map(str::trim) != Some(text) => {
            let text: String = text.chars().take(WORKER_WORD_MAX_CHARS).collect();
            format!("{note} Before that it wrote:\n\n{text}")
        }
        _ => note.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(kind: WordKind) -> Words {
        Words {
            word: Some(kind),
            ..Default::default()
        }
    }

    const NOTHING: TurnLeft = TurnLeft {
        other_word: false,
        job_runs: false,
    };

    #[test]
    fn a_silent_stop_is_asked_once_and_then_told() {
        let mut words = Words::default();
        assert_eq!(words.turn_ended(NOTHING, 0), TurnEnd::Ask);
        assert_eq!(words.overdue(1), None);
        assert_eq!(words.overdue(ANSWER_WITHIN_MS), Some(Overdue::NoAnswer));
        // Silent stays silent until its coordinator really heard.
        assert_eq!(words.turn_ended(NOTHING, 10), TurnEnd::Silent);
        assert_eq!(words.turn_ended(NOTHING, 20), TurnEnd::Silent);

        // Its answer settles it, whichever way it comes.
        words.word = Some(WordKind::Question);
        assert_eq!(words.turn_ended(NOTHING, 30), TurnEnd::Told);
        assert_eq!(words, Words::default());
        assert_eq!(said(WordKind::Done).turn_ended(NOTHING, 0), TurnEnd::Told);
        let done = TurnLeft {
            other_word: true,
            job_runs: false,
        };
        assert_eq!(Words::default().turn_ended(done, 0), TurnEnd::Told);
    }

    fn database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT, updatedAt TEXT)",
        )
        .unwrap();
        db
    }

    #[test]
    fn a_wait_goes_on_where_its_worker_went() {
        let (old, new) = (database(), database());
        let worker = ("P1".to_string(), "G1".to_string());
        let hour = 60 * 60_000;
        note_word(&old, &worker, WordKind::Waiting, "the paint", Some(hour), 0).unwrap();
        note_remote_tells(
            &old,
            &("S3".to_string(), "P3".to_string(), "G3".to_string()),
        );
        let mut along = words_to_take_along(&old);
        assert_eq!(along.len(), 2);

        // It stays: the coordinator there keeps it under its computer, and asks when it is over.
        let there = remote_words_key(&("S1".to_string(), "P1".to_string(), "G1".to_string()));
        put_words(&new, &there, along.remove(&worker).as_ref()).unwrap();
        let wait = standing_wait(&new, &there, hour - 1).expect("it waits");
        assert_eq!((wait.reason.as_str(), wait.until_ms), ("the paint", hour));
        assert_eq!(
            words_now(&new, hour).overdue.get(&there),
            Some(&Overdue::WaitOver)
        );

        // It follows: under its new chat, once.
        let here = ("P9".to_string(), "G9".to_string());
        assert!(words_follow(&new, &there, &here, &[]).unwrap().is_empty());
        assert!(standing_wait(&new, &there, 0).is_none());
        assert_eq!(standing_wait(&new, &here, 0), Some(wait));

        // Nothing came with the next one: what was there before is not its own.
        assert!(!put_words(&new, &here, None).unwrap());
        assert!(standing_wait(&new, &here, 0).is_none());
    }

    #[test]
    fn an_entry_of_a_newer_ghostex_hides_no_other() {
        let db = database();
        let [strange, other] = ["G1", "G2"].map(|id| ("P1".to_string(), id.to_string()));
        db.execute(
            "INSERT INTO metadata (key, value) VALUES (?1, ?2)",
            [WORDS_KEY, r#"{"P1:G1":{"word":"singing"}}"#],
        )
        .unwrap();
        let said = |thread| note_word(&db, thread, WordKind::Waiting, "paint", None, 0).unwrap();
        said(&other);
        assert!(standing_wait(&db, &other, 1).is_some());
        assert!(standing_wait(&db, &strange, 1).is_none());
        said(&strange);
        assert!(standing_wait(&db, &strange, 1).is_some());
    }

    #[test]
    fn a_wait_for_a_job_that_ended_with_the_move_ends_too() {
        let db = database();
        let (from, here) = (
            ("S1:P1".to_string(), "G1".to_string()),
            ("P9".to_string(), "G9".to_string()),
        );
        let left = TurnLeft {
            other_word: false,
            job_runs: true,
        };
        note_turn_ended(&db, &from, left, 0).unwrap();
        assert!(standing_wait(&db, &from, 1).is_some());
        words_follow(&db, &from, &here, &[]).unwrap();
        assert!(standing_wait(&db, &here, 1).is_none());
    }

    #[test]
    fn what_could_not_be_sent_before_a_move_is_read_after_it() {
        let db = database();
        let (from, here) = (
            ("S1:P1".to_string(), "G1".to_string()),
            ("P9".to_string(), "G9".to_string()),
        );
        let said = |at: i64, kind: &str, note: &str| {
            serde_json::json!({
                "at": at, "body": { "kind": kind, "note": note, "waitMs": 120_000 },
            })
        };
        let unsent = [said(5, "question", "A or B?"), said(9, "waiting", "paint")];
        let read = words_follow(&db, &from, &here, &unsent).unwrap();
        assert!(read.len() == 1 && read[0].contains("A or B?"), "{read:?}");
        let wait = standing_wait(&db, &here, 10).expect("it waits");
        assert_eq!((wait.reason.as_str(), wait.until_ms), ("paint", 120_009));
    }

    #[test]
    fn a_report_that_failed_stays_owed() {
        let mut words = Words {
            owed: true,
            ..Default::default()
        };
        assert_eq!(words.turn_ended(NOTHING, 0), TurnEnd::Owed);
        words.word = Some(WordKind::Done);
        assert_eq!(words.turn_ended(NOTHING, 0), TurnEnd::Owed);
    }
    /// A message that was not delivered once counted as said, so nobody ever heard of it.
    #[test]
    fn a_message_that_was_not_delivered_is_reported_when_the_turn_ends() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT, updatedAt TEXT)",
        )
        .unwrap();
        let thread = ("P1".to_string(), "G1".to_string());
        let end = |now| note_turn_ended(&db, &thread, NOTHING, now).unwrap();

        note_word(&db, &thread, WordKind::Start, "a review", None, 0).unwrap();
        note_unsent_word(&db, &thread).unwrap();
        assert!(!ask_before_stop(&db, &thread, 1).unwrap());
        assert_eq!(end(1), TurnEnd::Owed);
        note_report_sent(&db, &thread, false);
        assert_eq!(end(2), TurnEnd::Owed);
        note_report_sent(&db, &thread, true);
        assert_eq!(end(3), TurnEnd::Ask);

        // Sent at the second try: the end of the turn wakes nobody.
        note_unsent_word(&db, &thread).unwrap();
        note_word(&db, &thread, WordKind::Question, "A or B?", None, 4).unwrap();
        assert_eq!(end(5), TurnEnd::Told);
    }
}
