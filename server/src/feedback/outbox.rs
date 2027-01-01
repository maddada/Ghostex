//! Reports and follow-ups on their way to the feedback relay: each one is written down before it is
//! sent, and one that can't go out now waits here and goes out by itself (`feedback-waiting/`).
//!
//! CDXC:Feedback 2026-12-31 DECISION:
//! User, after a report was refused because the daily limit was reached: A report that can't go out is never lost and nobody has to come back for it: Ghostex keeps it, says in one sentence when it goes out, sends it by itself, and shows the link in the bell and in Send Bug / Feedback, where it can also be cancelled. An agent (`ghostex feedback send`) gets the same answer, so it needs no timer.
//!
//! CDXC:Feedback 2026-12-31 WHY:
//! Never twice: a report carries the same `submissionId` on every try, and the relay answers an id it knows with the issue it filed. An answer that got lost (`Again::Unsure`), or a gxserver that stopped while it was sending, is therefore repeated only to a relay that says it knows these ids; to another one the report keeps waiting. The same text sent again from the app or an agent finds the entry that is there.
//! The text is erased as soon as the report is posted; the title and link stay for the time below.
//! SEE-ALSO: relay.rs (`Again`), apps/desktop/src/app/window/feedback_modal/waiting.rs, apps/mobile/app/src/feedback/feedbackOutbox.ts (the phone sends without a computer, so it keeps its own).

use std::collections::HashSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use super::follow_up::{post_follow_up, remember_follow_up_token};
use super::relay::{post_issue, relay_has_feature, Again, Hold, RelayFailure};
use crate::server::AppState;

const FOLDER: &str = "feedback-waiting";
const SWEEP_EVERY: Duration = Duration::from_secs(30);
/// How long the title and link of a report that had to wait stay listed.
const SENT_KEPT_MS: i64 = 14 * 24 * 60 * 60 * 1000;
/// How long a report that went straight out is known, for an app or agent that lost the answer.
const SENT_AT_ONCE_KEPT_MS: i64 = 24 * 60 * 60 * 1000;
/// Longer than the relay goes on with a try whose sender is gone. Doubles with every unclear try.
const UNSURE_RETRY_MS: i64 = 4 * 60 * 1000;
const MOST_UNSURE_TRIES: u32 = 5;
/// The relay doesn't remember an id for ever, and would post the report again.
const UNSURE_SENT_FOR_MS: i64 = 25 * 24 * 60 * 60 * 1000;
const MAY_BE_POSTED: &str =
    "It may be on GitHub already, so please look there before you send it again.";
const GAVE_UP: &str = "Ghostex got no clear answer and stopped trying. It may be on GitHub already, so please look there before you send it again.";
/// Everybody's places are free again at the same moment, so the waiting reports don't all come then.
const DAY_SPREAD_MS: i64 = 10 * 60 * 1000;
const MOST_WAITING: usize = 30;
const UNKNOWN_IDS_RETRY_SECONDS: u64 = 15 * 60;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    /// Names it on this computer, in the list and the logs.
    id: String,
    /// The same for every try. Known only to the relay and this computer: never shown or logged.
    submission_id: String,
    /// The issue a follow-up goes to; `None` for a new report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    follow_up_on: Option<u64>,
    title: String,
    /// Which text this is, so the same one isn't kept twice.
    text_key: String,
    created_at_ms: i64,
    state: State,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum State {
    /// A try is running since `at_ms`, or was when gxserver stopped.
    Sending { at_ms: i64, unsure: Option<Unsure> },
    Waiting {
        next_try_ms: i64,
        hold: Hold,
        /// From when there is room again, as the user reads it; `None` when that isn't known.
        room_at_ms: Option<i64>,
        unsure: Option<Unsure>,
    },
    Sent {
        at_ms: i64,
        waited: bool,
        answer: Value,
    },
    /// It won't go out any more.
    Refused {
        why: String,
        #[serde(default)]
        may_be_posted: bool,
    },
}

/// An earlier try may have posted the report.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Unsure {
    /// How many tries ended without a clear answer.
    tries: u32,
    /// When the last try that may have posted it ended.
    last_at_ms: i64,
}

impl Entry {
    fn unsure(&self) -> Option<Unsure> {
        match &self.state {
            State::Waiting { unsure, .. } => *unsure,
            // gxserver stopped during a try: nobody knows how it ended.
            State::Sending { at_ms, unsure } => Some(Unsure {
                tries: unsure.map_or(0, |unsure| unsure.tries) + 1,
                last_at_ms: *at_ms,
            }),
            State::Sent { .. } | State::Refused { .. } => None,
        }
    }

    fn may_be_posted(&self) -> bool {
        match &self.state {
            State::Refused { may_be_posted, .. } => *may_be_posted,
            _ => self.unsure().is_some(),
        }
    }
}

/// What became of a report the app or an agent just sent.
pub(super) enum Outcome {
    /// Posted: the relay's answer.
    Sent(Value),
    /// Kept: `{ waiting: true, waitingId, sendsAtMs?, message }`.
    Waiting(Value),
    Refused(String),
}

pub(super) struct NewPost {
    pub(super) follow_up_on: Option<u64>,
    pub(super) title: String,
    pub(super) payload: Value,
}

/// The entry files change under this lock; a try runs without it, listed in `running`.
struct Shared {
    running: HashSet<String>,
    /// Running ones whose text was sent a second time and answered with "it waits": that sender may be
    /// gone, so the report is kept and told like one that waited.
    promised: HashSet<String>,
    /// Those of them that are through; the next sweep tells the user.
    untold: Vec<Entry>,
}

fn shared() -> MutexGuard<'static, Shared> {
    static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
    SHARED
        .get_or_init(|| {
            Mutex::new(Shared {
                running: HashSet::new(),
                promised: HashSet::new(),
                untold: Vec::new(),
            })
        })
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Sends a report the user (or their agent) just confirmed, and keeps it when it can't go out now.
/// BLOCKING (network).
pub(super) fn send_or_keep(state_dir: &Path, post: NewPost) -> Outcome {
    let text_key = text_key(&post);
    let entry = {
        let mut shared = shared();
        let entries = read_all(state_dir);
        if let Some(entry) = entries.iter().find(|entry| {
            entry.text_key == text_key && !matches!(entry.state, State::Refused { .. })
        }) {
            let running = shared.running.contains(&entry.id);
            if running {
                shared.promised.insert(entry.id.clone());
            }
            return already_there(entry, running);
        }
        let waiting = entries
            .iter()
            .filter(|entry| !matches!(entry.state, State::Sent { .. }));
        if waiting.count() >= MOST_WAITING {
            return Outcome::Refused(format!(
                "{MOST_WAITING} reports are waiting to be sent already. Cancel one of them, or try again once some are sent."
            ));
        }
        let entry = Entry {
            id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
            submission_id: format!("gxfs_{}", uuid::Uuid::new_v4().simple()),
            follow_up_on: post.follow_up_on,
            title: post.title,
            text_key,
            created_at_ms: now_ms(),
            state: State::Sending {
                at_ms: now_ms(),
                unsure: None,
            },
        };
        let written = write_file(&request_file(state_dir, &entry.id), &post.payload)
            .and_then(|()| write(state_dir, &entry));
        if let Err(error) = written {
            remove(state_dir, &entry.id);
            eprintln!("Could not save the feedback report {}: {error}", entry.id);
            drop(shared);
            return send_without_keeping(state_dir, &entry, post.payload);
        }
        shared.running.insert(entry.id.clone());
        entry
    };
    let (entry, promised) = attempt(state_dir, entry, Some(post.payload));
    match &entry.state {
        State::Sent { answer, .. } => Outcome::Sent(answer.clone()),
        State::Refused { why, .. } if promised => Outcome::Refused(why.clone()),
        // The app still has the text on screen, so a refusal keeps nothing here.
        State::Refused { why, .. } => {
            let _guard = shared();
            remove(state_dir, &entry.id);
            Outcome::Refused(why.clone())
        }
        State::Waiting { .. } | State::Sending { .. } => Outcome::Waiting(waiting_answer(&entry)),
    }
}

/// The disk is full, or its folder can't be written: one try, and nothing waits.
fn send_without_keeping(state_dir: &Path, entry: &Entry, payload: Value) -> Outcome {
    match post(state_dir, entry, payload) {
        Ok(answer) => Outcome::Sent(answer),
        Err(failure) if failure.again == Again::Never => Outcome::Refused(failure.message),
        Err(failure) if failure.again == Again::Unsure => {
            Outcome::Refused(format!("{} {MAY_BE_POSTED}", failure.message))
        }
        Err(failure) => Outcome::Refused(format!(
            "{} Ghostex couldn't save it on this computer, so it does not wait. Please send it again.",
            failure.message
        )),
    }
}

fn already_there(entry: &Entry, running: bool) -> Outcome {
    match &entry.state {
        State::Sent { answer, .. } => Outcome::Sent(answer.clone()),
        _ if running => Outcome::Waiting(json!({
            "waiting": true,
            "waitingId": entry.id,
            "message": "This report is being sent right now.",
        })),
        _ => Outcome::Waiting(waiting_answer(entry)),
    }
}

/// One try. The entry is listed in `running` before and not after. `payload` is the request while its
/// sender still waits for the answer; a later try reads it back. Also answers whether a second sender
/// was told meanwhile that the report waits.
fn attempt(state_dir: &Path, mut entry: Entry, payload: Option<Value>) -> (Entry, bool) {
    let waited = payload.is_none();
    let unsure = match &entry.state {
        State::Sending { unsure, .. } => *unsure,
        _ => None,
    };
    let payload = payload.or_else(|| {
        serde_json::from_slice(&fs::read(request_file(state_dir, &entry.id)).ok()?).ok()
    });
    entry.state = match payload {
        None => State::Refused {
            why: match unsure {
                Some(_) => GAVE_UP.to_string(),
                None => "Its text can't be read on this computer any more, so it was not sent."
                    .to_string(),
            },
            may_be_posted: unsure.is_some(),
        },
        Some(payload) => {
            let known = if unsure.is_some() {
                require_known_ids()
            } else {
                Ok(())
            };
            match known.and_then(|()| post(state_dir, &entry, payload)) {
                Ok(answer) => State::Sent {
                    at_ms: now_ms(),
                    waited,
                    answer,
                },
                Err(failure) => after_failure(failure, unsure, now_ms()),
            }
        }
    };
    let mut shared = shared();
    shared.running.remove(&entry.id);
    let promised = shared.promised.remove(&entry.id);
    if promised && !waited {
        if let State::Sent { waited, .. } = &mut entry.state {
            *waited = true;
        }
        if matches!(entry.state, State::Sent { .. } | State::Refused { .. }) {
            shared.untold.push(entry.clone());
        }
    }
    match write(state_dir, &entry) {
        // Posted: its text is not kept any longer.
        Ok(()) if matches!(entry.state, State::Sent { .. }) => {
            let _ = fs::remove_file(request_file(state_dir, &entry.id));
        }
        Ok(()) => {}
        Err(error) => eprintln!("Could not save the feedback report {}: {error}", entry.id),
    }
    (entry, promised)
}

/// A report that may be posted goes only to a relay that posts an id once; until then it waits.
fn require_known_ids() -> Result<(), RelayFailure> {
    if relay_has_feature("submissionIds")? {
        return Ok(());
    }
    Err(RelayFailure {
        message: String::new(),
        again: Again::After(UNKNOWN_IDS_RETRY_SECONDS, Hold::Service),
    })
}

fn after_failure(failure: RelayFailure, unsure: Option<Unsure>, now: i64) -> State {
    match (failure.again, unsure) {
        (Again::After(seconds, hold), _) => {
            let room_at = now + seconds_ms(seconds);
            let spread = match hold {
                Hold::DayFull | Hold::OwnDayFull => rand::random_range(0..DAY_SPREAD_MS),
                Hold::Minute | Hold::Service => 1_000,
            };
            State::Waiting {
                next_try_ms: room_at + spread,
                hold,
                room_at_ms: (hold != Hold::Service).then_some(room_at),
                unsure,
            }
        }
        (Again::Never, None) => State::Refused {
            why: failure.message,
            may_be_posted: false,
        },
        // A refusal now says nothing about the try before it.
        (again, before) => {
            let tries = before.map_or(0, |unsure| unsure.tries) + 1;
            if tries >= MOST_UNSURE_TRIES {
                return gave_up();
            }
            let last_at_ms = match (again, before) {
                (Again::Never, Some(before)) => before.last_at_ms,
                _ => now,
            };
            State::Waiting {
                next_try_ms: now + UNSURE_RETRY_MS * (1 << (tries - 1)),
                hold: Hold::Service,
                room_at_ms: None,
                unsure: Some(Unsure { tries, last_at_ms }),
            }
        }
    }
}

fn gave_up() -> State {
    State::Refused {
        why: GAVE_UP.to_string(),
        may_be_posted: true,
    }
}

fn seconds_ms(seconds: u64) -> i64 {
    i64::try_from(seconds)
        .unwrap_or(i64::MAX / 1000)
        .saturating_mul(1000)
}

fn post(state_dir: &Path, entry: &Entry, mut payload: Value) -> Result<Value, RelayFailure> {
    payload["submissionId"] = json!(entry.submission_id);
    if let Some(issue) = entry.follow_up_on {
        return post_follow_up(issue, &payload);
    }
    let issue = post_issue(&payload)?;
    let mut answer = json!({ "issueNumber": issue.number, "issueUrl": issue.url });
    if let Some(token) = &issue.follow_up_token {
        remember_follow_up_token(state_dir, issue.number, &issue.url, token);
        answer["followUpToken"] = json!(token);
    }
    Ok(answer)
}

/// Why it waits and when it goes out, as the app and the agent say it.
fn words(hold: Hold, room_at_ms: Option<i64>) -> String {
    let when = room_at_ms.map(clock).unwrap_or_default();
    match hold {
        Hold::DayFull => format!(
            "Ghostex has all the feedback it takes today, so this report waits here and goes out by itself after {when}."
        ),
        Hold::OwnDayFull => format!(
            "Your network has sent its most for today, so this report waits here and goes out by itself after {when}."
        ),
        Hold::Minute => format!(
            "Your last report only just went out, so this one waits here and goes out by itself at {when}."
        ),
        Hold::Service => "The feedback service can't be reached right now, so this report waits here and goes out by itself as soon as it can.".to_string(),
    }
}

/// `4:00 AM`, or `4:00 AM tomorrow`, in this computer's time.
fn clock(at_ms: i64) -> String {
    let Some(at) = chrono::DateTime::from_timestamp_millis(at_ms) else {
        return "midnight".to_string();
    };
    let at = at.with_timezone(&chrono::Local);
    let time = crate::clock_text::moment(&at, "{time}");
    if at.date_naive() == chrono::Local::now().date_naive() {
        time
    } else {
        format!("{time} tomorrow")
    }
}

/// Why `entry` is still here, for its row and right after Send.
fn why_waiting(entry: &Entry) -> String {
    if entry.may_be_posted() {
        return "The answer got lost, so this report may be on GitHub already. Ghostex looks by itself, and posts it only if it isn't there.".to_string();
    }
    match &entry.state {
        State::Waiting {
            hold, room_at_ms, ..
        } => words(*hold, *room_at_ms),
        _ => words(Hold::Service, None),
    }
}

fn waiting_answer(entry: &Entry) -> Value {
    let mut answer = json!({
        "waiting": true,
        "waitingId": entry.id,
        "message": format!("{} Send Bug / Feedback shows you the link then.", why_waiting(entry)),
    });
    if let State::Waiting {
        room_at_ms: Some(at),
        ..
    } = &entry.state
    {
        answer["sendsAtMs"] = json!(at);
    }
    answer
}

/// `{ reports: [{ id, title, status: waiting|sending|sent|refused, why?, issueNumber?, issueUrl?,
/// followUpOn? }] }`, the oldest first: what waits, what waited and is out, and what was refused.
pub(super) fn list(state_dir: &Path) -> Value {
    let shared = shared();
    let reports: Vec<Value> = read_all(state_dir)
        .iter()
        .filter_map(|entry| {
            let mut report = json!({ "id": entry.id, "title": entry.title });
            if let Some(issue) = entry.follow_up_on {
                report["followUpOn"] = json!(issue);
            }
            match &entry.state {
                _ if shared.running.contains(&entry.id) => report["status"] = json!("sending"),
                State::Sending { .. } | State::Waiting { .. } => {
                    report["status"] = json!("waiting");
                    report["why"] = json!(why_waiting(entry));
                }
                State::Sent { waited: false, .. } => return None,
                State::Sent { answer, .. } => {
                    report["status"] = json!("sent");
                    report["issueNumber"] = answer["issueNumber"].clone();
                    report["issueUrl"] = match &answer["commentUrl"] {
                        Value::Null => answer["issueUrl"].clone(),
                        comment => comment.clone(),
                    };
                }
                State::Refused { why, .. } => {
                    report["status"] = json!("refused");
                    report["why"] = json!(why);
                }
            }
            Some(report)
        })
        .collect();
    json!({ "reports": reports })
}

/// Clears a sent report from the list once its link was opened.
pub(super) fn dismiss(state_dir: &Path, id: &str) {
    let _guard = shared();
    let entry = read_all(state_dir).into_iter().find(|entry| entry.id == id);
    if entry.is_some_and(|entry| matches!(entry.state, State::Sent { .. })) {
        remove(state_dir, id);
    }
}

/// Takes a report out of the list, so it is not sent any more. Answers its text for whoever cancels
/// (`{ title, body, mayBePosted }`), or for one that is on GitHub already, which stays in the list,
/// `{ status: "sent", issueNumber, issueUrl }`.
pub(super) fn cancel(state_dir: &Path, id: &str) -> Result<Value, String> {
    let shared = shared();
    let Some(entry) = read_all(state_dir).into_iter().find(|entry| entry.id == id) else {
        return Err("That report isn't waiting any more.".to_string());
    };
    if shared.running.contains(id) {
        return Err("That report is being sent right now.".to_string());
    }
    if let State::Sent { answer, .. } = &entry.state {
        return Ok(json!({
            "status": "sent",
            "issueNumber": answer["issueNumber"],
            "issueUrl": answer["issueUrl"],
        }));
    }
    let request = request_file(state_dir, id);
    let kept: Value = fs::read(&request)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    // First what is sent: without it nothing can go out, whatever becomes of the entry.
    if let Err(error) = fs::remove_file(&request) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(format!(
                "That didn't work, so the report still waits. Please try again. ({error})"
            ));
        }
    }
    remove(state_dir, id);
    Ok(json!({
        "title": entry.title,
        "body": kept["body"],
        "mayBePosted": entry.may_be_posted(),
    }))
}

/// Sends what is due. Runs beside the server until it stops.
pub(crate) fn start_feedback_outbox(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(SWEEP_EVERY);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
            }
            let sweeping = state.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Some(entry) = sweep(&sweeping.paths.app_state_dir) {
                    tell(&sweeping, &entry);
                }
            })
            .await;
        }
    });
}

/// One try at most: the relay wants a pause between two posts. Answers a report that is through, one way or
/// the other. BLOCKING.
fn sweep(state_dir: &Path) -> Option<Entry> {
    if !state_dir.join(FOLDER).is_dir() || super::relay::feedback_send_blocked_reason().is_some() {
        return None;
    }
    let now = now_ms();
    let entry = {
        let mut shared = shared();
        if let Some(entry) = shared.untold.pop() {
            return Some(entry);
        }
        let mut due = None;
        remove_left_files(state_dir);
        for entry in read_all(state_dir) {
            let running = shared.running.contains(&entry.id);
            match &entry.state {
                State::Sent { at_ms, waited, .. } => {
                    let kept = if *waited {
                        SENT_KEPT_MS
                    } else {
                        SENT_AT_ONCE_KEPT_MS
                    };
                    if now - at_ms > kept {
                        remove(state_dir, &entry.id);
                    }
                }
                State::Sending { .. } if !running && due.is_none() => due = Some(entry),
                State::Waiting { next_try_ms, .. }
                    if !running && due.is_none() && *next_try_ms <= now =>
                {
                    due = Some(entry);
                }
                _ => {}
            }
        }
        let mut entry = due?;
        let unsure = entry.unsure();
        if unsure.is_some_and(|unsure| {
            unsure.tries >= MOST_UNSURE_TRIES || now - unsure.last_at_ms > UNSURE_SENT_FOR_MS
        }) {
            entry.state = gave_up();
            write(state_dir, &entry).ok()?;
            return Some(entry);
        }
        entry.state = State::Sending { at_ms: now, unsure };
        // Not written down, not sent: a stop now would otherwise look like no try at all.
        write(state_dir, &entry).ok()?;
        shared.running.insert(entry.id.clone());
        entry
    };
    let (entry, _) = attempt(state_dir, entry, None);
    matches!(
        entry.state,
        State::Sent { waited: true, .. } | State::Refused { .. }
    )
    .then_some(entry)
}

/// The bell row for a report that went out, or can't, after its sender stopped looking.
fn tell(state: &AppState, entry: &Entry) {
    use crate::notification_feed::store::{
        bounded_notification_body, insert_notification_feed_row, NewNotificationFeedRow,
        FEEDBACK_NOTIFICATION_PROJECT_ID, FEEDBACK_NOTIFICATION_SESSION_PREFIX,
        NOTIFICATION_FEED_KIND_CUSTOM,
    };
    let name = &entry.title;
    let (title, body) = match &entry.state {
        State::Sent { answer, .. } => {
            let number = answer["issueNumber"].as_u64().unwrap_or_default();
            let link = answer["commentUrl"]
                .as_str()
                .or(answer["issueUrl"].as_str());
            (
                "Your feedback is on GitHub".to_string(),
                format!(
                    "\u{201c}{name}\u{201d} is issue #{number}: {}",
                    link.unwrap_or_default()
                ),
            )
        }
        State::Refused { why, .. } => (
            "Your feedback could not be sent".to_string(),
            format!("\u{201c}{name}\u{201d}: {why} Its text is in Send Bug / Feedback."),
        ),
        _ => return,
    };
    let written = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| error.to_string())
        .and_then(|db| {
            insert_notification_feed_row(
                &db,
                NewNotificationFeedRow {
                    project_id: FEEDBACK_NOTIFICATION_PROJECT_ID.to_string(),
                    session_id: format!("{FEEDBACK_NOTIFICATION_SESSION_PREFIX}{}", entry.id),
                    kind: NOTIFICATION_FEED_KIND_CUSTOM,
                    title,
                    subtitle: "Send Bug / Feedback".to_string(),
                    body: bounded_notification_body(&body),
                    agent_name: None,
                    attention_event_id: None,
                },
            )
            .map_err(|error| error.message)
        });
    match written {
        Ok(_) => crate::notification_feed::broadcast_notification_feed_changed(state),
        Err(error) => eprintln!("Could not write the bell row of a feedback report: {error}"),
    }
}

/// Texts and pictures without an entry: gxserver stopped between writing the two.
/// Runs under the lock, as every write does, so a `.tmp` it finds belongs to a write that was cut off.
fn remove_left_files(state_dir: &Path) {
    let Ok(files) = fs::read_dir(state_dir.join(FOLDER)) else {
        return;
    };
    for path in files.flatten().map(|file| file.path()) {
        // An entry that can't be read is left alone, and so is its text.
        let kind = path.extension().and_then(|kind| kind.to_str());
        let left = kind == Some("tmp")
            || (kind == Some("request") && !path.with_extension("json").exists());
        if left {
            let _ = fs::remove_file(path);
        }
    }
}

fn text_key(post: &NewPost) -> String {
    let mut hash = Sha256::new();
    hash.update(json!([post.follow_up_on, post.title]).to_string());
    for part in ["body", "images", "attachments"] {
        hash.update(post.payload[part].to_string());
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn file(state_dir: &Path, id: &str) -> PathBuf {
    state_dir.join(FOLDER).join(format!("{id}.json"))
}

/// The request itself, up to 44 MB with its pictures, so only a try reads it. It holds the text, and
/// for a follow-up the issue's key.
fn request_file(state_dir: &Path, id: &str) -> PathBuf {
    state_dir.join(FOLDER).join(format!("{id}.request"))
}

/// Every entry, the oldest first. A file that can't be read is left alone and not listed.
fn read_all(state_dir: &Path) -> Vec<Entry> {
    let Ok(files) = fs::read_dir(state_dir.join(FOLDER)) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = files
        .flatten()
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "json"))
        .filter_map(|path| serde_json::from_slice(&fs::read(path).ok()?).ok())
        .collect();
    entries.sort_by(|a, b| (a.created_at_ms, &a.id).cmp(&(b.created_at_ms, &b.id)));
    entries
}

/// The entry goes first: a request without one is never sent.
fn remove(state_dir: &Path, id: &str) {
    for path in [file(state_dir, id), request_file(state_dir, id)] {
        match fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                eprintln!("Could not remove {}: {error}", path.display());
            }
            _ => {}
        }
    }
}

fn write(state_dir: &Path, entry: &Entry) -> std::io::Result<()> {
    write_file(&file(state_dir, &entry.id), entry)
}

/// Through a temporary file, readable only by this user, and on the disk before it returns.
fn write_file(path: &Path, content: &impl Serialize) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("tmp");
    let written = write_owner_only(&temporary, &serde_json::to_vec(content)?)
        .and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        // It can hold the text and the pictures.
        let _ = fs::remove_file(&temporary);
    }
    written
}

fn write_owner_only(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut out = options.open(path)?;
    crate::platform::owner_only::restrict_file(path);
    out.write_all(bytes)?;
    out.sync_all()
}

#[cfg(test)]
#[path = "outbox_tests.rs"]
mod tests;
