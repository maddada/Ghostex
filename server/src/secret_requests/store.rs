//! The pending secret requests and their answers. A request lives in memory only: it belongs to
//! the `ghostex secret request` call that is waiting for it, so a gxserver restart ends both.
//! A saved value goes straight to an owner-only file and is never kept here, logged, or sent to
//! any client.

use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Condvar, LazyLock, Mutex, MutexGuard,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use ghostex_gx_protocol::{SecretLine, SecretLineOutcome};
use rand::Rng;
use serde::{Deserialize, Serialize};

use super::lines::ChatSecretLine;
use super::saved::{About, SavedRecord};
use crate::paths::GxserverPaths;

/// How long a request waits for the user unless the agent asks for another limit.
pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
pub(crate) const MAX_TIMEOUT: Duration = Duration::from_secs(60 * 60);
pub(crate) const MIN_TIMEOUT: Duration = Duration::from_secs(10);
/// A saved file with no keep record (written by a gxserver older than [`SecretKeep`], which promised
/// a day) is deleted this long after it was written.
const LEGACY_FILE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// A keep record whose secret file never appeared (a write that failed half way) is dropped after
/// this long; younger ones may belong to a save still being written.
const ORPHAN_RECORD_TTL: Duration = Duration::from_secs(60 * 60);
const KEEP_RECORD_SUFFIX: &str = ".keep";
/// The waiting CLI asks again at least this often; a request nobody has asked about for longer
/// belongs to an agent that was interrupted or killed, and its card closes.
pub(crate) const HEARTBEAT_GRACE: Duration = Duration::from_secs(75);
/// A reply gives the agent at least this long to act on it and ask again before the card times out.
const AFTER_REPLY: Duration = Duration::from_secs(10 * 60);
/// Answered requests stay listed this long so a second client sees the card close, not vanish
/// mid-typing without a word.
const ANSWERED_LINGER: Duration = Duration::from_secs(30);
const MAX_LABEL_CHARS: usize = 120;
const MAX_REASON_CHARS: usize = 1000;
const MAX_REPLY_CHARS: usize = 4000;
const MAX_PLACEHOLDER_CHARS: usize = 120;
pub(crate) const MAX_SECRET_BYTES: usize = 64 * 1024;
const MAX_PENDING_PER_SESSION: usize = 4;
/// How long a saved answer is handed back, without a new card, to the same session (or to a thread
/// of the coordinator that got it) asking again for the same label.
pub(crate) const SAVED_REUSE_WINDOW: Duration = Duration::from_secs(60 * 60);
const FILES_DIR: &str = "secret-requests";

/// How long a saved secret's file is kept, picked on the card.
///
/// CDXC:Secrets 2026-12-05 DECISION:
/// User: "lets please make it not save for 24h by default. let the user pick, but by default make it save without expiry but user can pick to save for 1 week or 1 month if they want from dropdown in the card". Supersedes the fixed 24 hour lifetime. The card's Keep dropdown sends `answer.keep` (the chosen duration or `always`); an answer without it (an older phone or app) keeps the file with no expiry. The lifetime is recorded next to the file (`<id>.keep`) and the sweep deletes the file only when that record says it expired; a file with no record came from an older gxserver and keeps its day.
/// SEE-ALSO: packages/gx-chat-core/src/extras/secret_requests.rs (the choices and their words), apps/desktop/src/app/native_chat/secret_request.rs and apps/mobile/app/src/chat/native/cards/SecretRequestCard.tsx (the two dropdowns).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SecretKeep {
    #[default]
    Always,
    Hour,
    Day,
    ThreeDays,
    Week,
    Month,
}

impl SecretKeep {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "always" => Some(Self::Always),
            "hour" => Some(Self::Hour),
            "day" => Some(Self::Day),
            "threeDays" => Some(Self::ThreeDays),
            "week" => Some(Self::Week),
            "month" => Some(Self::Month),
            _ => None,
        }
    }

    fn lifetime(self) -> Option<Duration> {
        match self {
            Self::Always => None,
            Self::Hour => Some(Duration::from_secs(60 * 60)),
            Self::Day => Some(Duration::from_secs(24 * 60 * 60)),
            Self::ThreeDays => Some(Duration::from_secs(3 * 24 * 60 * 60)),
            Self::Week => Some(Duration::from_secs(7 * 24 * 60 * 60)),
            Self::Month => Some(Duration::from_secs(30 * 24 * 60 * 60)),
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::Hour => "hour",
            Self::Day => "day",
            Self::ThreeDays => "threeDays",
            Self::Week => "week",
            Self::Month => "month",
        }
    }
}

/// What `<id>.keep` records beside a saved file: the choice and when the file goes (`None`: never).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "DiskKeep", into = "DiskKeep")]
pub(crate) struct KeepRecord {
    pub(crate) keep: SecretKeep,
    pub(crate) expires_at_ms: Option<i64>,
}

/// CDXC:Secrets 2027-01-02 WHY:
/// After a downgrade, an unknown `keep` makes the old sweeper skip the entire record.
/// It uses only `expiresAtMs` for deletion. Give it a known timed tag and store the precise choice separately.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskKeep {
    keep: SecretKeep,
    #[serde(skip_serializing_if = "Option::is_none")]
    exact_keep: Option<SecretKeep>,
    expires_at_ms: Option<i64>,
}

impl From<KeepRecord> for DiskKeep {
    fn from(record: KeepRecord) -> Self {
        let short = matches!(
            record.keep,
            SecretKeep::Hour | SecretKeep::Day | SecretKeep::ThreeDays
        );
        Self {
            keep: if short { SecretKeep::Week } else { record.keep },
            exact_keep: short.then_some(record.keep),
            expires_at_ms: record.expires_at_ms,
        }
    }
}

impl From<DiskKeep> for KeepRecord {
    fn from(record: DiskKeep) -> Self {
        Self {
            keep: record.exact_keep.unwrap_or(record.keep),
            expires_at_ms: record.expires_at_ms,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SecretRequestStatus {
    Pending,
    Saved,
    Declined,
    TimedOut,
    Cancelled,
}

/// The coordinator chat this worker thread's secret card also appears in, so the user can answer
/// it right on the main thread without jumping to the worker thread.
///
/// CDXC:Secrets 2026-12-16 DECISION:
/// User: "please make cards that appear in one of the worker threads actually get forwarded and
/// appear on the main thread" (after Project Management Coordinator told them to open the worker
/// thread from the sidebar to type a password into its secret card). A worker thread's open and
/// lingering secret requests now ride in its coordinator chat's `secretRequests` with additive
/// `fromThread*` fields, and `answerSecretRequest` accepts the owner's answer from either the
/// worker chat or its coordinator chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ForwardedSecretTarget {
    pub(crate) coordinator_project_id: String,
    pub(crate) coordinator_session_id: String,
    pub(crate) thread_title: String,
    pub(crate) global_ref: String,
    /// When the user dismissed it there: it waits on in the thread's own chat, unanswered
    /// (CDXC:Coordinators 2026-12-27 in coordinators/dismissed_cards.rs).
    pub(crate) dismissed_at_ms: Option<i64>,
}

#[derive(Clone, Debug)]
struct SecretRequest {
    id: String,
    project_id: String,
    session_id: String,
    forwarded_to: Option<ForwardedSecretTarget>,
    label: String,
    reason: String,
    placeholder: Option<String>,
    accepts_reference: bool,
    created_at_ms: i64,
    expires_at_ms: i64,
    last_heard_ms: i64,
    status: SecretRequestStatus,
    answered_at_ms: Option<i64>,
    file: Option<PathBuf>,
    /// How long the saved file is kept, once saved.
    kept: Option<KeepRecord>,
    /// The user closed the saved card: no chat lists it any more, though the waiting CLI can
    /// still collect its file.
    dismissed: bool,
    /// The newest words the user wrote back, for the card.
    last_reply: Option<String>,
    /// Those words on their way to the agent, and whether a waiting CLI took them. They stay after
    /// that for a CLI that lost its connection, until the agent asks again.
    reply_out: Option<String>,
    reply_handed: bool,
    /// The user wrote back, and no CLI has waited since: the agent reads the reply and asks again,
    /// so its silence does not close the card.
    asks_again: bool,
    /// A CLI got the answer.
    collected: bool,
}

impl SecretRequest {
    /// Saved or declined while the agent was off reading a reply, and it has not heard of it yet.
    fn answered_unheard(&self) -> bool {
        matches!(
            self.status,
            SecretRequestStatus::Saved | SecretRequestStatus::Declined
        ) && self.asks_again
            && !self.collected
    }

    fn declined_unheard(&self) -> bool {
        self.status == SecretRequestStatus::Declined && self.answered_unheard()
    }
}

/// What a chat client draws: never the value, never the file path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SecretRequestView {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) placeholder: Option<String>,
    pub(crate) status: SecretRequestStatus,
    pub(crate) created_at_ms: i64,
    pub(crate) expires_at_ms: i64,
    /// A 1Password provider was set up when the agent asked, so the card may say an `op://`
    /// reference works too.
    pub(crate) accepts_reference: bool,
    /// A saved card the user may close (`answer` with [`SecretAnswer::Dismiss`]); clients that
    /// do not know the field show no close button, which is how a newer client knows an older
    /// gxserver cannot close one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) dismissible: bool,
    /// This gxserver keeps the file for the time the card picks (`answer.keep`); a client that sees
    /// no field is talking to an older gxserver that deletes it after a day, and shows no choice.
    pub(crate) keep_choice: bool,
    /// A saved request's choice, so the card can say how long it is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) keep: Option<SecretKeep>,
    /// This gxserver takes `answer: {type: "reply", text}` for the open card; a client that sees no
    /// field is talking to an older gxserver and offers no Reply.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) can_reply: bool,
    /// What the user last wrote back about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) last_reply: Option<String>,
    /// Set when this card is forwarded onto a coordinator's main chat from one of its worker
    /// threads. Additive: older clients (v11.2.1+ phones) ignore these and still render and answer
    /// the card directly on the main thread.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) from_thread_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) from_project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) from_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) from_global_ref: Option<String>,
    /// The coordinator's chat can put this card away without answering it (`put_away`), and when
    /// the user did.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) can_dismiss: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dismissed_at_ms: Option<i64>,
}

/// What the waiting CLI gets back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WaitOutcome {
    pub(crate) status: SecretRequestStatus,
    pub(crate) file: Option<PathBuf>,
    pub(crate) kept: Option<KeepRecord>,
    /// The user wrote back; the request is still open.
    pub(crate) reply: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SecretRequestError {
    Invalid(&'static str),
    NotFound,
    AlreadyAnswered,
    Ended,
    TooMany,
    StoreFailed,
}

impl SecretRequestError {
    pub(crate) fn message(&self) -> &'static str {
        match self {
            Self::Invalid(message) => message,
            Self::NotFound => "This secret request no longer exists.",
            Self::AlreadyAnswered => "This secret request was already answered.",
            Self::Ended => "The agent that asked stopped waiting, so this secret was not saved.",
            Self::TooMany => "This session already has several secret requests waiting. Answer or decline those first.",
            Self::StoreFailed => "Could not save the secret privately. Try again.",
        }
    }
}

pub(crate) struct NewSecretRequest {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) forwarded_to: Option<ForwardedSecretTarget>,
    pub(crate) label: String,
    pub(crate) reason: String,
    pub(crate) placeholder: Option<String>,
    pub(crate) accepts_reference: bool,
    pub(crate) timeout: Duration,
    /// `--ask-again`: the saved answer was wrong, so a recent one for this label is not reused.
    pub(crate) ask_again: bool,
}

/// What [`create`] did: a new card, or an existing answer or card for the same ask.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CreatedSecretRequest {
    pub(crate) id: String,
    pub(crate) reused: Option<SecretReuse>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SecretReuse {
    /// A card for this label was already open for this session; the call waits on that one.
    Pending,
    /// The user answered this label recently; the request is already saved with that file.
    Saved { saved_at_ms: i64 },
}

impl SecretReuse {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Saved { .. } => "saved",
        }
    }
}

/// A saved answer, remembered in memory for [`SAVED_REUSE_WINDOW`] so the same ask gets it back.
#[derive(Clone, Debug)]
struct RecentSave {
    project_id: String,
    session_id: String,
    label_key: String,
    file: PathBuf,
    kept: KeepRecord,
    saved_at_ms: i64,
    /// The chats that already have a "used again" line for this answer: one each, however often
    /// the agent asks.
    reuse_lines: Vec<String>,
}

/// Labels match whatever their case and spacing.
fn label_key(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(crate) enum SecretAnswer {
    Save(String, SecretKeep),
    Decline,
    /// Closes a saved card on every client.
    Dismiss,
}

#[derive(Default)]
struct Registry {
    requests: HashMap<String, SecretRequest>,
    recent_saves: Vec<RecentSave>,
    /// The transcript lines of requests that ended, until `lines::record_finished` stores them.
    lines: Vec<ChatSecretLine>,
}

/// Queues the transcript line of a request that ended: in the chat that asked and, when its card
/// was forwarded, in its coordinator's chat too.
///
/// CDXC:Secrets 2026-12-22 WHY:
/// The line goes where the card was. The user mostly answers a worker's card in the coordinator's chat, so without a line there it would just vanish from under their hands; the asking chat keeps the line because that is whose agent got the answer.
fn queue_lines(lines: &mut Vec<ChatSecretLine>, request: &SecretRequest, at_ms: i64) {
    let outcome = match request.status {
        SecretRequestStatus::Pending => return,
        SecretRequestStatus::Saved => SecretLineOutcome::Saved,
        SecretRequestStatus::Declined => SecretLineOutcome::Declined,
        SecretRequestStatus::TimedOut => SecretLineOutcome::Expired,
        SecretRequestStatus::Cancelled => SecretLineOutcome::Withdrawn,
    };
    let asking = (request.project_id.as_str(), request.session_id.as_str());
    let coordinator = request.forwarded_to.as_ref().map(|target| {
        (
            target.coordinator_project_id.as_str(),
            target.coordinator_session_id.as_str(),
        )
    });
    for (project_id, session_id) in std::iter::once(asking).chain(coordinator) {
        lines.push(chat_line(
            project_id,
            session_id,
            &request.label,
            outcome,
            at_ms,
        ));
    }
}

fn chat_line(
    project_id: &str,
    session_id: &str,
    label: &str,
    outcome: SecretLineOutcome,
    at_ms: i64,
) -> ChatSecretLine {
    ChatSecretLine {
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
        line: SecretLine {
            id: random_id(),
            label: label.split_whitespace().collect::<Vec<_>>().join(" "),
            outcome,
            at_ms,
        },
    }
}

/// Takes the lines waiting to be stored.
pub(crate) fn take_lines() -> Vec<ChatSecretLine> {
    std::mem::take(&mut registry().lines)
}

/// Queues lines that could not be stored again, ahead of any newer ones.
pub(crate) fn put_lines_back(mut lines: Vec<ChatSecretLine>) {
    let mut registry = registry();
    lines.append(&mut registry.lines);
    registry.lines = lines;
}

static REGISTRY: LazyLock<(Mutex<Registry>, Condvar)> =
    LazyLock::new(|| (Mutex::new(Registry::default()), Condvar::new()));

static SECRET_REQUESTS_GEN: AtomicU64 = AtomicU64::new(1);

/// Monotonic in-process generation bumped whenever pending secret requests or their coordinator
/// put-away/repoint state change in memory.
pub(crate) fn generation() -> u64 {
    SECRET_REQUESTS_GEN.load(Ordering::Acquire)
}

fn bump_generation() {
    SECRET_REQUESTS_GEN.fetch_add(1, Ordering::AcqRel);
}

fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

fn random_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn clean_text(value: &str, max_chars: usize) -> String {
    let collapsed: String = value
        .chars()
        .map(|ch| {
            if ch.is_control() && ch != '\n' {
                ' '
            } else {
                ch
            }
        })
        .collect();
    collapsed.trim().chars().take(max_chars).collect()
}

/// Ends requests nobody waits for any more; returns whether anything changed.
fn settle(registry: &mut Registry, now: i64) -> bool {
    let mut changed = false;
    let Registry {
        requests, lines, ..
    } = registry;
    requests.retain(|_, request| {
        if request.status == SecretRequestStatus::Pending {
            if now >= request.expires_at_ms {
                request.status = SecretRequestStatus::TimedOut;
                request.answered_at_ms = Some(now);
                queue_lines(lines, request, now);
                changed = true;
            } else if !request.asks_again
                && now - request.last_heard_ms > HEARTBEAT_GRACE.as_millis() as i64
            {
                request.status = SecretRequestStatus::Cancelled;
                request.answered_at_ms = Some(now);
                queue_lines(lines, request, now);
                changed = true;
            }
        }
        let keep = request.status == SecretRequestStatus::Pending
            || request
                .answered_at_ms
                .is_some_and(|at| now - at <= ANSWERED_LINGER.as_millis() as i64)
            // An answered request the CLI has not collected yet stays until its own deadline.
            || ((request.status == SecretRequestStatus::Saved || request.declined_unheard())
                && now < request.expires_at_ms);
        if !keep {
            changed = true;
        }
        keep
    });
    registry
        .recent_saves
        .retain(|save| now - save.saved_at_ms <= SAVED_REUSE_WINDOW.as_millis() as i64);
    if changed {
        bump_generation();
    }
    changed
}

/// The newest saved answer the asking session may have again: its own, or its coordinator's in
/// the same project, for the same label, while the file is still there and not past its keep time.
fn reusable_save<'a>(
    registry: &'a Registry,
    input: &NewSecretRequest,
    label_key: &str,
    now: i64,
) -> Option<&'a RecentSave> {
    let coordinator = input
        .forwarded_to
        .as_ref()
        .filter(|target| target.coordinator_project_id == input.project_id)
        .map(|target| target.coordinator_session_id.as_str());
    registry
        .recent_saves
        .iter()
        .filter(|save| save.label_key == label_key && save.project_id == input.project_id)
        .filter(|save| {
            save.session_id == input.session_id || Some(save.session_id.as_str()) == coordinator
        })
        .filter(|save| save.kept.expires_at_ms.is_none_or(|at| now < at))
        .filter(|save| save.file.is_file())
        .max_by_key(|save| save.saved_at_ms)
}

/// Opens a card, unless the same session already has one open for this label (it waits on that
/// one) or the user answered this label for it, or for its coordinator, within
/// [`SAVED_REUSE_WINDOW`] (the request is saved at once with that file, and no card shows).
///
/// CDXC:Secrets 2026-12-22 DECISION:
/// User (W812), after answering two identical "Demo Platform Admin login" cards from one thread, which had stopped its own waiting `ghostex secret request` and run it again: "When the same session asks for a secret with the same label while an earlier one is still pending, reuse the pending card instead of making a new one. Whoever is waiting gets the same answer. If the same label was already answered recently by that session (or by its coordinator for the same project), return the saved file instead of asking again, when that's safe." `--ask-again` (`askAgain`) skips the saved answer when it was wrong.
pub(crate) fn create(input: NewSecretRequest) -> Result<CreatedSecretRequest, SecretRequestError> {
    let label = clean_text(&input.label, MAX_LABEL_CHARS);
    if label.is_empty() {
        return Err(SecretRequestError::Invalid(
            "Say what you need with --label, e.g. --label \"Cloudflare API token\".",
        ));
    }
    let reason = clean_text(&input.reason, MAX_REASON_CHARS);
    if reason.is_empty() {
        return Err(SecretRequestError::Invalid(
            "Say what it is for and where the user gets it with --reason.",
        ));
    }
    let placeholder = input
        .placeholder
        .as_deref()
        .map(|value| clean_text(value, MAX_PLACEHOLDER_CHARS))
        .filter(|value| !value.is_empty());
    let timeout = input.timeout.clamp(MIN_TIMEOUT, MAX_TIMEOUT);
    let now = now_ms();
    let mut registry = registry();
    settle(&mut registry, now);
    let key = label_key(&label);
    let deadline = now + timeout.as_millis() as i64;
    if let Some(open) = registry.requests.values_mut().find(|request| {
        (request.status == SecretRequestStatus::Pending || request.answered_unheard())
            && request.project_id == input.project_id
            && request.session_id == input.session_id
            && label_key(&request.label) == key
    }) {
        // The earlier caller may be gone (stopped or killed); this one keeps the card alive.
        open.last_heard_ms = now;
        open.expires_at_ms = open.expires_at_ms.max(deadline);
        // Back after the user's reply: the card says what the agent says now, which is where it
        // answers them ("where do I find this?").
        if open.asks_again {
            open.reason = reason;
            open.placeholder = placeholder;
        }
        if open.reply_handed {
            open.reply_out = None;
            open.reply_handed = false;
        }
        return Ok(CreatedSecretRequest {
            id: open.id.clone(),
            reused: Some(SecretReuse::Pending),
        });
    }
    let reuse = (!input.ask_again)
        .then(|| reusable_save(&registry, &input, &key, now))
        .flatten()
        .map(|save| (save.file.clone(), save.kept, save.saved_at_ms));
    if let Some((file, kept, saved_at_ms)) = reuse {
        let id = random_id();
        let chat = format!("{}/{}", input.project_id, input.session_id);
        let Registry {
            recent_saves,
            lines,
            ..
        } = &mut *registry;
        if let Some(save) = recent_saves
            .iter_mut()
            .find(|save| save.file == file && !save.reuse_lines.contains(&chat))
        {
            save.reuse_lines.push(chat);
            lines.push(chat_line(
                &input.project_id,
                &input.session_id,
                &label,
                SecretLineOutcome::Reused,
                now,
            ));
        }
        registry.requests.insert(
            id.clone(),
            SecretRequest {
                id: id.clone(),
                project_id: input.project_id,
                session_id: input.session_id,
                forwarded_to: input.forwarded_to,
                label,
                reason,
                placeholder,
                accepts_reference: input.accepts_reference,
                created_at_ms: now,
                expires_at_ms: deadline,
                last_heard_ms: now,
                status: SecretRequestStatus::Saved,
                answered_at_ms: Some(now),
                file: Some(file),
                kept: Some(kept),
                // No card: only the waiting CLI collects it.
                dismissed: true,
                last_reply: None,
                reply_out: None,
                reply_handed: false,
                asks_again: false,
                collected: false,
            },
        );
        return Ok(CreatedSecretRequest {
            id,
            reused: Some(SecretReuse::Saved { saved_at_ms }),
        });
    }
    let waiting = registry
        .requests
        .values()
        .filter(|request| {
            request.status == SecretRequestStatus::Pending
                && request.project_id == input.project_id
                && request.session_id == input.session_id
        })
        .count();
    if waiting >= MAX_PENDING_PER_SESSION {
        return Err(SecretRequestError::TooMany);
    }
    let id = random_id();
    registry.requests.insert(
        id.clone(),
        SecretRequest {
            id: id.clone(),
            project_id: input.project_id,
            session_id: input.session_id,
            forwarded_to: input.forwarded_to,
            label,
            reason,
            placeholder,
            accepts_reference: input.accepts_reference,
            created_at_ms: now,
            expires_at_ms: now + timeout.as_millis() as i64,
            last_heard_ms: now,
            status: SecretRequestStatus::Pending,
            answered_at_ms: None,
            file: None,
            kept: None,
            dismissed: false,
            last_reply: None,
            reply_out: None,
            reply_handed: false,
            asks_again: false,
            collected: false,
        },
    );
    bump_generation();
    Ok(CreatedSecretRequest { id, reused: None })
}

/// The session `id` belongs to and, when forwarded from a worker thread, its coordinator chat.
pub(crate) fn sessions_of(id: &str) -> Option<((String, String), Option<(String, String)>)> {
    registry().requests.get(id).map(|request| {
        (
            (request.project_id.clone(), request.session_id.clone()),
            request.forwarded_to.as_ref().map(|target| {
                (
                    target.coordinator_project_id.clone(),
                    target.coordinator_session_id.clone(),
                )
            }),
        )
    })
}

/// Updates any active forwarded request when a closed coordinator is restored onto a new session.
pub(crate) fn repoint_coordinator(
    from_project: &str,
    from_session: &str,
    to_project: &str,
    to_session: &str,
) -> bool {
    let mut registry = registry();
    let mut moved = false;
    for request in registry.requests.values_mut() {
        if let Some(target) = request.forwarded_to.as_mut() {
            if target.coordinator_project_id == from_project
                && target.coordinator_session_id == from_session
            {
                target.coordinator_project_id = to_project.to_string();
                target.coordinator_session_id = to_session.to_string();
                moved = true;
            }
        }
    }
    if moved {
        bump_generation();
    }
    moved
}

fn view_of(
    request: &SecretRequest,
    forwarded: Option<&ForwardedSecretTarget>,
) -> SecretRequestView {
    SecretRequestView {
        id: request.id.clone(),
        label: request.label.clone(),
        reason: request.reason.clone(),
        placeholder: request.placeholder.clone(),
        status: request.status,
        created_at_ms: request.created_at_ms,
        expires_at_ms: request.expires_at_ms,
        accepts_reference: request.accepts_reference,
        dismissible: request.status == SecretRequestStatus::Saved,
        keep_choice: true,
        keep: request.kept.map(|kept| kept.keep),
        can_reply: request.status == SecretRequestStatus::Pending,
        last_reply: request.last_reply.clone(),
        from_thread_title: forwarded.map(|target| target.thread_title.clone()),
        from_project_id: forwarded.map(|_| request.project_id.clone()),
        from_session_id: forwarded.map(|_| request.session_id.clone()),
        from_global_ref: forwarded
            .map(|target| target.global_ref.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        can_dismiss: forwarded.is_some() && request.status == SecretRequestStatus::Pending,
        dismissed_at_ms: forwarded.and_then(|target| target.dismissed_at_ms),
    }
}

/// Puts the open request `id` away in the coordinator's chat it is forwarded to, or back. `false`
/// when no such request waits there. It stays open and unanswered: the thread's own chat keeps it.
pub(crate) fn put_away(id: &str, coordinator: &(String, String), away: bool) -> bool {
    let mut registry = registry();
    if settle(&mut registry, now_ms()) {
        REGISTRY.1.notify_all();
    }
    let Some(target) = registry
        .requests
        .get_mut(id)
        .filter(|request| request.status == SecretRequestStatus::Pending)
        .and_then(|request| request.forwarded_to.as_mut())
        .filter(|target| {
            target.coordinator_project_id == coordinator.0
                && target.coordinator_session_id == coordinator.1
        })
    else {
        return false;
    };
    target.dismissed_at_ms = away.then(now_ms);
    bump_generation();
    true
}

/// Whether the user dismissed the request in the coordinator's chat it shows in.
pub(crate) fn is_put_away(id: &str) -> bool {
    (registry().requests.get(id))
        .and_then(|request| request.forwarded_to.as_ref())
        .is_some_and(|target| target.dismissed_at_ms.is_some())
}

/// The requests a session's chat shows, oldest first: its own requests plus any open or lingering
/// requests forwarded from its open worker threads.
pub(crate) fn list_for_session(project_id: &str, session_id: &str) -> Vec<SecretRequestView> {
    let now = now_ms();
    let mut registry = registry();
    if settle(&mut registry, now) {
        REGISTRY.1.notify_all();
    }
    let mut views: Vec<SecretRequestView> = registry
        .requests
        .values()
        .filter(|request| !request.dismissed)
        .filter(|request| {
            !request.declined_unheard()
                || request
                    .answered_at_ms
                    .is_some_and(|at| now - at <= ANSWERED_LINGER.as_millis() as i64)
        })
        .filter_map(|request| {
            if request.project_id == project_id && request.session_id == session_id {
                Some(view_of(request, None))
            } else if let Some(target) = request.forwarded_to.as_ref().filter(|target| {
                target.coordinator_project_id == project_id
                    && target.coordinator_session_id == session_id
            }) {
                Some(view_of(request, Some(target)))
            } else {
                None
            }
        })
        .collect();
    views.sort_by(|left, right| {
        left.created_at_ms
            .cmp(&right.created_at_ms)
            .then_with(|| left.id.cmp(&right.id))
    });
    views
}

/// Pending secret requests owned directly by `(project_id, session_id)` (never forwarded ones),
/// oldest first. Used by thread wait classification, sidebar attention and coordinator reports.
pub(crate) fn pending_for_session(project_id: &str, session_id: &str) -> Vec<SecretRequestView> {
    let mut registry = registry();
    if settle(&mut registry, now_ms()) {
        REGISTRY.1.notify_all();
    }
    let mut views: Vec<SecretRequestView> = registry
        .requests
        .values()
        .filter(|request| {
            request.status == SecretRequestStatus::Pending
                && request.project_id == project_id
                && request.session_id == session_id
        })
        .map(|request| view_of(request, None))
        .collect();
    views.sort_by(|left, right| {
        left.created_at_ms
            .cmp(&right.created_at_ms)
            .then_with(|| left.id.cmp(&right.id))
    });
    views
}

/// Whether `(project_id, session_id)` itself currently has a pending secret request.
pub(crate) fn has_pending_for_session(project_id: &str, session_id: &str) -> bool {
    let mut registry = registry();
    if settle(&mut registry, now_ms()) {
        REGISTRY.1.notify_all();
    }
    registry.requests.values().any(|request| {
        request.status == SecretRequestStatus::Pending
            && request.project_id == project_id
            && request.session_id == session_id
    })
}

/// Whether any session on this computer currently has a pending secret request.
pub(crate) fn has_any_pending() -> bool {
    let mut registry = registry();
    if settle(&mut registry, now_ms()) {
        REGISTRY.1.notify_all();
    }
    registry
        .requests
        .values()
        .any(|request| request.status == SecretRequestStatus::Pending)
}

/// Records the user's answer. A saved value is written to its private file before the request is
/// marked saved, so the waiting CLI never sees "saved" without a file to read.
pub(crate) fn answer(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    id: &str,
    answer: SecretAnswer,
) -> Result<(), SecretRequestError> {
    let now = now_ms();
    let mut registry = registry();
    settle(&mut registry, now);
    let request = registry
        .requests
        .get_mut(id)
        .filter(|request| request.project_id == project_id && request.session_id == session_id)
        .ok_or(SecretRequestError::NotFound)?;
    if let SecretAnswer::Dismiss = answer {
        // Only a saved card closes this way; an open one is answered, the others leave alone.
        if request.status != SecretRequestStatus::Saved {
            return Err(SecretRequestError::Invalid(
                "Only a saved secret's card can be closed.",
            ));
        }
        request.dismissed = true;
        return Ok(());
    }
    match request.status {
        SecretRequestStatus::Pending => {}
        SecretRequestStatus::Saved | SecretRequestStatus::Declined => {
            return Err(SecretRequestError::AlreadyAnswered)
        }
        SecretRequestStatus::TimedOut | SecretRequestStatus::Cancelled => {
            return Err(SecretRequestError::Ended)
        }
    }
    let mut remembered = None;
    match answer {
        SecretAnswer::Decline => {
            request.status = SecretRequestStatus::Declined;
        }
        SecretAnswer::Save(value, keep) => {
            let about = About {
                label: request.label.clone(),
                reason: request.reason.clone(),
                project_id: request.project_id.clone(),
                session_id: request.session_id.clone(),
                saved_at_ms: now,
            };
            let (file, kept) = save_file(paths, &request.id, &value, keep, about)?;
            remembered = Some(RecentSave {
                project_id: request.project_id.clone(),
                session_id: request.session_id.clone(),
                label_key: label_key(&request.label),
                file: file.clone(),
                kept,
                saved_at_ms: now,
                reuse_lines: Vec::new(),
            });
            request.file = Some(file);
            request.kept = Some(kept);
            request.status = SecretRequestStatus::Saved;
        }
        SecretAnswer::Dismiss => {}
    }
    request.answered_at_ms = Some(now);
    let Registry {
        requests,
        recent_saves,
        lines,
    } = &mut *registry;
    if let Some(request) = requests.get(id) {
        queue_lines(lines, request, now);
    }
    recent_saves.extend(remembered);
    bump_generation();
    drop(registry);
    REGISTRY.1.notify_all();
    Ok(())
}

/// The user wrote back about an open request: it stays open, and the agent's waiting CLI gets the
/// words (`wait` with `takes_reply`), or [`take_unheard_reply`] does when none is there to.
pub(crate) fn reply(
    project_id: &str,
    session_id: &str,
    id: &str,
    text: &str,
) -> Result<(), SecretRequestError> {
    let text = clean_text(text, MAX_REPLY_CHARS);
    if text.is_empty() {
        return Err(SecretRequestError::Invalid("Write a reply first."));
    }
    let now = now_ms();
    let mut registry = registry();
    settle(&mut registry, now);
    let request = registry
        .requests
        .get_mut(id)
        .filter(|request| request.project_id == project_id && request.session_id == session_id)
        .ok_or(SecretRequestError::NotFound)?;
    match request.status {
        SecretRequestStatus::Pending => {}
        SecretRequestStatus::Saved | SecretRequestStatus::Declined => {
            return Err(SecretRequestError::AlreadyAnswered)
        }
        SecretRequestStatus::TimedOut | SecretRequestStatus::Cancelled => {
            return Err(SecretRequestError::Ended)
        }
    }
    request.expires_at_ms = request
        .expires_at_ms
        .max(now + AFTER_REPLY.as_millis() as i64);
    request.last_reply = Some(text.clone());
    // One still on its way to the agent goes with this one.
    let earlier = request.reply_out.take().filter(|_| !request.reply_handed);
    request.reply_out =
        Some(earlier.map_or(text.clone(), |earlier| format!("{earlier}\n\n{text}")));
    request.reply_handed = false;
    request.asks_again = true;
    drop(registry);
    REGISTRY.1.notify_all();
    Ok(())
}

/// The label and the words of a reply no waiting CLI took, once.
pub(crate) fn take_unheard_reply(id: &str) -> Option<(String, String)> {
    let mut registry = registry();
    let request = registry.requests.get_mut(id)?;
    if request.reply_handed {
        return None;
    }
    let text = request.reply_out.take()?;
    Some((request.label.clone(), text))
}

/// Puts back what [`take_unheard_reply`] gave when it did not reach the agent.
pub(crate) fn return_unheard_reply(id: &str, text: String) {
    if let Some(request) = registry().requests.get_mut(id) {
        let later = request.reply_out.take();
        request.reply_out = Some(later.map_or(text.clone(), |later| format!("{text}\n\n{later}")));
        request.reply_handed = false;
    }
    REGISTRY.1.notify_all();
}

/// The label of a request that was saved or declined while its agent was off reading a reply, and
/// how it ended, as long as no CLI has come back for it.
pub(crate) fn unheard_answer(id: &str) -> Option<(String, SecretRequestStatus)> {
    let registry = registry();
    let request = registry.requests.get(id)?;
    request
        .answered_unheard()
        .then(|| (request.label.clone(), request.status))
}

/// Waits up to `max_wait` for an answer and counts as the CLI still being there. A saved
/// request's file goes to every wait for 30 seconds after the first one gets it, then the request
/// is dropped; `caller_waiting` going false (the HTTP call that asked is gone) returns without
/// handing anything over. `takes_reply`: the CLI knows what to do with the user's reply, and gets it
/// with the request still pending.
///
/// CDXC:Secrets 2026-11-30 WHY:
/// The review of #913 found a secret saved right after the agent's CLI was killed went to nobody: the dead CLI's last wait was still parked here, took the file's path when the save woke it and sent it to a closed connection, so the agent's next wait got "saved" with no file. A wait now hands over only while its caller is still waiting, and the path stays on the request, so a CLI that retries after a dropped connection gets it again.
pub(crate) fn wait(
    id: &str,
    max_wait: Duration,
    takes_reply: bool,
    caller_waiting: &AtomicBool,
) -> Result<WaitOutcome, SecretRequestError> {
    let deadline = std::time::Instant::now() + max_wait;
    let mut guard = registry();
    loop {
        let pending = WaitOutcome {
            status: SecretRequestStatus::Pending,
            file: None,
            kept: None,
            reply: None,
        };
        if !caller_waiting.load(Ordering::SeqCst) {
            return Ok(pending);
        }
        let now = now_ms();
        settle(&mut guard, now);
        let request = guard
            .requests
            .get_mut(id)
            .ok_or(SecretRequestError::NotFound)?;
        request.last_heard_ms = now;
        if request.status != SecretRequestStatus::Pending {
            request.collected = true;
            if request.status == SecretRequestStatus::Saved {
                // Collected: it now only lingers so other clients see the card close, and a CLI
                // that lost this reply can ask again.
                request.expires_at_ms = request
                    .expires_at_ms
                    .min(now + ANSWERED_LINGER.as_millis() as i64);
            }
            return Ok(WaitOutcome {
                status: request.status,
                file: request.file.clone(),
                kept: request.kept,
                reply: None,
            });
        }
        if let Some(text) = request.reply_out.as_ref().filter(|_| takes_reply) {
            request.reply_handed = true;
            return Ok(WaitOutcome {
                reply: Some(text.clone()),
                ..pending
            });
        }
        request.asks_again = false;
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Ok(pending);
        }
        let until_expiry = Duration::from_millis((request.expires_at_ms - now).max(0) as u64);
        let (next, _) = REGISTRY
            .1
            .wait_timeout(guard, left.min(until_expiry).max(Duration::from_millis(10)))
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard = next;
    }
}

/// Wakes every parked [`wait`], so one whose caller went away returns.
pub(crate) fn wake_waiters() {
    REGISTRY.1.notify_all();
}

/// The CLI gave up (Ctrl+C); the card closes.
pub(crate) fn cancel(id: &str) -> bool {
    let mut registry = registry();
    let Registry {
        requests, lines, ..
    } = &mut *registry;
    let Some(request) = requests.get_mut(id) else {
        return false;
    };
    if request.status != SecretRequestStatus::Pending {
        return false;
    }
    request.status = SecretRequestStatus::Cancelled;
    let now = now_ms();
    request.answered_at_ms = Some(now);
    queue_lines(lines, request, now);
    bump_generation();
    drop(registry);
    REGISTRY.1.notify_all();
    true
}

pub(crate) fn files_dir(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join(FILES_DIR)
}

/// An attachment has no waiting agent or public request row. The id and location
/// are always chosen here, never taken from the name or the caller.
pub(crate) fn attach(
    paths: &GxserverPaths,
    value: &str,
    keep: SecretKeep,
    mut about: About,
) -> Result<PathBuf, SecretRequestError> {
    about.saved_at_ms = now_ms();
    about.label = clean_text(&about.label, MAX_LABEL_CHARS);
    save_file(paths, &random_id(), value, keep, about).map(|(file, _)| file)
}

/// A label and a reason as a card would keep them.
pub(super) fn clean_about(label: &str, reason: &str) -> (String, String) {
    (
        clean_text(label, MAX_LABEL_CHARS),
        clean_text(reason, MAX_REASON_CHARS),
    )
}

pub(super) fn written_at_ms(file: &Path) -> i64 {
    fs::metadata(file)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_millis() as i64)
}

fn save_file(
    paths: &GxserverPaths,
    id: &str,
    value: &str,
    keep: SecretKeep,
    about: About,
) -> Result<(PathBuf, KeepRecord), SecretRequestError> {
    if value.trim().is_empty() {
        return Err(SecretRequestError::Invalid("Enter the secret, or decline."));
    }
    if value.len() > MAX_SECRET_BYTES {
        return Err(SecretRequestError::Invalid(
            "That is too long for a key or a token.",
        ));
    }
    let kept = KeepRecord {
        keep,
        expires_at_ms: keep
            .lifetime()
            .map(|lifetime| about.saved_at_ms + lifetime.as_millis() as i64),
    };
    let record = SavedRecord {
        kept,
        about: Some(about),
    };
    let file = write_private_file(&files_dir(paths), id, value, &record)
        .map_err(|_| SecretRequestError::StoreFailed)?;

    Ok((file, kept))
}

/// Writes `value` to `<dir>/<id>` and how long it is kept and what for to `<dir>/<id>.keep`: the folder is 0700,
/// the files 0600 and created fresh, never through an existing path. Expired files are swept first.
/// The record goes first, so the sweep never finds the secret without it.
fn write_private_file(
    dir: &Path,
    id: &str,
    value: &str,
    record: &SavedRecord,
) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    crate::platform::owner_only::restrict_dir_or_fail(dir).map_err(std::io::Error::other)?;
    sweep_expired_files(dir);
    let record_file = dir.join(format!("{id}{KEEP_RECORD_SUFFIX}"));
    write_saved_record(dir, id, record)?;
    let file = dir.join(id);
    if let Err(error) = write_fresh(dir, id, value.as_bytes()) {
        let _ = fs::remove_file(&record_file);
        return Err(error);
    }
    Ok(file)
}

pub(super) fn write_saved_record(
    dir: &Path,
    id: &str,
    record: &SavedRecord,
) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(record).map_err(std::io::Error::other)?;
    write_fresh(dir, &format!("{id}{KEEP_RECORD_SUFFIX}"), &bytes)
}

/// Writes `bytes` to `<dir>/<name>` through a fresh owner-only `<name>.<random>.partial`: two that name
/// one secret at the same moment never write into each other's file.
fn write_fresh(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let file = dir.join(name);
    let once = uuid::Uuid::new_v4().simple().to_string();
    let partial = dir.join(format!("{name}.{}.partial", &once[..8]));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = (|| {
        let mut handle = options.open(&partial)?;
        crate::platform::owner_only::restrict_file(&partial);
        handle.write_all(bytes)?;
        handle.sync_all()?;
        fs::rename(&partial, &file)
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&partial);
        return Err(error);
    }
    Ok(())
}

/// The kinds of file the folder holds, by name; anything else is left alone.
enum SweptName<'a> {
    /// `<id>`: a saved secret.
    Secret(&'a str),
    /// `<id>.keep`: how long that secret is kept.
    Record(&'a str),
    /// `<id>….partial`: a write that never finished.
    Partial,
}

pub(super) fn is_request_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn swept_name(name: &str) -> Option<SweptName<'_>> {
    if let Some(rest) = name.strip_suffix(".partial") {
        let id = rest.split('.').next().unwrap_or(rest);
        return is_request_id(id).then_some(SweptName::Partial);
    }
    if let Some(id) = name.strip_suffix(KEEP_RECORD_SUFFIX) {
        return is_request_id(id).then_some(SweptName::Record(id));
    }
    is_request_id(name).then_some(SweptName::Secret(name))
}

fn older_than(path: &Path, age: Duration) -> bool {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_none_or(|elapsed| elapsed > age)
}

/// The keep record of the saved file `<dir>/<id>`, if it has a readable one.
pub(crate) fn read_keep_record(dir: &Path, id: &str) -> Option<KeepRecord> {
    let bytes = fs::read(dir.join(format!("{id}{KEEP_RECORD_SUFFIX}"))).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The same record with what the secret is for.
pub(super) fn read_saved_record(dir: &Path, id: &str) -> Option<SavedRecord> {
    let bytes = fs::read(dir.join(format!("{id}{KEEP_RECORD_SUFFIX}"))).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Deletes saved files whose keep record says they expired (a file kept with no expiry stays), and
/// files with no record once they are a day old (an older gxserver wrote them and promised a day).
/// Runs before every write and when gxserver starts.
pub(crate) fn sweep_expired_files(dir: &Path) -> usize {
    sweep_at(dir, now_ms()).0
}

/// An idle server must also delete timed files. Nothing saved after this scan can
/// expire sooner than the shortest choice, so it is safe to sleep until then at most.
pub(super) fn next_sweep(dir: &Path) -> SystemTime {
    let (_, next) = sweep_at(dir, now_ms());
    UNIX_EPOCH + Duration::from_millis(next as u64)
}

pub(super) fn sweep_at(dir: &Path, now: i64) -> (usize, i64) {
    let mut next = now + 3_600_000;
    let retry = now + 60_000;
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (0, next),
        Err(_) => return (0, retry),
    };
    let mut removed = 0;
    for entry in entries {
        let Ok(entry) = entry else {
            next = next.min(retry);
            continue;
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let path = entry.path();
        let expired = match swept_name(&name) {
            None => continue,
            Some(SweptName::Secret(id)) => match read_keep_record(dir, id) {
                Some(record) => record.expires_at_ms.is_some_and(|at| {
                    if at > now {
                        next = next.min(at);
                    }
                    now >= at
                }),
                // A record that is there but can't be read says nothing about how long: keep it.
                None if dir.join(format!("{id}{KEEP_RECORD_SUFFIX}")).exists() => {
                    next = next.min(retry);
                    false
                }
                None => older_than(&path, LEGACY_FILE_TTL),
            },
            Some(SweptName::Record(id)) => {
                !dir.join(id).exists() && older_than(&path, ORPHAN_RECORD_TTL)
            }
            Some(SweptName::Partial) => older_than(&path, LEGACY_FILE_TTL),
        };
        if !expired {
            continue;
        }
        if fs::remove_file(&path).is_err() {
            next = next.min(retry);
            continue;
        }
        removed += 1;
        if let Some(SweptName::Secret(id)) = swept_name(&name) {
            let _ = fs::remove_file(dir.join(format!("{id}{KEEP_RECORD_SUFFIX}")));
        }
    }
    (removed, next)
}

/// The lines waiting for one session, left where they are: tests share this registry.
#[cfg(test)]
pub(crate) fn waiting_lines_for_tests(project_id: &str, session_id: &str) -> Vec<SecretLine> {
    registry()
        .lines
        .iter()
        .filter(|line| line.project_id == project_id && line.session_id == session_id)
        .map(|line| line.line.clone())
        .collect()
}

#[cfg(test)]
pub(crate) fn backdate_for_tests(id: &str, by: Duration) {
    if let Some(request) = registry().requests.get_mut(id) {
        let by = by.as_millis() as i64;
        request.last_heard_ms -= by;
        request.created_at_ms -= by;
    }
}

#[cfg(test)]
pub(crate) fn expire_for_tests(id: &str) {
    if let Some(request) = registry().requests.get_mut(id) {
        request.expires_at_ms = now_ms() - 1;
    }
}
