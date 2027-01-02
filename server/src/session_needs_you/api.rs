//! `/api/sessionNeedsYou` (the `ghostex needs-you` verbs), the user's Done, answer, Reply and
//! Dismiss from a to-do's dock row (which arrive as the coordinator ask's own call, see
//! [`route_board_answer`]), the `needsYou` key every chat frame of the session carries, and the
//! alert a turn end gives for a new to-do.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ghostex_gx_protocol::{
    answer_with_note,
    snooze::{SnoozeFor, MAX_HOURS},
    split_note,
};
use serde_json::{json, Map, Value};

use super::store::{self, NeedsYouRecord, NewItem};
use crate::domain::{DomainRepository, DomainStateError};
use crate::security::Principal;
use crate::server::{after_approval, AppState};

pub const SESSION_NEEDS_YOU_ENDPOINT: &str = "/api/sessionNeedsYou";

fn text(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

pub(super) fn bad(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message)
}

/// The frames' copy of each session's open to-dos, by `project\u{1f}session`, so a frame never
/// reads the database: loaded on a session's first frame and replaced on every write.
fn frames() -> &'static Mutex<HashMap<String, Value>> {
    static FRAMES: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();
    FRAMES.get_or_init(Default::default)
}

fn frame_key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}\u{1f}{session_id}")
}

fn remember(project_id: &str, session_id: &str, record: &NeedsYouRecord) {
    if let Ok(mut frames) = frames().lock() {
        frames.insert(
            frame_key(project_id, session_id),
            store::frame_value(record),
        );
    }
}

/// Adds `needsYou` (`{ items: [{ tag, title, detail, command, answers, askedAt }] }`) to a chat
/// frame or read result. Always present, so an empty list clears a row on every client; a client
/// from before 2026-11-16 ignores the key.
pub(crate) fn insert_needs_you(frame: &mut Map<String, Value>, project_id: &str, session_id: &str) {
    if crate::autopilot::is_supervisor_project_id(project_id) {
        frame.insert(
            "needsYou".to_string(),
            store::frame_value(&NeedsYouRecord::default()),
        );
        return;
    }
    let key = frame_key(project_id, session_id);
    let cached = frames()
        .lock()
        .ok()
        .and_then(|frames| frames.get(&key).cloned());
    let mut value = cached.unwrap_or_else(|| {
        let paths = crate::paths::get_gxserver_paths(None);
        let record = crate::storage::open_gxserver_database(&paths)
            .ok()
            .and_then(|db| {
                DomainRepository::new(&db, "")
                    .get_session(project_id, session_id)
                    .ok()
                    .flatten()
            })
            .map(|session| NeedsYouRecord::of(&session))
            .unwrap_or_default();
        let value = store::frame_value(&record);
        // A write that landed while this read the database has already put the newer rows here;
        // replacing them would keep an answered ping open in every frame until the next write.
        match frames().lock() {
            Ok(mut frames) => frames.entry(key).or_insert(value).clone(),
            Err(_) => value,
        }
    });
    let command_runs = super::runner::runs_for_session(project_id, session_id);
    if !command_runs.is_empty() {
        if let Some(obj) = value.as_object_mut() {
            obj.insert("commandRuns".to_string(), Value::Object(command_runs));
        }
    }
    if let Some(connections) =
        super::connect_watch::of_chat(project_id, session_id, &value["items"])
    {
        if let Some(obj) = value.as_object_mut() {
            obj.insert("connections".to_string(), connections);
        }
    }
    frame.insert("needsYou".to_string(), value);
}

/// The tags of the open to-dos, in memory: wakes an SSH-only long-poller when a row opens or closes.
pub(crate) fn needs_you_identity(project_id: &str, session_id: &str) -> String {
    let items = frames()
        .lock()
        .ok()
        .and_then(|frames| frames.get(&frame_key(project_id, session_id)).cloned())
        .map(|value| format!("{}{}", value["items"], value["statuses"]))
        .unwrap_or_default();
    let mut runs = super::runner::identity_for_session(project_id, session_id);
    if let Some(connections) = super::connect_watch::of_chat(project_id, session_id, &Value::Null) {
        runs.push_str(&connections.to_string());
    }
    if runs.is_empty() {
        items
    } else {
        format!("{items}#{runs}")
    }
}

/// The highest tag this session's to-dos ever took (`Q61` is 61), 0 for none, so a coordinator's
/// own asks and `ghostex coordinator next-tag` never give one of them again.
pub(crate) fn highest_tag(db: &rusqlite::Connection, key: &crate::coordinators::SessionKey) -> u64 {
    DomainRepository::new(db, "")
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()
        .map_or(0, |session| NeedsYouRecord::of(&session).last)
}

/// The tags this session's own to-dos hold, open or settled, uppercased: a work item's ask may not
/// take one of them (`item ask --tag`), nor may a Live page (visual_pages/publish.rs).
pub(crate) fn todo_tags(
    db: &rusqlite::Connection,
    key: &crate::coordinators::SessionKey,
) -> Vec<String> {
    let Some(session) = DomainRepository::new(db, "")
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()
    else {
        return Vec::new();
    };
    let record = NeedsYouRecord::of(&session);
    record
        .open
        .iter()
        .map(|item| item.tag.to_ascii_uppercase())
        .chain(
            record
                .settled
                .iter()
                .map(|item| item.tag.to_ascii_uppercase()),
        )
        .filter(|tag| !tag.is_empty())
        .collect()
}

/// Whether `tag` (`Q12`) is a to-do of `key`: `Some(false)` when still open, `Some(true)` when
/// settled, `None` when no to-do holds it.
pub(crate) fn todo_tag_state(
    db: &rusqlite::Connection,
    key: &crate::coordinators::SessionKey,
    tag: &str,
) -> Option<bool> {
    let session = DomainRepository::new(db, "")
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()?;
    let record = NeedsYouRecord::of(&session);
    if record
        .open
        .iter()
        .any(|item| item.tag.eq_ignore_ascii_case(tag))
    {
        return Some(false);
    }
    if record
        .settled
        .iter()
        .any(|item| item.tag.eq_ignore_ascii_case(tag))
    {
        return Some(true);
    }
    None
}

/// One of the session's to-dos, open or settled, as `ghostex question show` and the quote of a
/// pointed-at question read it (server/src/chat_item_quotes/question.rs).
pub(crate) struct TodoQuestion {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) command: String,
    pub(crate) answers: Vec<String>,
    pub(crate) asked_at: String,
    /// `None` while open; else answered, dismissed, done or dropped.
    pub(crate) outcome: Option<String>,
    pub(crate) answer: String,
}

/// The session's to-do with `tag`: the open one, else the latest settled one.
pub(crate) fn todo_question(
    db: &rusqlite::Connection,
    key: &crate::coordinators::SessionKey,
    tag: &str,
) -> Option<TodoQuestion> {
    let session = DomainRepository::new(db, "")
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()?;
    let record = NeedsYouRecord::of(&session);
    if let Some(item) = record
        .open
        .iter()
        .find(|item| item.tag.eq_ignore_ascii_case(tag))
    {
        return Some(TodoQuestion {
            title: item.title.clone(),
            detail: item.detail.clone(),
            command: item.command.clone(),
            answers: item.answers.clone(),
            asked_at: item.asked_at.clone(),
            outcome: None,
            answer: String::new(),
        });
    }
    let item = record.settled_of(tag)?;
    Some(TodoQuestion {
        title: item.title.clone(),
        detail: item.detail.clone(),
        command: item.command.clone(),
        answers: item.answers.clone(),
        asked_at: item.asked_at.clone(),
        outcome: Some(item.outcome.clone()),
        answer: answer_with_note(&item.answer, &item.answer_note),
    })
}

/// Gives out the session's next free question tag, one past `floor` (the highest its chat, work
/// items and to-dos use) and past every tag given out before, and keeps it taken in the to-do
/// counter (`last`), so no other caller gets it: `ghostex coordinator next-tag` asked by a
/// coordinator and its threads at once never answer the same tag.
pub(crate) fn reserve_tag(
    db: &rusqlite::Connection,
    key: &crate::coordinators::SessionKey,
    floor: u64,
) -> Result<u64, DomainStateError> {
    debug_assert!(
        db.is_autocommit(),
        "reserve_tag must acquire store::write_lock() before BEGIN IMMEDIATE; use reserve_tag_in_tx inside a write transaction"
    );
    // Read transcript-derived tag floor outside BEGIN IMMEDIATE so SQLite's write lock never
    // blocks on the per-session open-questions Ledger mutex / JSONL disk parsing.
    let chat_floor = crate::session_chat_open_questions::highest_question_tag(&key.0, &key.1);
    let lock = store::write_lock();
    crate::session_chat_queue::with_write_tx(db, |db| {
        let session = DomainRepository::new(db, "")
            .get_session(&key.0, &key.1)?
            .ok_or_else(|| bad("No such session."))?;
        let mut record = NeedsYouRecord::of(&session);
        let effective_floor = floor
            .max(chat_floor)
            .max(work_item_ask_floor(db, &key.0, &key.1));
        let number = record.last.max(effective_floor) + 1;
        record.last = number;
        let _ = &lock;
        store::write(db, &key.0, &key.1, &record)?;
        Ok(number)
    })
}

/// Like [`reserve_tag`], for callers that already hold `store::write_lock()` and an active SQLite
/// write transaction (strict canonical order: `write_lock -> presentation_event_sequence -> BEGIN
/// IMMEDIATE`). When no `sessions` row exists (e.g. an isolated unit-test database), falls back to
/// `floor + 1` while still serialized by the caller's write transaction.
pub(crate) fn reserve_tag_in_tx(
    db: &rusqlite::Connection,
    key: &crate::coordinators::SessionKey,
    floor: u64,
    _lock: &std::sync::MutexGuard<'_, ()>,
) -> Result<u64, DomainStateError> {
    debug_assert!(!db.is_autocommit());
    let Some(session) = DomainRepository::new(db, "").get_session(&key.0, &key.1)? else {
        return Ok(floor + 1);
    };
    let mut record = NeedsYouRecord::of(&session);
    let number = record.last.max(floor) + 1;
    record.last = number;
    store::write(db, &key.0, &key.1, &record)?;
    Ok(number)
}

/// Keeps the tags up to `highest` taken (a published page's questions), so a tag given out next
/// comes after them even before the chat shows the page.
pub(crate) fn hold_tags(
    db: &rusqlite::Connection,
    key: &crate::coordinators::SessionKey,
    highest: u64,
) -> Result<(), DomainStateError> {
    debug_assert!(
        db.is_autocommit(),
        "hold_tags must acquire store::write_lock() before BEGIN IMMEDIATE; use hold_tags_locked inside a write transaction"
    );
    if highest_tag(db, key) >= highest {
        return Ok(());
    }
    let lock = store::write_lock();
    hold_tags_locked(db, key, highest, &lock)
}

/// Like [`hold_tags`], for callers that already hold `store::write_lock()`. Opens a short
/// `BEGIN IMMEDIATE` write transaction only when `record.last < highest` (or reuses the caller's
/// active write transaction).
pub(crate) fn hold_tags_locked(
    db: &rusqlite::Connection,
    key: &crate::coordinators::SessionKey,
    highest: u64,
    _lock: &std::sync::MutexGuard<'_, ()>,
) -> Result<(), DomainStateError> {
    if highest_tag(db, key) >= highest {
        return Ok(());
    }
    crate::session_chat_queue::with_write_tx(db, |db| {
        let Some(session) = DomainRepository::new(db, "").get_session(&key.0, &key.1)? else {
            return Ok(());
        };
        let mut record = NeedsYouRecord::of(&session);
        if record.last >= highest {
            return Ok(());
        }
        record.last = highest;
        store::write(db, &key.0, &key.1, &record)?;
        Ok(())
    })
}

/// Who may keep a session's to-dos: the session's own agent, or the CLI in the user's own terminal
/// (the token file, the desktop's owner session) naming it with `--session`. Any other session,
/// a connected computer, a phone, a guest or an extension may not.
pub(crate) fn require_writer(
    caller: &Principal,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    match caller {
        Principal::Session {
            project_id: own_project,
            session_id: own_session,
            ..
        } if own_project == project_id && own_session == session_id => Ok(()),
        Principal::LocalAgent | Principal::Owner { .. } => Ok(()),
        _ => Err(DomainStateError {
            code: "forbidden",
            message: "Only the agent of that session can keep its to-dos for the user.".to_string(),
        }),
    }
}

pub(super) fn session_of(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> Result<Value, DomainStateError> {
    repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| bad("No such session."))
}

/// Highest `Q<n>` tag currently recorded on a coordinator's SQLite work items. Pure SQLite read
/// (safe inside `BEGIN IMMEDIATE` without touching the transcript-parsing `Ledger` mutex).
fn work_item_ask_floor(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> u64 {
    let key = (project_id.to_string(), session_id.to_string());
    crate::coordinators::list_work_items(db, &key)
        .unwrap_or_default()
        .iter()
        .flat_map(|item| item.asks.iter())
        .filter_map(|ask| ask.tag.strip_prefix('Q')?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
}

/// The highest question tag this chat, its page and its work items hold.
pub(super) fn tag_floor(db: &rusqlite::Connection, key: &crate::coordinators::SessionKey) -> u64 {
    crate::session_chat_open_questions::highest_question_tag(&key.0, &key.1)
        .max(work_item_ask_floor(db, &key.0, &key.1))
}

fn item_json(item: &store::NeedsYouItem) -> Value {
    let mut value = json!({
        "tag": item.tag,
        "title": item.title,
        "detail": item.detail,
        "command": item.command,
        "answers": item.answers,
        "askedAt": item.asked_at,
    });
    if !item.recommended.is_empty() {
        value["recommended"] = json!(item.recommended);
    }
    if !item.answer_details.is_empty() {
        value["answerDetails"] = json!(item.answer_details);
    }
    if store::is_snooze_active(item.snoozed_until.as_deref()) {
        if let Some(until) = &item.snoozed_until {
            value["snoozedUntil"] = json!(until);
        }
    }
    if store::is_reminder(item) {
        value["reminder"] = json!(true);
    }
    if item.holds {
        value["holds"] = json!(true);
    }
    if let Some(window) = item
        .screen_target
        .as_ref()
        .and_then(super::window::item_window_json)
    {
        value["window"] = window;
    }
    value
}

/// `/api/sessionNeedsYou {projectId, sessionId, op}`: `add` (`title`, `detail`, `command`,
/// `answers`, optional server-verified `--window`), `list` (`all` for the settled ones too),
/// `done` or `drop` (`tag`).
pub(crate) fn handle_needs_you_request_with_window(
    state: &AppState,
    caller: &Principal,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    resolved_window: Option<crate::notification_feed::screen_target::ScreenTarget>,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = (text(params, "projectId"), text(params, "sessionId"));
    if project_id.is_empty() || session_id.is_empty() {
        return Err(bad("projectId and sessionId are required."));
    }
    require_writer(caller, &project_id, &session_id)?;
    let op = text(params, "op");
    if matches!(op.as_str(), "add" | "connect" | "status")
        && crate::autopilot::is_supervisor_project_id(&project_id)
    {
        return Err(bad(crate::autopilot::NOBODY_READS_THIS_CHAT));
    }
    let key = (project_id.clone(), session_id.clone());
    let thread = super::thread::coordinator_of(db, &key);
    match op.as_str() {
        "connect" => super::connect::handle(state, db, repository, params),
        "add" => {
            if let Some(refusal) = super::connect::words_refusal(
                db,
                &text(params, "title"),
                &text(params, "detail"),
                &text(params, "command"),
            ) {
                return Err(bad(refusal));
            }
            let new = NewItem {
                title: text(params, "title"),
                detail: text(params, "detail"),
                command: text(params, "command"),
                answers: params
                    .get("answers")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
                recommended: text(params, "recommended"),
                answer_details: params
                    .get("answerDetails")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
                free_text: params.get("freeText").and_then(Value::as_bool) == Some(true),
                holds: params.get("holds").and_then(Value::as_bool) == Some(true),
                screen_target: resolved_window,
            }
            .checked()?;
            if let Some(refusal) =
                crate::coordinators::waiting_page_refusal(&state.paths.root_dir, &new.detail)
            {
                return Err(bad(refusal));
            }
            add_checked(state, db, repository, &key, thread, new)
        }
        "status" => {
            // A to-do style status: it asks nothing, so a thread's goes straight onto its
            // coordinator's own record (named by the thread), never onto a work item as an ask.
            // Reported automation runs forward statuses onto their live Report-to target (#1459).
            let (owner, from_thread) = match &thread {
                Some(thread) => {
                    let name = repository
                        .get_session(&project_id, &session_id)?
                        .and_then(|session| {
                            session
                                .get("title")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .unwrap_or_default();
                    (thread.coordinator_key(), name)
                }
                None => {
                    let forwarded = repository
                        .get_session(&project_id, &session_id)?
                        .and_then(|session| crate::automations::automation_reports_to_of(&session))
                        .filter(|target| {
                            (target.project_id != project_id || target.session_id != session_id)
                                && crate::automations::live_session_title(
                                    repository,
                                    &target.project_id,
                                    &target.session_id,
                                )
                                .is_some()
                        });
                    match forwarded {
                        Some(target) => (
                            (target.project_id, target.session_id),
                            format!("Automation: {}", target.automation_name),
                        ),
                        None => (key.clone(), String::new()),
                    }
                }
            };
            let kind = text(params, "kind");
            if kind.eq_ignore_ascii_case("suggestion") {
                return super::suggestions::post(
                    state,
                    db,
                    repository,
                    params,
                    &owner,
                    &key,
                    &from_thread,
                );
            }
            // A pull request known to be ready asks at once, with the chat's next question tag.
            if !super::review::pull_requests_of([text(params, "link").as_str()]).is_empty() {
                crate::session_chat_open_questions::read_up_to_date(
                    state, db, repository, &owner.0, &owner.1,
                );
            }
            let _lock = store::write_lock();
            let review = super::review::what_to_check(params.get("review"))?;
            let look_only = params.get("lookOnly").and_then(Value::as_bool) == Some(true);
            let checkpoint = params.get("checkpoint").and_then(Value::as_bool) == Some(true);
            let title = text(params, "title");
            // CDXC:Coordinators 2026-12-12 DECISION (Q1105-Q1107 `server-completion-gate`,
            // `explicit-milestone-only`):
            // While a worker thread's attached work item (or its multi-step parent / shared R#
            // group) is still open, `needs-you status` (without `--checkpoint`) updates In
            // progress silently instead of dropping a mid-step Seen card into Inbox > Finished.
            if let Some(ref thread) = thread {
                if !checkpoint {
                    if let Ok(all_items) = crate::coordinators::list_work_items(db, &owner) {
                        if let Some(reason) = crate::coordinators::thread_midstep_hold_reason(
                            &all_items,
                            &project_id,
                            &session_id,
                        ) {
                            let detail = text(params, "detail");
                            let line = if title.trim().is_empty() {
                                detail.trim().to_string()
                            } else {
                                title.trim().to_string()
                            };
                            if !line.is_empty() {
                                let _ = crate::coordinators::set_thread_progress_line(
                                    db, &owner, &key, &line,
                                );
                            }
                            let label = if from_thread.is_empty() {
                                thread.session_id.as_str()
                            } else {
                                from_thread.as_str()
                            };
                            crate::coordinators::record_coordinator_digest(
                                db,
                                &owner,
                                &format!(
                                    "Thread \"{label}\" mid-step update kept in In progress ({reason}): \"{title}\""
                                ),
                            );
                            return Ok(json!({
                                "heldMidstep": true,
                                "reason": reason,
                                "title": title,
                                "status": false,
                                "coordinator": true,
                            }));
                        }
                    }
                }
            }
            // Everything an agent sends here is for the user and shows on the card at once
            // (gx-chat-core extras/inbox_statuses.rs `words_of` has the user's decision): `--details`
            // joins the detail, so an app or phone that still folds it shows it too.
            let detail = [text(params, "detail"), text(params, "details")]
                .into_iter()
                .filter(|words| !words.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            let availability = text(params, "availability");
            let link_raw = text(params, "link");
            let action = parse_status_action_link(&link_raw);
            let (record, note) = crate::session_chat_queue::with_write_tx(db, |db| {
                let tx_repo = DomainRepository::new(db, repository.server_id.as_str());
                let session = session_of(&tx_repo, &owner.0, &owner.1)?;
                let mut record = NeedsYouRecord::of(&session);
                let mut note = record.add_status_with_kind(
                    &title,
                    &detail,
                    &from_thread,
                    &crate::coordinators::now_iso(),
                    &kind,
                )?;
                if !availability.is_empty() || action.is_some() || review.is_some() {
                    if let Some(stored) = record.statuses.iter_mut().find(|s| s.id == note.id) {
                        if !availability.is_empty() {
                            stored.availability = availability.clone();
                            note.availability = availability.clone();
                        }
                        if let Some(act) = action.clone() {
                            stored.action = Some(act.clone());
                            stored.pull_requests =
                                super::review::pull_requests_of([act.url.as_str()]);
                            note.action = Some(act);
                        }
                        stored.review = review.clone().unwrap_or_default();
                        stored.look_only = look_only;
                        super::review::settle_why(stored);
                        note.review_why = stored.review_why.clone();
                        note.pull_requests = stored.pull_requests.clone();
                    }
                }
                if thread.is_some() {
                    if let Some(stored) = record.statuses.iter_mut().find(|s| s.id == note.id) {
                        stored.thread_ref = format!("{project_id}:{session_id}");
                    }
                }
                if !note.pull_requests.is_empty() {
                    super::merge_asks::settle(db, &owner, &mut record);
                }
                super::news::note(db, &owner, &mut record, &note.id);
                store::write(db, &owner.0, &owner.1, &record)?;
                Ok((record, note))
            })?;
            changed(state, db, repository, &owner.0, &owner.1, &record);
            let sender = thread.as_ref().map(|_| crate::coordinators::NewsSender {
                thread: from_thread.clone(),
                thread_ref: format!("{project_id}:{session_id}"),
            });
            crate::coordinators::note_answer_line(
                db,
                &owner,
                &note.id,
                &note.title,
                sender.unwrap_or_default(),
            );
            drop(_lock);
            if !note.pull_requests.is_empty() {
                super::merge_asks::alert(state, repository, &owner);
            }
            if !note.review_why.is_empty() {
                crate::achievements::note(state, "for-your-eyes");
            }
            if let Some(thread) = &thread {
                crate::coordinators::note_thread_status_posted(&key, &note.title);
                let label = if from_thread.is_empty() {
                    thread.session_id.as_str()
                } else {
                    from_thread.as_str()
                };
                crate::coordinators::record_coordinator_digest(
                    db,
                    &owner,
                    &format!(
                        "Thread \"{label}\" posted status {}: \"{}\"",
                        note.id, note.title
                    ),
                );
            }
            Ok(json!({
                "id": note.id,
                "title": note.title,
                "kind": note.kind,
                "review": !note.review_why.is_empty(),
                "awaitsPullRequest": super::review::awaits_pull_request(&note),
                "lookOnly": look_only,
                "status": true,
                "coordinator": thread.is_some(),
            }))
        }
        "list" => {
            if let Some(thread) = thread {
                return Ok(json!({
                    "items": super::thread::list_for_thread(db, &thread)?,
                    "coordinator": true,
                }));
            }
            let session = session_of(repository, &project_id, &session_id)?;
            let record = NeedsYouRecord::of(&session);
            // Q678: also report open Live pages (marking unpasted ones), forms, and coordinator
            // work-item asks as additive arrays so `ghostex needs-you list` matches Needs you.
            let removed = crate::session_chat_open_questions::removed_ids(&session);
            let later = crate::session_chat_open_questions::later_ids(&session);
            let mut pages: Vec<Value> = Vec::new();
            let mut forms: Vec<Value> = Vec::new();
            for asker in
                crate::session_chat_open_questions::open_askers(state, &project_id, &session_id)
            {
                if removed.iter().any(|id| id == &asker.id)
                    || later.iter().any(|id| id == &asker.id)
                {
                    continue;
                }
                match asker.kind {
                    ghostex_gx_chat_core::transcript::open_questions::AskerKind::Page => {
                        let summary = crate::visual_pages::published_page_summary(
                            &state.paths.root_dir,
                            &asker.id,
                            &project_id,
                            &session_id,
                        );
                        if summary.as_ref().is_some_and(|s| s.retired || s.answered) {
                            continue;
                        }
                        let title = summary
                            .as_ref()
                            .map(|s| s.title.clone())
                            .or_else(|| {
                                crate::visual_pages::page_questions(
                                    &state.paths.root_dir,
                                    &asker.id,
                                )
                                .map(|(title, _)| title)
                            })
                            .unwrap_or_else(|| "Live page".to_string());
                        let awaits_seen = summary.as_ref().is_some_and(|s| s.awaits_seen);
                        let is_v2 = crate::coordinators::is_coordinator_v2(
                            db,
                            &(project_id.clone(), session_id.clone()),
                        );
                        let mut page_row = json!({
                            "id": asker.id,
                            "title": title,
                            "tags": asker.waiting_tags(),
                            "questions": asker.count(),
                            "unpasted": asker.unpasted_published && !is_v2,
                            "awaitsSeen": awaits_seen,
                        });
                        if let Some(from_thread) =
                            summary.as_ref().and_then(|s| s.from_thread.as_ref())
                        {
                            page_row["fromThread"] = from_thread.clone();
                        }
                        pages.push(page_row);
                    }
                    ghostex_gx_chat_core::transcript::open_questions::AskerKind::Form => {
                        let title = asker
                            .form
                            .as_ref()
                            .map(|form| {
                                if form.questions.len() == 1 {
                                    form.questions[0].title.clone()
                                } else {
                                    form.title.clone()
                                }
                            })
                            .filter(|title| !title.trim().is_empty())
                            .unwrap_or_else(|| "Ghostex form".to_string());
                        forms.push(json!({
                            "id": asker.id,
                            "title": title,
                            "tags": asker.waiting_tags(),
                            "questions": asker.count(),
                        }));
                    }
                }
            }
            let asks: Vec<Value> = crate::coordinators::list_work_items(db, &key)
                .unwrap_or_default()
                .into_iter()
                .filter(|item| item.dropped_at.is_none())
                .flat_map(|item| {
                    let item_ref = item.reference();
                    item.asks
                        .into_iter()
                        .filter(|ask| ask.is_open())
                        .map(move |ask| {
                            json!({
                                "item": item_ref,
                                "tag": ask.tag,
                                "title": ask.text,
                                "holds": ask.holds,
                            })
                        })
                })
                .collect();
            let mut out = json!({
                "items": record.open.iter().map(item_json).collect::<Vec<_>>(),
                // The to-do style statuses the user has not marked seen yet.
                "statuses": record
                    .statuses
                    .iter()
                    .filter(|note| note.seen_at.is_empty())
                    .map(|note| {
                        let mut row = json!({ "id": note.id, "title": note.title, "sentAt": note.sent_at });
                        if !note.thread.is_empty() {
                            row["thread"] = json!(note.thread);
                        }
                        if !note.kind.is_empty() {
                            row["kind"] = json!(note.kind);
                        }
                        if !note.detail.is_empty() {
                            row["detail"] = json!(note.detail);
                        }
                        if !note.availability.is_empty() {
                            row["availability"] = json!(note.availability);
                        }
                        if !note.details.is_empty() {
                            row["details"] = json!(note.details);
                        }
                        if let Some(action) = note
                            .action
                            .as_ref()
                            .filter(|a| !a.label.trim().is_empty() && !a.url.trim().is_empty())
                        {
                            row["action"] = json!({
                                "label": action.label,
                                "url": action.url,
                            });
                        }
                        row
                    })
                    .collect::<Vec<_>>(),
                "pages": pages,
                "forms": forms,
                "asks": asks,
                "coordinator": false,
            });
            if params.get("all").and_then(Value::as_bool) == Some(true) {
                out["settled"] = json!(record.settled);
            }
            Ok(out)
        }
        "done" | "drop" => {
            let tag = text(params, "tag").to_ascii_uppercase();
            if tag.is_empty() {
                return Err(bad("Name the to-do: Q61."));
            }
            // `drop S3` takes back a to-do style status (on the coordinator's record for a thread).
            if store::is_status_reference(&tag) {
                let owner = thread
                    .as_ref()
                    .map_or_else(|| key.clone(), |thread| thread.coordinator_key());
                let _lock = store::write_lock();
                let session = session_of(repository, &owner.0, &owner.1)?;
                let mut record = NeedsYouRecord::of(&session);
                // The user's words are about what the card says now, so it stays until they went.
                if (record.statuses.iter()).any(|note| {
                    note.id.eq_ignore_ascii_case(&tag)
                        && note.is_queued()
                        && !note.comment.is_empty()
                }) {
                    return Err(bad(format!(
                        "The user queued {tag} with a comment, so it stays and goes to the agent with their words."
                    )));
                }
                let session = format!("{project_id}:{session_id}");
                match record.withdraw(&tag, &session, owner == key) {
                    None => return Err(bad(format!("{tag} is not a status of this session."))),
                    Some(false) => {
                        return Err(bad(format!(
                            "{tag} is not your suggestion, so it stays for the user."
                        )))
                    }
                    Some(true) => {}
                }
                super::merge_asks::settle(db, &owner, &mut record);
                store::write(db, &owner.0, &owner.1, &record)?;
                changed(state, db, repository, &owner.0, &owner.1, &record);
                return Ok(json!({ "tag": tag, "settled": true }));
            }
            if let Some(thread) = thread {
                let Some(item) = super::thread::settle_for_thread(db, &thread, &tag, op == "drop")?
                else {
                    return Err(bad(format!(
                        "{tag} is not an open to-do of this thread. `ghostex needs-you list` shows them."
                    )));
                };
                let coordinator = thread.coordinator_key();
                for (project_id, session_id) in
                    crate::coordinators::refresh_coordinator_panels(db, repository)
                {
                    crate::server::republish_session_chat(state, &project_id, &session_id);
                }
                let _ = crate::server::schedule_presentation_session_delta(
                    state,
                    db,
                    repository,
                    &coordinator.0,
                    &coordinator.1,
                );
                crate::notification_feed::clear_coordinator_worker_ask_if_none_open(
                    state,
                    db,
                    &coordinator,
                );
                return Ok(json!({ "tag": tag, "settled": true, "item": item }));
            }
            // Ghostex asked it, not this session, and clearing it would hide it from the user.
            if crate::accounts::reset_asks::is_question(db, &project_id, &session_id, &tag) {
                return Err(bad(format!(
                    "Ghostex asked {tag} itself, so only the user answers it or puts it away."
                )));
            }
            if after_approval::is_card(db, &project_id, &session_id, &tag) {
                return Err(bad(after_approval::ONLY_THE_USER));
            }
            if NeedsYouRecord::of(&session_of(repository, &project_id, &session_id)?)
                .is_from_autopilot(&tag)
            {
                return Err(bad(ONLY_THE_USER_ANSWERS_AUTOPILOT));
            }
            if crate::coordinators::main_import_confirm::is_pending_tag(
                db,
                &(project_id.clone(), session_id.clone()),
                &tag,
            ) {
                return Err(bad(
                    "Only the user can approve or cancel taking over another coordinator.",
                ));
            }
            {
                let _lock = store::write_lock();
                let session = session_of(repository, &project_id, &session_id)?;
                let mut record = NeedsYouRecord::of(&session);
                if record.merge_of(&tag).is_some() {
                    return Err(bad(super::merge_asks::ONLY_THE_USER));
                }
                let outcome = if op == "drop" { "dropped" } else { "done" };
                if record
                    .settle(&tag, outcome, "", &crate::coordinators::now_iso())
                    .is_none()
                {
                    let how = record
                        .settled_of(&tag)
                        .map(|settled| match settled.outcome.as_str() {
                            "answered" if !settled.answer.is_empty() => {
                                format!(" The user already answered it: {}.", settled.answer)
                            }
                            "dismissed" => " The user dismissed it.".to_string(),
                            _ => " It was already cleared.".to_string(),
                        })
                        .unwrap_or_default();
                    return Err(bad(format!("{tag} is not an open to-do.{how}")));
                }
                store::write(db, &project_id, &session_id, &record)?;
                changed(state, db, repository, &project_id, &session_id, &record);
            }
            crate::accounts::usage_warning::note_todo_settled(
                state,
                db,
                &project_id,
                &session_id,
                &tag,
            );
            Ok(json!({ "tag": tag, "settled": true }))
        }
        other => Err(bad(format!(
            "Unknown needs-you request {other}. Use add, status, list, done or drop."
        ))),
    }
}

/// A to-do Ghostex itself keeps on a session (accounts/usage_warning.rs: an account about to run
/// out, threads out of usage): its own words, so none of the checks an agent's `needs-you add`
/// gets. Returns its tag.
pub(crate) fn add_ghostex_item(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    title: &str,
    detail: &str,
) -> Result<String, DomainStateError> {
    crate::session_chat_open_questions::read_up_to_date(
        state, db, repository, project_id, session_id,
    );
    let chat_floor =
        crate::session_chat_open_questions::highest_question_tag(project_id, session_id);
    let _lock = store::write_lock();
    let (record, tag) = crate::session_chat_queue::with_write_tx(db, |db| {
        let tx_repo = DomainRepository::new(db, repository.server_id.as_str());
        let session = session_of(&tx_repo, project_id, session_id)?;
        let mut record = NeedsYouRecord::of(&session);
        let floor = chat_floor.max(work_item_ask_floor(db, project_id, session_id));
        let item = store::add(
            &mut record,
            NewItem {
                title: title.to_string(),
                detail: detail.to_string(),
                command: String::new(),
                answers: Vec::new(),
                recommended: String::new(),
                answer_details: Vec::new(),
                free_text: false,
                holds: false,
                screen_target: None,
            },
            floor,
            &crate::coordinators::now_iso(),
        )?;
        store::write(db, project_id, session_id, &record)?;
        Ok((record, item.tag))
    })?;
    changed(state, db, repository, project_id, session_id, &record);
    Ok(tag)
}

/// Files a to-do that passed [`NewItem::checked`] for the session `key`, on its coordinator's list
/// when it is a coordinator's `thread`. Returns what `needs-you add` prints.
pub(crate) fn add_checked(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &crate::coordinators::SessionKey,
    thread: Option<crate::coordinators::ThreadRecord>,
    mut new: NewItem,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = key.clone();
    if let Some(thread) = thread {
        // Its tag follows every question the coordinator's chat asked up to now.
        let coordinator = thread.coordinator_key();
        let waiting_window = new.screen_target.clone();
        crate::session_chat_open_questions::read_up_to_date(
            state,
            db,
            repository,
            &coordinator.0,
            &coordinator.1,
        );
        let holds = new.holds;
        let ask_title = new.title.clone();
        let mut added = super::thread::add_for_thread(db, repository, &thread, new)?;
        if let Some(window) = waiting_window
            .as_ref()
            .and_then(super::window::item_window_json)
        {
            added["window"] = window;
            crate::notification_feed::broadcast_notification_feed_changed(state);
        }
        let tag = added["tag"].as_str().unwrap_or_default();
        for (project_id, session_id) in
            crate::coordinators::refresh_coordinator_panels(db, repository)
        {
            crate::server::republish_session_chat(state, &project_id, &session_id);
        }
        let _ = crate::server::schedule_presentation_session_delta(
            state,
            db,
            repository,
            &coordinator.0,
            &coordinator.1,
        );
        crate::notification_feed::notify_coordinator_worker_ask(
            state,
            db,
            repository,
            &coordinator,
            key,
            tag,
            &[ask_title],
            holds,
            holds,
        );
        return Ok(added);
    }
    let caller_session = session_of(repository, &project_id, &session_id)?;
    let automation_target = reports_to(repository, &caller_session, &project_id, &session_id);
    let (owner_pid, owner_sid) = match &automation_target {
        Some(target) => {
            let prefix = format!("From automation \"{}\"", target.automation_name);
            if !new.detail.starts_with(&prefix) {
                new.detail = if new.detail.trim().is_empty() {
                    prefix
                } else {
                    format!("{prefix}. {}", new.detail.trim())
                };
            }
            (target.project_id.clone(), target.session_id.clone())
        }
        None => (project_id.clone(), session_id.clone()),
    };
    crate::session_chat_open_questions::read_up_to_date(
        state, db, repository, &owner_pid, &owner_sid,
    );
    let chat_floor =
        crate::session_chat_open_questions::highest_question_tag(&owner_pid, &owner_sid);
    let _lock = store::write_lock();
    let (record, item, waiting_window, raise_now) =
        crate::session_chat_queue::with_write_tx(db, |db| {
            let tx_repo = DomainRepository::new(db, repository.server_id.as_str());
            let session = session_of(&tx_repo, &owner_pid, &owner_sid)?;
            let mut record = NeedsYouRecord::of(&session);
            let floor = chat_floor.max(work_item_ask_floor(db, &owner_pid, &owner_sid));
            let item = store::add(&mut record, new, floor, &crate::coordinators::now_iso())?;
            let is_working = session
                .pointer("/runtimeSettings/agentActivity/activity")
                .and_then(Value::as_str)
                == Some("working");
            let waiting_window = item.screen_target.clone();
            let raise_now = waiting_window.is_some() && !is_working;
            // With an unread notification nothing is raised now, so the turn's end still may.
            let unread =
                crate::notification_feed::store::latest_unread_notification_id(db, &owner_sid)
                    .ok()
                    .flatten()
                    .is_some();
            if raise_now && !unread {
                if let Some(open) = record.open.iter_mut().find(|o| o.tag == item.tag) {
                    open.notified = true;
                }
            }
            store::write(db, &owner_pid, &owner_sid, &record)?;
            Ok((record, item, waiting_window, raise_now))
        })?;
    let sync = changed_with_sync(state, db, repository, &owner_pid, &owner_sid, &record);
    if raise_now && !sync.has_unread_notification {
        drop(_lock);
        super::window::maybe_notify_waiting_after_add(
            state,
            db,
            repository,
            &owner_pid,
            &owner_sid,
            &item.title,
            sync,
            raise_now,
        );
    }
    let mut reply = if let Some(target) = automation_target {
        json!({
            "tag": item.tag,
            "title": item.title,
            "coordinator": false,
            "reportedTo": {
                "projectId": target.project_id,
                "sessionId": target.session_id,
            },
        })
    } else {
        json!({ "tag": item.tag, "title": item.title, "coordinator": false })
    };
    if let Some(window) = waiting_window
        .as_ref()
        .and_then(super::window::item_window_json)
    {
        reply["window"] = window;
    }
    Ok(reply)
}

/// A question a coordinator asked with its own question tool, filed as the to-do `ghostex
/// needs-you add` would make of it: the same checks, its choices as answer buttons, and the
/// recommended one starred (coordinators/question_ping.rs). Returns its tag, or the check's refusal.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_question_item(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    title: &str,
    detail: &str,
    answers: Vec<String>,
    recommended: &str,
) -> Result<String, DomainStateError> {
    let free_text = answers.is_empty();
    let new = NewItem {
        title: title.to_string(),
        detail: store::shortened_detail(detail),
        command: String::new(),
        answers,
        recommended: recommended.to_string(),
        answer_details: Vec::new(),
        free_text,
        holds: false,
        screen_target: None,
    }
    .checked()?;
    file_question_item(state, db, repository, project_id, session_id, new)
}

/// A question Ghostex words itself around text the user is asked about (the standing-rule
/// confirmation card). Returns its tag.
///
/// CDXC:Coordinators 2026-12-19 WHY:
/// It skips `NewItem::checked`: those guards tell an agent to reword its own question, and nobody
/// can reword this one. Running them over the user's rule refused the card for any rule of about
/// 330 characters or one that mentions a Live page, so the rule stayed pending for good (#1884).
/// Agents' questions keep every guard through [`add_question_item`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_ghostex_question_item(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    title: &str,
    detail: &str,
    answers: &[&str],
    recommended: &str,
) -> Result<String, DomainStateError> {
    let new = NewItem {
        title: title.to_string(),
        detail: detail.to_string(),
        command: String::new(),
        answers: answers.iter().map(|answer| answer.to_string()).collect(),
        recommended: recommended.to_string(),
        answer_details: Vec::new(),
        free_text: false,
        holds: false,
        screen_target: None,
    };
    file_question_item(state, db, repository, project_id, session_id, new)
}

/// What an agent hears about a card Autopilot handed over (server/src/server/autopilot_ask.rs).
const ONLY_THE_USER_ANSWERS_AUTOPILOT: &str =
    "Autopilot asked the user this, so only they answer it or put it away.";

/// A question Ghostex asks for itself and acts on the answer of (accounts/reset_asks/).
pub(crate) struct GhostexQuestion {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) answers: Vec<String>,
    pub(crate) recommended: String,
    /// What each answer does, behind the "i" on its button.
    pub(crate) answer_details: std::collections::BTreeMap<String, String>,
    /// The answers that go on in the chat.
    pub(crate) opens_chat: Vec<String>,
    /// [`store::NeedsYouItem::from_autopilot`].
    pub(crate) from_autopilot: bool,
}

/// Files `question` and returns its tag. Its caller alerts the user, so the chat's next turn end
/// does not do it again.
pub(crate) fn add_ghostex_question(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    question: GhostexQuestion,
) -> Result<String, DomainStateError> {
    crate::session_chat_open_questions::read_up_to_date(
        state, db, repository, project_id, session_id,
    );
    let chat_floor =
        crate::session_chat_open_questions::highest_question_tag(project_id, session_id);
    let _lock = store::write_lock();
    let (record, tag) = crate::session_chat_queue::with_write_tx(db, |db| {
        let tx_repo = DomainRepository::new(db, repository.server_id.as_str());
        let session = session_of(&tx_repo, project_id, session_id)?;
        let mut record = NeedsYouRecord::of(&session);
        let floor = chat_floor.max(work_item_ask_floor(db, project_id, session_id));
        let new = NewItem {
            title: question.title,
            detail: question.detail,
            command: String::new(),
            answers: question.answers,
            recommended: question.recommended,
            answer_details: super::answer_details::answer_detail_params(&question.answer_details),
            free_text: false,
            holds: false,
            screen_target: None,
        };
        let item = store::add(&mut record, new, floor, &crate::coordinators::now_iso())?;
        if let Some(open) = record.open.iter_mut().find(|open| open.tag == item.tag) {
            open.opens_chat = question.opens_chat;
            open.from_autopilot = question.from_autopilot;
            open.notified = true;
        }
        store::write(db, project_id, session_id, &record)?;
        Ok((record, item.tag))
    })?;
    changed(state, db, repository, project_id, session_id, &record);
    Ok(tag)
}

fn file_question_item(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    new: NewItem,
) -> Result<String, DomainStateError> {
    crate::session_chat_open_questions::read_up_to_date(
        state, db, repository, project_id, session_id,
    );
    let chat_floor =
        crate::session_chat_open_questions::highest_question_tag(project_id, session_id);
    let _lock = store::write_lock();
    let (record, tag) = crate::session_chat_queue::with_write_tx(db, |db| {
        let tx_repo = DomainRepository::new(db, repository.server_id.as_str());
        let session = session_of(&tx_repo, project_id, session_id)?;
        let mut record = NeedsYouRecord::of(&session);
        let floor = chat_floor.max(work_item_ask_floor(db, project_id, session_id));
        let item = store::add(&mut record, new, floor, &crate::coordinators::now_iso())?;
        store::write(db, project_id, session_id, &record)?;
        Ok((record, item.tag))
    })?;
    changed(state, db, repository, project_id, session_id, &record);
    Ok(tag)
}

/// Parses an optional `--link` argument (`"<url>"` or `"<label>=<url>"`) into a single footer
/// [`store::StatusAction`] button for direct Inbox status/answer cards.
fn parse_status_action_link(raw: &str) -> Option<store::StatusAction> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let is_url = |text: &str| {
        text.starts_with("http://") || text.starts_with("https://") || text.starts_with('/')
    };
    // A plain URL may carry `=` in its query (`?return=/dashboard`): only a label that is not
    // itself a URL is split off.
    let (label, url) = if is_url(trimmed) {
        (String::new(), trimmed.to_string())
    } else if let Some((left, right)) = trimmed.split_once('=') {
        let left = left.trim();
        let right = right.trim();
        if !left.is_empty() && is_url(right) {
            (left.to_string(), right.to_string())
        } else {
            (String::new(), trimmed.to_string())
        }
    } else {
        (String::new(), trimmed.to_string())
    };
    if !is_url(&url) {
        return None;
    }
    let label = if !label.is_empty() {
        label
    } else if url.contains("/pull/") {
        url.rsplit('/')
            .next()
            .filter(|n| n.chars().all(|c| c.is_ascii_digit()))
            .map(|n| format!("Open PR #{n}"))
            .unwrap_or_else(|| "Open PR".to_string())
    } else if url.contains("/issues/") {
        url.rsplit('/')
            .next()
            .filter(|n| n.chars().all(|c| c.is_ascii_digit()))
            .map(|n| format!("Open #{n}"))
            .unwrap_or_else(|| "Open issue".to_string())
    } else if url.contains("/visual/") {
        "Open Live page".to_string()
    } else {
        "Open link".to_string()
    };
    Some(store::StatusAction { label, url })
}

/// Optional additive fields for auto-posted status cards (Q1088 availability badge, Q1089
/// text for agents and single footer action link, Q1091-Q1092 pre-seen Recent logging).
#[derive(Clone, Debug, Default)]
pub(crate) struct StatusNoteExtras {
    pub(crate) availability: String,
    pub(crate) details: String,
    pub(crate) action: Option<store::StatusAction>,
    /// When true, records the status already marked seen so it appears dimmed in Inbox > Recent
    /// with zero unread Finished card and no Seen click required (Q1091-Q1092).
    pub(crate) pre_seen: bool,
    /// When true, posts even if an earlier card has the same title: each automatic answer card is
    /// a different reply (its caller dedupes by reply), and answers that open with the same
    /// sentence get the same title.
    pub(crate) allow_same_title: bool,
    /// What the agent asked the user to check (`--review`, review.rs).
    pub(crate) review: String,
    /// It is only to look at (`--look-only`): its pull request is never asked about.
    pub(crate) look_only: bool,
    /// How much a suggestion counts (gx-protocol `suggestion_ratings`), empty when nobody said.
    pub(crate) rating: String,
    /// Every link of the finished work, whose open pull requests keep it under Review.
    pub(crate) links: Vec<String>,
}

/// Posts a silent to-do style status note (`S<n>`) directly into `session`'s Inbox Statuses
/// section (used by Coordinators v2 for completed work items and `Suggestion:` extractions).
/// Deduplicates against existing unseen/recent statuses with the same normalized title; a card
/// about a work item (`item`) only against that item's own cards, so two pieces of work with the
/// same headline ("Review finished") both reach the user (GitHub #2130).
/// The extras are its availability badge, collapsed Details Markdown, footer action link and the
/// rest of [`StatusNoteExtras`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_auto_status_note_with_extras(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    title: &str,
    detail: &str,
    thread: &str,
    kind: &str,
    item: &str,
    extras: StatusNoteExtras,
) -> Option<String> {
    let trimmed = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() {
        return None;
    }
    let clipped_title: String = if trimmed.chars().count() > 140 {
        let mut s: String = trimmed.chars().take(139).collect();
        s.push('\u{2026}');
        s
    } else {
        trimmed
    };
    let clean_detail: String = detail
        .trim()
        .replace("![", "[")
        .replace("<img", "&lt;img")
        .chars()
        .take(3_800)
        .collect();
    let clean_details: String = extras
        .details
        .trim()
        .replace("![", "[")
        .replace("<img", "&lt;img")
        .chars()
        .take(3_800)
        .collect();
    if !super::review::pull_requests_of(extras.links.iter().map(String::as_str)).is_empty() {
        crate::session_chat_open_questions::read_up_to_date(
            state, db, repository, project_id, session_id,
        );
    }
    let _lock = store::write_lock();
    let wanted = clipped_title.to_ascii_lowercase();
    let owner = (project_id.to_string(), session_id.to_string());
    let mut near = Vec::new();
    if !extras.allow_same_title {
        let session = session_of(repository, project_id, session_id).ok()?;
        let record = NeedsYouRecord::of(&session);
        let item_trimmed = item.trim();
        let same_title =
            |existing: &store::StatusNote| existing.title.trim().to_ascii_lowercase() == wanted;
        let same_work = |existing: &store::StatusNote| {
            same_title(existing) && existing.item.eq_ignore_ascii_case(item_trimmed)
        };
        let known = if item_trimmed.is_empty() {
            record.statuses.iter().any(same_title)
        } else {
            record
                .statuses
                .iter()
                .any(|existing| same_work(existing) && existing.detail == clean_detail)
        };
        if known {
            return None;
        }
        if kind == "suggestion" {
            use super::suggestions::{from_reply, FromReply};
            match from_reply(
                state,
                db,
                repository,
                &owner,
                &clipped_title,
                &clean_detail,
                &extras.rating,
            ) {
                FromReply::Card(others) => near = others,
                FromReply::Known => return None,
            }
        }
    }
    let written = crate::session_chat_queue::with_write_tx(db, |db| {
        let tx_repo = DomainRepository::new(db, repository.server_id.as_str());
        let session = session_of(&tx_repo, project_id, session_id)?;
        let mut record = NeedsYouRecord::of(&session);
        if !extras.allow_same_title {
            let item_trimmed = item.trim();
            let same_title =
                |existing: &store::StatusNote| existing.title.trim().to_ascii_lowercase() == wanted;
            let same_work = |existing: &store::StatusNote| {
                same_title(existing) && existing.item.eq_ignore_ascii_case(item_trimmed)
            };
            let known = if item_trimmed.is_empty() {
                record.statuses.iter().any(same_title)
            } else {
                record
                    .statuses
                    .iter()
                    .any(|existing| same_work(existing) && existing.detail == clean_detail)
            };
            if known {
                return Ok(None);
            }
            // The item finished again before the user read its last card: the new words replace it,
            // whatever its title says now, unless the last one still waits for the user
            // (news.rs `gives_way`).
            if !item_trimmed.is_empty() && !extras.pre_seen {
                let links =
                    super::review::pull_requests_of(extras.links.iter().map(String::as_str));
                record.statuses.retain(|existing| {
                    let replaced = same_work(existing) || existing.gives_way(item_trimmed, &links);
                    !(existing.seen_at.is_empty() && replaced)
                });
            }
        }
        let now = crate::coordinators::now_iso();
        let note = if extras.pre_seen {
            record.add_seen_status_with_kind(&clipped_title, &clean_detail, thread, &now, kind)?
        } else {
            record.add_card(&clipped_title, &clean_detail, thread, &now, kind)?
        };
        if let Some(added) = record
            .statuses
            .iter_mut()
            .find(|existing| existing.id == note.id)
        {
            added.item = item.trim().to_string();
            added.availability = extras.availability.trim().to_string();
            added.details = clean_details.clone();
            added.action = extras
                .action
                .clone()
                .filter(|a| !a.label.trim().is_empty() && !a.url.trim().is_empty());
            if added.is_suggestion() {
                let own_name = session.get("title").and_then(Value::as_str);
                added.reported_by = vec![super::suggestion_cards::Report {
                    session: format!("{project_id}:{session_id}"),
                    name: own_name.unwrap_or_default().to_string(),
                    at: now.clone(),
                    kind: added.suggestion_type.clone(),
                    priority: extras.rating.clone(),
                    ..Default::default()
                }];
                added.priority = extras.rating.clone();
            }
            added.review = extras.review.clone();
            added.pull_requests =
                super::review::pull_requests_of(extras.links.iter().map(String::as_str));
            added.look_only = extras.look_only;
            super::review::settle_why(added);
        }
        if !extras.links.is_empty() {
            super::merge_asks::settle(db, &owner, &mut record);
        }
        if !item.trim().is_empty() {
            super::news::note(db, &owner, &mut record, &note.id);
        }
        store::write(db, project_id, session_id, &record)?;
        Ok(Some((record, note)))
    })
    .ok()??;
    let (record, note) = written;
    changed(state, db, repository, project_id, session_id, &record);
    drop(_lock);
    if !extras.links.is_empty() {
        super::merge_asks::alert(state, repository, &owner);
    }
    if kind == "suggestion" && extras.rating.is_empty() {
        super::suggestion_rater::soon();
    }
    if !near.is_empty() {
        let others: Vec<String> = near
            .iter()
            .map(|(reference, title)| format!("{reference} \"{title}\""))
            .collect();
        crate::coordinators::record_coordinator_digest(
            db,
            &owner,
            &format!(
                "Your suggestion {id} is close to {}. The same thing? `ghostex coordinator suggest {id} --same <S\u{2026}>`. One fix or decision for both? `--belongs <S\u{2026}>`. Neither: leave it.",
                others.join(", "),
                id = note.id,
            ),
        );
    }
    Some(note.id)
}

/// Marks any unseen non-suggestion `StatusNote` in `(project_id, session_id)` that references
/// `page_id` (via its footer action URL, collapsed details, or body) as seen, moving stale
/// duplicate Done cards quietly into Inbox > Recent without sending a message to the agent.
///
/// CDXC:Coordinators 2026-12-12 DECISION (Q1114 `cascade-settle`):
/// After W22's S11 ("Six onboarding designs ready") lingered unread in Finished even after the
/// user answered Q24 ("Choose a look for How Ghostex works"), answering, opening, or marking a
/// Live page seen immediately settles any linked Done card into Recent.
pub(crate) fn settle_done_statuses_for_page(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    page_id: &str,
) -> usize {
    let target = page_id.trim().to_ascii_lowercase();
    if target.is_empty() {
        return 0;
    }
    let _lock = store::write_lock();
    let Ok(session) = session_of(repository, project_id, session_id) else {
        return 0;
    };
    let mut record = NeedsYouRecord::of(&session);
    let now = crate::coordinators::now_iso();
    let mut settled = 0usize;
    for note in &mut record.statuses {
        if !note.seen_at.is_empty() || note.is_suggestion() {
            continue;
        }
        let action_matches = note.action.as_ref().is_some_and(|action| {
            crate::visual_pages::page_id_of(&action.url)
                .is_some_and(|id| id.eq_ignore_ascii_case(&target))
        });
        let text_matches = action_matches
            || crate::coordinators::extract_visual_page_ids(&note.details)
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&target))
            || crate::coordinators::extract_visual_page_ids(&note.detail)
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&target));
        if text_matches {
            note.seen_at = now.clone();
            settled += 1;
        }
    }
    if settled > 0 && store::write(db, project_id, session_id, &record).is_ok() {
        changed(state, db, repository, project_id, session_id, &record);
    }
    settled
}

/// Updates an open to-do [`add_ghostex_item`] made in place, keeping its tag, ask time,
/// notification flag and snooze. Returns whether it was still open.
pub(crate) fn update_ghostex_item(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    tag: &str,
    title: &str,
    detail: &str,
) -> Result<bool, DomainStateError> {
    let _lock = store::write_lock();
    let session = session_of(repository, project_id, session_id)?;
    let mut record = NeedsYouRecord::of(&session);
    let Some(item) = record
        .open
        .iter_mut()
        .find(|item| item.tag.eq_ignore_ascii_case(tag))
    else {
        return Ok(false);
    };
    if item.title != title || item.detail != detail {
        item.title = title.to_string();
        item.detail = detail.to_string();
        store::write(db, project_id, session_id, &record)?;
        changed(state, db, repository, project_id, session_id, &record);
    }
    Ok(true)
}

/// [`update_ghostex_item`] for a question [`add_ghostex_question`] filed: its detail and answers.
pub(crate) fn update_ghostex_question(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    chat: &(String, String),
    tag: &str,
    detail: &str,
    answers: &[String],
) -> Result<bool, DomainStateError> {
    let _lock = store::write_lock();
    let session = session_of(repository, &chat.0, &chat.1)?;
    let mut record = NeedsYouRecord::of(&session);
    let Some(item) = record
        .open
        .iter_mut()
        .find(|item| item.tag.eq_ignore_ascii_case(tag))
    else {
        return Ok(false);
    };
    if item.detail != detail || item.answers != answers {
        item.detail = detail.to_string();
        item.answers = answers.to_vec();
        store::write(db, &chat.0, &chat.1, &record)?;
        changed(state, db, repository, &chat.0, &chat.1, &record);
    }
    Ok(true)
}

/// Marks the open to-dos among `tags` as reminders: work has waited a day on them
/// (coordinators/question_waits.rs).
pub(crate) fn remind_of(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    chat: &(String, String),
    tags: &std::collections::HashSet<String>,
) -> Result<(), DomainStateError> {
    let _lock = store::write_lock();
    let session = session_of(repository, &chat.0, &chat.1)?;
    let mut record = NeedsYouRecord::of(&session);
    let mut marked = false;
    for item in &mut record.open {
        if item.kind.is_empty() && tags.contains(&item.tag.to_ascii_uppercase()) {
            item.kind = store::REMINDER_KIND.to_string();
            marked = true;
        }
    }
    if marked {
        store::write(db, &chat.0, &chat.1, &record)?;
        changed(state, db, repository, &chat.0, &chat.1, &record);
    }
    Ok(())
}

/// Whether the to-do `tag` is still open on the session (the user has not pressed Done).
pub(crate) fn ghostex_item_open(session: &Value, tag: &str) -> bool {
    NeedsYouRecord::of(session)
        .open
        .iter()
        .any(|item| item.tag.eq_ignore_ascii_case(tag))
}

/// Takes a to-do [`add_ghostex_item`] made out again once what it asked is no longer needed.
pub(crate) fn drop_ghostex_item(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    tag: &str,
) -> Result<(), DomainStateError> {
    let _lock = store::write_lock();
    let session = session_of(repository, project_id, session_id)?;
    let mut record = NeedsYouRecord::of(&session);
    if record
        .settle(tag, "dropped", "", &crate::coordinators::now_iso())
        .is_some()
    {
        store::write(db, project_id, session_id, &record)?;
        changed(state, db, repository, project_id, session_id, &record);
    }
    Ok(())
}

/// The chat that gets the to-dos of an automation's run instead of the run's own chat.
pub(crate) fn reports_to(
    repository: &DomainRepository<'_>,
    session: &Value,
    project_id: &str,
    session_id: &str,
) -> Option<crate::automations::AutomationReportTarget> {
    crate::automations::automation_reports_to_of(session).filter(|target| {
        (target.project_id != project_id || target.session_id != session_id)
            && crate::automations::live_session_title(
                repository,
                &target.project_id,
                &target.session_id,
            )
            .is_some()
    })
}

/// After a write: the frames' copy, waiting-window target sync, the chat on every client,
/// and the sidebar row's count.
pub(crate) fn changed(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    record: &NeedsYouRecord,
) {
    let _ = changed_with_sync(state, db, repository, project_id, session_id, record);
}

/// After a write whose presentation delta is already handled by `presentation_write`:
/// updates the frames cache, waiting-window target sync, and open chats without acquiring
/// `presentation_event_sequence` or broadcasting a duplicate presentation delta.
pub(crate) fn changed_without_delta(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    record: &NeedsYouRecord,
) -> crate::notification_feed::screen_target::SyncResult {
    remember(project_id, session_id, record);
    crate::inbox_list::hurry();
    let sync =
        super::window::sync_after_needs_you_change(state, db, project_id, session_id, record);
    crate::server::republish_session_chat(state, project_id, session_id);
    sync
}

fn changed_with_sync(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    record: &NeedsYouRecord,
) -> crate::notification_feed::screen_target::SyncResult {
    let sync = changed_without_delta(state, db, project_id, session_id, record);
    let _ = crate::server::schedule_presentation_session_delta(
        state, db, repository, project_id, session_id,
    );
    sync
}

/// Whether `reference` names a to-do (`Q61`) rather than a work item (`W7`) or board card (`B7`).
fn is_todo_reference(reference: &str) -> bool {
    reference
        .strip_prefix(['Q', 'q'])
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// The user's answer on a to-do's dock row. The row reuses the coordinator ask's Done, answer,
/// Reply and Dismiss (gx-chat-core `coordinator_board::answer`, the desktop and phone Reply boxes),
/// which record it with `/api/coordinatorBoard {op, item, answer}` and then send its message
/// ("Q61: Done") themselves; a to-do names itself by its tag as `item`. Recorded once: a second
/// answer from any client is refused, as an ask's is. `None` when the call is not about a to-do.
///
/// CDXC:SessionChat 2026-11-16 DECISION:
/// User (Q61 "tell agent"): Done clears the to-do and sends "Q<n>: Done" to the chat, and a busy
/// agent gets it after its turn like any queued message. The message is the chat's own send, the
/// one a coordinator ask's answer uses, so it queues behind a working agent the same way.
pub(crate) fn route_board_answer(
    state: &AppState,
    endpoint_path: &str,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    owner_caller: bool,
) -> Result<Option<Value>, DomainStateError> {
    if endpoint_path == "/api/coordinatorBoard"
        && text(params, "item") == super::review::REVIEW_ITEM
    {
        return super::review::handle(state, db, repository, params, owner_caller).map(Some);
    }
    if endpoint_path == "/api/coordinatorBoard"
        && text(params, "item") == super::recent_reply::RECENT_ITEM
    {
        // The words are the user's, so no agent sends them.
        if !owner_caller {
            return Err(bad("Only the user can reply from Recent."));
        }
        return super::recent_reply::handle(state, db, repository, params).map(Some);
    }
    if endpoint_path == "/api/coordinatorBoard" && store::is_status_reference(&text(params, "item"))
    {
        return status_seen(state, db, repository, params).map(Some);
    }
    if endpoint_path != "/api/coordinatorBoard" || !is_todo_reference(&text(params, "item")) {
        return Ok(None);
    }
    let (project_id, session_id) = (text(params, "projectId"), text(params, "sessionId"));
    let tag = text(params, "item").to_ascii_uppercase();
    let op = text(params, "op");
    let answer = text(params, "answer");
    let _lock = store::write_lock();
    let session = session_of(repository, &project_id, &session_id)?;
    let mut record = NeedsYouRecord::of(&session);
    if !owner_caller
        && matches!(op.as_str(), "snooze" | "unsnooze")
        && record.merge_of(&tag).is_some()
    {
        return Err(bad(super::merge_asks::ONLY_THE_USER));
    }
    if !owner_caller
        && matches!(op.as_str(), "snooze" | "unsnooze")
        && crate::accounts::reset_asks::is_question(db, &project_id, &session_id, &tag)
    {
        return Err(bad(
            "Only the user can snooze this question about their limit resets.",
        ));
    }
    if !owner_caller
        && matches!(op.as_str(), "snooze" | "unsnooze" | "restore")
        && record.is_from_autopilot(&tag)
    {
        return Err(bad(ONLY_THE_USER_ANSWERS_AUTOPILOT));
    }
    match op.as_str() {
        "snooze" => {
            let length = match SnoozeFor::from_params(params) {
                Some(SnoozeFor::Hours(hours)) => SnoozeFor::Hours(hours.clamp(1, MAX_HOURS)),
                Some(length) => length,
                None => SnoozeFor::Hours(1),
            };
            let back = length
                .ends_at(chrono::Utc::now().timestamp_millis())
                .map_err(bad)?;
            let until = store::snooze_end_iso(back);
            // A to-do closed meanwhile (answered elsewhere, taken back) has nothing to snooze and
            // is already off the list: done, quietly (CDXC:Coordinators 2026-12-08 in `status_seen`).
            if !record.set_snoozed(&tag, Some(until.clone())) {
                return Ok(Some(
                    json!({ "item": tag, "snoozedUntil": Value::Null, "gone": true }),
                ));
            }
            store::write(db, &project_id, &session_id, &record)?;
            crate::session_snoozed_waits::wake_at(&project_id, &session_id, back);
            changed(state, db, repository, &project_id, &session_id, &record);
            crate::notification_feed::broadcast_notification_feed_changed(state);
            return Ok(Some(json!({ "item": tag, "snoozedUntil": until })));
        }
        "unsnooze" => {
            if !record.set_snoozed(&tag, None) {
                return Ok(Some(
                    json!({ "item": tag, "snoozedUntil": Value::Null, "gone": true }),
                ));
            }
            store::write(db, &project_id, &session_id, &record)?;
            changed(state, db, repository, &project_id, &session_id, &record);
            crate::notification_feed::broadcast_notification_feed_changed(state);
            return Ok(Some(json!({ "item": tag, "snoozedUntil": Value::Null })));
        }
        "restore" => {
            // Clear Inbox's Undo and Recent's Mark as unread: the to-do is open again. The agent
            // was going to be told of a Dismiss with its next message; an undone one is never
            // told.
            let settled_card = record
                .settled_of(&tag)
                .map(|s| (s.title.clone(), s.detail.clone()));
            if !owner_caller
                && settled_card
                    .as_ref()
                    .is_some_and(|(title, _)| title.trim() == "Save standing rule?")
            {
                return Err(bad(
                    "Only the user can restore a standing-rule confirmation card.",
                ));
            }
            if !owner_caller
                && (record.settled_of(&tag)).is_some_and(|settled| settled.merge.is_some())
            {
                return Err(bad(super::merge_asks::ONLY_THE_USER));
            }
            if !owner_caller
                && crate::coordinators::main_import_confirm::has_any_pending_tag(
                    db,
                    &(project_id.clone(), session_id.clone()),
                    &tag,
                )
            {
                return Err(bad(
                    "Only the user can restore a takeover confirmation card.",
                ));
            }
            if !owner_caller
                && crate::accounts::reset_asks::is_question(db, &project_id, &session_id, &tag)
            {
                return Err(bad(
                    "Only the user can take back their answer about their limit resets.",
                ));
            }
            if record
                .settled_of(&tag)
                .is_some_and(super::merge_asks::stays_done)
            {
                return Err(bad(
                    ghostex_gx_chat_core::extras::inbox_hints::STAYS_ANSWERED,
                ));
            }
            let untold = dismissed_name(&record, &tag);
            let restored = record.restore(&tag);
            if restored {
                super::merge_asks::note_restored(&mut record, &tag);
            }
            // Recent's Ask again later: open again, and put off in the same step.
            let later = params.get("later").and_then(Value::as_object);
            if let Some(length) = later.and_then(SnoozeFor::from_params).filter(|_| restored) {
                let back = length
                    .ends_at(chrono::Utc::now().timestamp_millis())
                    .map_err(bad)?;
                record.set_snoozed(&tag, Some(store::snooze_end_iso(back)));
                crate::session_snoozed_waits::wake_at(&project_id, &session_id, back);
            }
            // Its pull request may have been merged, or be asked about elsewhere, since.
            if restored && record.merge_of(&tag).is_some() {
                let key = (project_id.clone(), session_id.clone());
                super::merge_asks::settle(db, &key, &mut record);
            }
            if restored {
                store::write(db, &project_id, &session_id, &record)?;
                changed(state, db, repository, &project_id, &session_id, &record);
                crate::session_chat_dismissed::forget(db, &project_id, &session_id, &[untold]);
            }
            drop(_lock);
            if restored {
                if let Some((title, detail)) = settled_card {
                    let _ = crate::coordinators::standing_rules::restore_rejected_rule(
                        db,
                        &(project_id.clone(), session_id.clone()),
                        &tag,
                        &title,
                        &detail,
                    );
                }
                crate::accounts::usage_warning::note_todo_restored(
                    state,
                    db,
                    &project_id,
                    &session_id,
                    &tag,
                );
                crate::accounts::reset_asks::note_restored(db, &project_id, &session_id, &tag);
                crate::coordinators::main_import_confirm::restore_dismissed(
                    db,
                    &(project_id.clone(), session_id.clone()),
                    &tag,
                );
            }
            return Ok(Some(json!({ "item": tag, "restored": true })));
        }
        _ => {}
    }
    let (outcome, words) = match op.as_str() {
        "cancel" => ("dismissed", String::new()),
        "answer" | "reply" if !answer.is_empty() => ("answered", answer.clone()),
        "answer" | "reply" => return Err(bad("Say the answer.")),
        other => return Err(bad(format!("A to-do takes no {other}."))),
    };
    let coord_key = (project_id.clone(), session_id.clone());
    if outcome == "answered"
        && !owner_caller
        && crate::coordinators::standing_rules::is_pending_confirm_tag(db, &coord_key, &tag)
    {
        return Err(bad(
            "Only the user can confirm a pending standing rule. Tell them the confirmation card is waiting in chat and Inbox.",
        ));
    }
    // A question about expiring limit resets spends or drops one on its answer, so only the user
    // answers it or puts it away (accounts/reset_asks/).
    if !owner_caller && crate::accounts::reset_asks::is_question(db, &project_id, &session_id, &tag)
    {
        return Err(bad(
            "Only the user can answer this question about their limit resets. Tell them it is waiting in the Inbox.",
        ));
    }
    if !owner_caller && after_approval::is_card(db, &project_id, &session_id, &tag) {
        return Err(bad(after_approval::ONLY_THE_USER));
    }
    if !owner_caller && record.is_from_autopilot(&tag) {
        return Err(bad(ONLY_THE_USER_ANSWERS_AUTOPILOT));
    }
    if !owner_caller
        && crate::coordinators::main_import_confirm::is_pending_tag(db, &coord_key, &tag)
    {
        return Err(bad(
            "Only the user can approve taking over another coordinator. Tell them the confirmation card is waiting in chat and Inbox.",
        ));
    }
    // A Merge starts work, so no agent ever answers for the user.
    if !owner_caller && record.merge_of(&tag).is_some() {
        return Err(bad(super::merge_asks::ONLY_THE_USER));
    }
    let open_title = record
        .open
        .iter()
        .find(|item| item.tag.eq_ignore_ascii_case(&tag))
        .map(|item| item.title.clone())
        .unwrap_or_default();
    if record
        .settle(&tag, outcome, &words, &crate::coordinators::now_iso())
        .is_none()
    {
        // Mark as read on a to-do already closed is already true. An answer that came too late
        // says what the to-do holds, in the user's words, without its tag.
        if outcome == "dismissed" {
            return Ok(Some(json!({ "item": tag, "settled": true, "gone": true })));
        }
        let given = record
            .settled_of(&tag)
            .map(|settled| settled.answer.trim().to_string())
            .unwrap_or_default();
        return Err(bad(if given.is_empty() {
            "This was already answered or cleared, so your answer was not sent.".to_string()
        } else {
            format!("This was already answered ({given}), so your answer was not sent.")
        }));
    }
    let note = text(params, "note");
    record.note_last_answer(&note);
    let merge = (record.settled_of(&tag)).and_then(|settled| settled.merge.clone());
    let job = merge.as_ref().and_then(|ask| {
        super::merge_asks::note_settled(&mut record, ask, &crate::coordinators::now_iso());
        (outcome == "answered").then(|| {
            let said = super::merge_asks::message_for(&open_title, ask, &words, &note);
            super::review::queue_answer(&mut record, (&project_id, &session_id), &tag, said)
        })
    });
    store::write(db, &project_id, &session_id, &record)?;
    changed(state, db, repository, &project_id, &session_id, &record);
    // Mark as read (the to-do's Dismiss) sends the agent nothing now: its next message says so
    // (session_chat_dismissed.rs, where the user's decision lives).
    if outcome == "dismissed" {
        let name = dismissed_name(&record, &tag);
        crate::session_chat_dismissed::record(db, &project_id, &session_id, &name);
    }
    drop(_lock);
    if let Some(job) = job {
        super::review::send(job);
        // The agent hears it in gxserver's own words (merge_asks.rs), so the clients send none, and
        // one from a phone app that still does (11.2.1) is dropped.
        let echo = ghostex_gx_protocol::answer_with_note(&words, &note);
        crate::coordinators::record_forwarded_ask_echo(&coord_key, "", &tag, &echo);
        return Ok(Some(json!({
            "item": tag,
            "answered": words,
            "settled": true,
            "forwardedToThread": true,
            "noteKept": true,
        })));
    }
    crate::accounts::usage_warning::note_todo_settled(state, db, &project_id, &session_id, &tag);
    if let Some(answered) = crate::accounts::reset_asks::note_answered(
        state,
        db,
        &project_id,
        &session_id,
        &tag,
        &words,
        &note,
        owner_caller,
    ) {
        let mut reply = json!({ "item": tag, "answered": words, "settled": true });
        if answered.handled {
            // Ghostex did what it says, so the clients send Ghostex AI no message about it, and one
            // from a phone app that still does (11.2.1) is dropped.
            reply["forwardedToThread"] = json!(true);
            crate::coordinators::record_forwarded_ask_echo(
                &(project_id.clone(), session_id.clone()),
                "",
                &tag,
                &words,
            );
        }
        return Ok(Some(reply));
    }
    if let Some((rule_id, activated)) = crate::coordinators::standing_rules::handle_confirm_answer(
        db,
        &coord_key,
        &tag,
        outcome,
        &words,
        &note,
        owner_caller,
    ) {
        return Ok(Some(json!({
            "item": tag,
            "answered": words,
            "settled": true,
            "standingRuleId": rule_id,
            "standingRuleActivated": activated,
        })));
    }
    if let Some(reply) = crate::coordinators::main_import_confirm::handle_confirm_answer(
        &std::sync::Arc::new(state.clone()),
        db,
        repository,
        &coord_key,
        &tag,
        outcome,
        &words,
        owner_caller,
    )? {
        return Ok(Some(reply));
    }
    let mut reply = json!({ "item": tag, "answered": words, "settled": true });
    if outcome != "answered" || !owner_caller {
        return Ok(Some(reply));
    }
    let start_card =
        after_approval::answer_card(state, db, &project_id, &session_id, &tag, &words, &note);
    if start_card == Some(true) {
        // The coordinator hears it as its rules starting, so the clients send no message about it
        // and one from a phone app that still does (11.2.1) is dropped.
        reply["afterApprovalTriggered"] = json!(true);
        reply["forwardedToThread"] = json!(true);
        crate::coordinators::record_forwarded_ask_echo(&coord_key, "", &tag, &words);
    } else if start_card.is_none() && open_title != after_approval::CARD_TITLE {
        after_approval::note_answer(
            state,
            db,
            &project_id,
            &session_id,
            after_approval::Subject {
                reference: &tag,
                title: &open_title,
                again: "",
            },
            crate::coordinators::approval_with_note(&open_title, &words, &note),
        )
        .note_in(&mut reply);
    }
    Ok(Some(reply))
}

/// Seen on a to-do style status (`op: "seen"`, from its row's check, its card's Seen, the Statuses
/// section's Mark all read or Clear Inbox) and the Inbox toast's Undo of it (`op: "restore"`). Seen
/// tells the agent nothing now: its next message says so, as a page's Seen does
/// (session_chat_dismissed.rs); an undone Seen is never told.
fn status_seen(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = (text(params, "projectId"), text(params, "sessionId"));
    let id = text(params, "item").to_ascii_uppercase();
    let restore = match text(params, "op").as_str() {
        "seen" => false,
        "restore" => true,
        // Something on a suggestion's card is not the same: it comes out, or goes back.
        op @ ("apart" | "together") => {
            return suggestion_apart(state, db, repository, params, op == "apart");
        }
        "rate" => {
            let rating = text(params, "priority");
            return rate_suggestion(
                state,
                db,
                repository,
                (&project_id, &session_id),
                &id,
                &rating,
            );
        }
        // A suggestion's Queue it and Reply (suggestion_answers.rs); its Dismiss is Seen.
        "do" | "reply" => {
            return super::suggestion_answers::answer(state, db, repository, params);
        }
        other => return Err(bad(format!("A status takes no {other}."))),
    };
    let _lock = store::write_lock();
    let session = session_of(repository, &project_id, &session_id)?;
    let mut record = NeedsYouRecord::of(&session);
    // CDXC:Coordinators 2026-12-08 WHY: a status can be gone by the time its Seen arrives (taken back by the agent, pruned past what Recent keeps, or cleared from another device), and the user saw "S3 is not a status of this session." in red after a restart. Seen on a gone status is already true, so it answers as done and the client's list follows the next frame; an Undo of it has nothing to bring back.
    let Some(title) = record
        .statuses
        .iter()
        .find(|note| note.id.eq_ignore_ascii_case(&id))
        .map(|note| {
            note.title
                .replace('"', "'")
                .chars()
                .take(80)
                .collect::<String>()
        })
    else {
        return Ok(json!({ "item": id, "seen": !restore, "gone": true }));
    };
    // Take back on a queued one that went out meanwhile: it must not look as if it had not.
    let note = (record.statuses.iter()).find(|note| note.id.eq_ignore_ascii_case(&id));
    if restore && params.get("queued") == Some(&json!(true)) {
        let waiting = note.filter(|note| note.is_queued());
        let chat = (project_id.as_str(), session_id.as_str());
        if waiting.is_none_or(|note| super::suggestion_queue::is_going(db, chat, note)) {
            return Err(bad("It was already sent to the agent."));
        }
    }
    let was_queued = note.is_some_and(store::StatusNote::is_queued);
    let name = format!("{id} \"{}\" (status seen)", title.trim());
    let now = crate::coordinators::now_iso();
    let why = text(params, "text");
    if record.set_status_seen(&id, (!restore).then_some(now.as_str()), &why) {
        if !restore && params.get("approved") == Some(&json!(true)) {
            if let Some(note) = (record.statuses.iter_mut())
                .find(|note| note.id.eq_ignore_ascii_case(&id) && !note.is_suggestion())
            {
                note.answer = "Approved".to_string();
            }
        }
        store::write(db, &project_id, &session_id, &record)?;
        changed(state, db, repository, &project_id, &session_id, &record);
        if restore {
            crate::session_chat_dismissed::forget(db, &project_id, &session_id, &[name]);
        } else if params.get("approved") != Some(&json!(true)) {
            // An approved one is told by its own message (review.rs).
            crate::session_chat_dismissed::record(db, &project_id, &session_id, &name);
        }
    }
    let mut said = json!({ "item": id, "seen": !restore });
    if was_queued {
        super::suggestion_queue::with_queue(&mut said, db, (&project_id, &session_id));
    }
    Ok(said)
}

/// `op: "apart"` takes `report` out of suggestion card `item`, as a card of its own;
/// `op: "together"` puts suggestion `item` back on the card it was taken out of (its Undo).
fn suggestion_apart(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    apart: bool,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = (text(params, "projectId"), text(params, "sessionId"));
    let id = text(params, "item").to_ascii_uppercase();
    let _lock = store::write_lock();
    let report = text(params, "report");
    let outcome = crate::session_chat_queue::with_write_tx(db, |db| {
        let tx_repo = DomainRepository::new(db, repository.server_id.as_str());
        let session = session_of(&tx_repo, &project_id, &session_id)?;
        let mut record = NeedsYouRecord::of(&session);
        let now = crate::coordinators::now_iso();
        let changed_card = if apart {
            record.take_out(&id, &report, &now)
        } else {
            record.put_back(&id, &now)
        };
        let Some(card) = changed_card else {
            return Ok(None);
        };
        store::write(db, &project_id, &session_id, &record)?;
        Ok(Some((record, card)))
    })?;
    // Gone meanwhile (answered on another device, or taken out there): nothing left to do.
    let Some((record, card)) = outcome else {
        return Ok(json!({ "item": id, "gone": true }));
    };
    changed(state, db, repository, &project_id, &session_id, &record);
    Ok(json!({ "item": id, "card": card.id }))
}

/// The user rates suggestion `id` of `chat` `rating` (P0 to P3), and that stays: no agent changes it.
pub(crate) fn rate_suggestion(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    chat: (&str, &str),
    id: &str,
    rating: &str,
) -> Result<Value, DomainStateError> {
    let rating = ghostex_gx_protocol::suggestion_ratings::parse(rating)
        .ok_or_else(|| bad("Rate it P0, P1, P2 or P3."))?
        .id;
    let _lock = store::write_lock();
    let written = crate::session_chat_queue::with_write_tx(db, |db| {
        let tx_repo = DomainRepository::new(db, repository.server_id.as_str());
        let session = session_of(&tx_repo, chat.0, chat.1)?;
        let mut record = NeedsYouRecord::of(&session);
        // Gone meanwhile: nothing left to rate.
        let Some(note) = record.open_suggestion(id) else {
            return Ok(None);
        };
        note.rate(rating, 0, true);
        store::write(db, chat.0, chat.1, &record)?;
        Ok(Some(record))
    })?;
    let Some(record) = written else {
        return Ok(json!({ "item": id, "gone": true }));
    };
    changed(state, db, repository, chat.0, chat.1, &record);
    Ok(json!({ "item": id, "priority": rating }))
}

/// The to-dos a message answers with Reply in chat box pills (`[<title>](answering:Q61) words`,
/// gx-chat-core `questions::answer_pills`): each pill's question tags with the words after it. A
/// pill that names a work item (`W7.Q12`) is a coordinator ask's (`coordinators::chat_replies`).
pub(crate) fn todo_pill_answers(text: &str) -> Vec<(String, String)> {
    ghostex_gx_chat_core::questions::answer_pills::answers_in(text)
        .into_iter()
        .filter(|(pill, _)| pill.settles && pill.item().is_none())
        .flat_map(|(pill, words)| {
            pill.questions()
                .into_iter()
                .map(move |tag| (tag, words.clone()))
        })
        .collect()
}

/// Settles the open to-dos of this session that a message the user sent it answers with Reply in
/// chat box pills ([`todo_pill_answers`]), as the row's own Reply records them: answered, with the
/// words after the pill. Says whether any changed; a tag that is not an open to-do of this session
/// is left alone.
///
/// CDXC:SessionChat 2026-11-26 DECISION:
/// A tester (issue #771) wants to reply to a to-do in the chat, "and the to-do leaves the Inbox once
/// I send it". A Reply in chat box pill settled a coordinator's work ask (`W7.Q12`) and a chat
/// question, but a session's own to-do (`Q61`, `ghostex needs-you add`) stayed in the Inbox after
/// the message went. The coordinator, for the user: a sent `answering:Q<n>` pill for an ordinary
/// session's to-do settles that to-do, the same way W/Q asks settle.
pub(crate) fn settle_chat_answers(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    text: &str,
    pictures: usize,
) -> Result<bool, DomainStateError> {
    let answers = todo_pill_answers(text);
    if answers.is_empty() {
        return Ok(false);
    }
    let settled_tags = {
        let _lock = store::write_lock();
        let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
        let Some(session) = repository.get_session(project_id, session_id)? else {
            return Ok(false);
        };
        let mut record = NeedsYouRecord::of(&session);
        let now = crate::coordinators::now_iso();
        let mut settled_tags: Vec<(String, String)> = Vec::new();
        for (tag, words) in answers {
            // A pending main-coordinator takeover card can only be decided by clicking its
            // buttons (never silently closed by a chat reply that does not run the takeover).
            if crate::coordinators::main_import_confirm::is_pending_tag(
                db,
                &(project_id.to_string(), session_id.to_string()),
                &tag,
            ) {
                continue;
            }
            let answer = if !words.is_empty() {
                words
            } else if pictures > 0 {
                "Sent a picture".to_string()
            } else {
                "Answered in the chat".to_string()
            };
            if let Some(item) = record.settle(&tag, "answered", &answer, &now) {
                if let Some(ask) = &item.merge {
                    super::merge_asks::note_settled(&mut record, ask, &now);
                }
                settled_tags.push((tag, answer));
            }
        }
        if !settled_tags.is_empty() {
            store::write(db, project_id, session_id, &record)?;
            changed(state, db, &repository, project_id, session_id, &record);
        }
        settled_tags
    };
    for (tag, words) in &settled_tags {
        crate::accounts::usage_warning::note_todo_settled(state, db, project_id, session_id, tag);
        // Words in a message never spend a reset, whatever they say.
        let _ = crate::accounts::reset_asks::note_answered(
            state, db, project_id, session_id, tag, words, "", false,
        );
        let (answer, note) = split_note(words);
        let _ = crate::coordinators::standing_rules::handle_confirm_answer(
            db,
            &(project_id.to_string(), session_id.to_string()),
            tag,
            "answered",
            answer,
            note,
            true,
        );
    }
    Ok(!settled_tags.is_empty())
}

/// Drops any open `NeedsYouItem` on `(project_id, session_id)` (including imported inline forms)
/// whose `(tag, asked_at_ms)` matches `should_withdraw`. Returns the withdrawn tags.
pub(crate) fn withdraw_todos_with(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    should_withdraw: impl Fn(&str, Option<i64>) -> bool,
) -> Result<Vec<String>, DomainStateError> {
    let withdrawn = {
        let _lock = store::write_lock();
        let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
        let Some(session) = repository.get_session(project_id, session_id)? else {
            return Ok(Vec::new());
        };
        let mut record = NeedsYouRecord::of(&session);
        if record.open.is_empty() {
            return Ok(Vec::new());
        }
        let matching: Vec<String> = record
            .open
            .iter()
            .filter(|item| {
                // Ghostex asked it, not this session: only the user takes it off their list.
                item.merge.is_none()
                    && !crate::accounts::reset_asks::is_question(
                        db, project_id, session_id, &item.tag,
                    )
                    && !after_approval::is_card(db, project_id, session_id, &item.tag)
                    && !item.from_autopilot
                    && !crate::coordinators::main_import_confirm::is_pending_tag(
                        db,
                        &(project_id.to_string(), session_id.to_string()),
                        &item.tag,
                    )
            })
            .filter(|item| {
                let asked_ms = chrono::DateTime::parse_from_rfc3339(item.asked_at.trim())
                    .ok()
                    .map(|dt| dt.timestamp_millis());
                should_withdraw(&item.tag, asked_ms)
            })
            .map(|item| item.tag.clone())
            .collect();
        if matching.is_empty() {
            return Ok(Vec::new());
        }
        let now = crate::coordinators::now_iso();
        let mut settled = Vec::new();
        for tag in matching {
            if record.settle(&tag, "dropped", "", &now).is_some() {
                settled.push(tag);
            }
        }
        if !settled.is_empty() {
            store::write(db, project_id, session_id, &record)?;
            changed(state, db, &repository, project_id, session_id, &record);
        }
        settled
    };
    for tag in &withdrawn {
        crate::accounts::usage_warning::note_todo_settled(state, db, project_id, session_id, tag);
    }
    Ok(withdrawn)
}

/// How the agent is told of a to-do the user dismissed ("Q61 \"Sign in\" (marked read)").
fn dismissed_name(record: &NeedsYouRecord, tag: &str) -> String {
    // The agent never heard of a merge question's tag.
    if let Some((settled, ask)) =
        (record.settled_of(tag)).and_then(|settled| Some((settled, settled.merge.as_ref()?)))
    {
        return super::merge_asks::dismissed_name(&settled.title, ask);
    }
    let title: String = record
        .settled_of(tag)
        .map(|settled| settled.title.replace('"', "'").chars().take(80).collect())
        .unwrap_or_default();
    if title.trim().is_empty() {
        format!("{tag} (marked read)")
    } else {
        format!("{tag} \"{}\" (marked read)", title.trim())
    }
}

/// A turn ended (`ended_idle` when it ended without attention): the to-dos it added alert once,
/// as a turn's new open questions do (its Finished row turns into Needs input, and a turn that
/// ended idle is raised to attention). Blocking.
///
/// CDXC:Notifications 2026-11-16 DECISION:
/// User (Q63 "like question"): an open to-do counts like an open question: the pink sidebar dot,
/// and an alert on the computer and the phone under the user's Notifications settings. The count
/// is in `pendingQuestionCount`, which gxserver works out, so phones from 11.2.1 on show the dot
/// without an update.
pub(crate) fn turn_ended(state: &AppState, project_id: &str, session_id: &str, ended_idle: bool) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    if crate::coordinators::is_v1_silenced(&db, &(project_id.to_string(), session_id.to_string())) {
        return;
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let _lock = store::write_lock();
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    let mut record = NeedsYouRecord::of(&session);
    if record.open.iter().all(|item| item.notified) {
        return;
    }
    // A to-do the user snoozed before its first alert (a Ghostex-made one can be snoozed before
    // its turn ends) has been seen: it never alerts, now or when its snooze ends, as a snoozed
    // ask comes back without a sound.
    let newly: Vec<String> = record
        .open
        .iter()
        .filter(|item| !item.notified && !store::is_snooze_active(item.snoozed_until.as_deref()))
        .map(|item| item.title.clone())
        .collect();
    for item in &mut record.open {
        item.notified = true;
    }
    if store::write(&db, project_id, session_id, &record).is_err() {
        return;
    }
    remember(project_id, session_id, &record);
    if newly.is_empty() {
        return;
    }
    let body = match newly.as_slice() {
        [one] => format!("{}: {one}", super::INBOX_FULL_NAME),
        [first, rest @ ..] => format!(
            "{} {} in {}: {first}",
            rest.len() + 1,
            super::ASKS_GROUP_NAME.to_ascii_lowercase(),
            super::INBOX_FULL_NAME
        ),
        [] => return,
    };
    crate::session_chat_open_questions::notify_waiting(
        state,
        &db,
        &repository,
        project_id,
        session_id,
        &body,
        ended_idle,
    );
}
