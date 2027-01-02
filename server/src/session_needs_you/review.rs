//! The Inbox's Review section on gxserver's side: which statuses need the user's eyes and why,
//! what the user approved, and the message that tells the agent.
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User: "I have to go through a lot of ones that I just click Seen for, and I miss the one ... If
//! it sends me a live page, then that means that I need to review it. Also, if it's not merged yet
//! ... The agent should tag it as Review. If it's something that is just telling me Done and I can
//! just click Seen, then just keep it to that." On the options pages they picked Review as its own
//! section between Pings and Finished (Q2480), Finished's button never clearing it (Q2481), an item
//! leaving only when its button is pressed, not when it is opened (Q2482), questions staying as
//! they are (Q2484), and "one button to approve all" where approving means go ahead: the agents are
//! told and merge what was waiting (Q2485). That last part is superseded by CDXC:Inbox 2026-12-30 in
//! merge_asks.rs: Review is only for looking, its button says Seen, and what is ready to merge asks
//! under Pings.
//!
//! Ghostex decides first ([`settle_why`]): a Live page or a pull request that is still open is
//! always for review. The agent tags the rest with `--review "<what to check>"`, which is refused
//! without words, and "Nothing to check" takes an item back out and tells the agent.
//!
//! `approve` still comes from apps and phones from before then. It waits out the Inbox's Undo here, not in the client, so closing the app never loses
//! it and an undone one is never told.
//! SEE-ALSO: packages/gx-chat-core/src/extras/inbox_review.rs (the section and its commands).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::domain::{repository::session_marks::session_marks, DomainRepository, DomainStateError};
use crate::server::AppState;

use super::api::{bad, changed, session_of};
use super::store::{self, AnswerDelivery, NeedsYouRecord, StatusNote, RUNTIME_KEY};

/// The `item` a review call names on `/api/coordinatorBoard`.
pub(crate) const REVIEW_ITEM: &str = "review";
/// How long an approval waits before the agent hears it when the client does not say (one from before
/// 2026-12-28): its toast's 8 seconds and its own trip.
const UNDO_WAIT_MS: i64 = 10_000;
/// The longest wait a client can ask for: Unsend's longest and a little more.
const MAX_WAIT_MS: i64 = 90_000;
/// What is added to the client's `waitMs`, for an Undo pressed at the last moment on a slow link.
const UNDO_TRIP_MS: i64 = 2_000;

/// The wait of an approval: as long as its Undo shows, none for a client that shows no Undo.
fn wait_of(params: &Map<String, Value>) -> i64 {
    match params.get("waitMs").and_then(Value::as_i64) {
        None => UNDO_WAIT_MS,
        Some(ms) if ms <= 0 => 0,
        Some(ms) => ms.min(MAX_WAIT_MS) + UNDO_TRIP_MS,
    }
}
/// Seconds before each retry, as a suggestion's answer waits.
const RETRY_DELAYS: [i64; 5] = [5, 10, 20, 40, 60];
/// How many opened items, moved items and settled approvals a session keeps; the oldest go first.
const KEPT_IDS: usize = 500;
const KEPT_APPROVALS: usize = 50;
const MAX_ITEMS: usize = 200;
const MAX_WHAT_CHARS: usize = 300;

/// One press of Merge, or of an older app's Approve or Approve all.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Approval {
    /// The client's own id for the press, which its Undo names.
    pub(crate) id: String,
    /// The message on its way; `None` once it landed, was undone or gave up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) delivery: Option<AnswerDelivery>,
    /// What an app from before 2026-12-30 approved that waits for no merge: the agent is told it was
    /// seen, with its next message.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) seen: Vec<String>,
    /// Undone, also when the Undo got here before the approval it is for.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) undone: bool,
}

fn text(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The agent's `--review` words, checked: `None` when it did not tag the item.
pub fn what_to_check(raw: Option<&Value>) -> Result<Option<String>, DomainStateError> {
    let Some(raw) = raw else { return Ok(None) };
    let words = raw
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if words.is_empty() || words.eq_ignore_ascii_case("true") {
        return Err(bad(
            "Say what the user should check: --review \"<what to check>\". With nothing to check, leave --review out and it goes under Finished.",
        ));
    }
    if words.chars().count() > MAX_WHAT_CHARS {
        return Err(bad(format!(
            "Keep --review under {MAX_WHAT_CHARS} characters: one line on what to check."
        )));
    }
    Ok(Some(words))
}

fn is_pull_request(url: &str) -> bool {
    url.contains("/pull/") && crate::work_mode::repo_and_number_of_url(url).is_some()
}

/// The pull requests among `links`, asked for by the links pass from now on so their state is known.
pub(crate) fn pull_requests_of<'a>(links: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for link in links {
        let link = link.trim();
        if is_pull_request(link) && !found.iter().any(|known| known == link) {
            crate::coordinators::note_item_github_link(link);
            found.push(link.to_string());
        }
    }
    found
}

fn is_open(link: &str) -> bool {
    crate::coordinators::item_pr(link).is_some_and(|pr| {
        pr["state"]
            .as_str()
            .is_some_and(|state| matches!(state.to_ascii_lowercase().as_str(), "open" | "draft"))
    })
}

/// Whether pull request `link` can be merged on the user's word: open, not a draft, in a repository
/// they may merge in, and with no failing checks or changes asked for, which its agent has to see to
/// first. `None` while that is not known: after a start, only what was kept of the last read is, and
/// a pull request read alone doesn't say who may merge it.
pub(super) fn is_ready(link: &str) -> Option<bool> {
    let info = crate::work_mode::cached_work_pull_request("", link)?;
    let pr = crate::coordinators::item_pr(link)?;
    let ready = pr["state"]
        .as_str()
        .is_some_and(|state| state.eq_ignore_ascii_case("open"))
        && pr["checks"] != "failing"
        && pr["review"] != "changesRequested";
    if ready {
        info.viewer_can_merge
    } else {
        Some(false)
    }
}

/// Whether a pull request the status links has not been read yet, so it may still move to Review.
pub(crate) fn awaits_pull_request(note: &StatusNote) -> bool {
    note.review_why.is_empty()
        && note
            .pull_requests
            .iter()
            .any(|link| crate::work_mode::cached_work_pull_request("", link).is_none())
}

/// Why a status is for review, worked out again from what is known now: `notMerged`, `page`,
/// `asked` (the agent's own tag) or "" (it goes under Finished). A pull request whose state was not
/// read yet says nothing, so finished work never flashes as not merged. One that is ready to merge
/// waits for the user's yes (`awaits_merge`, asked by merge_asks.rs); a draft does not, nor what the
/// agent marked as only to look at. Returns whether anything changed.
pub(crate) fn settle_why(note: &mut StatusNote) -> bool {
    let why = if note.review_cleared || note.is_suggestion() {
        ""
    } else if note.pull_requests.iter().any(|link| is_open(link)) {
        "notMerged"
    } else if note
        .action
        .as_ref()
        .is_some_and(|action| crate::visual_pages::page_id_of(&action.url).is_some())
    {
        "page"
    } else if !note.review.is_empty() {
        "asked"
    } else {
        ""
    };
    let ready: Vec<Option<bool>> = (note.pull_requests.iter())
        .map(|link| is_ready(link))
        .collect();
    // What was asked stays asked until a read says otherwise.
    let awaits_merge = !note.review_cleared
        && !note.is_suggestion()
        && !note.look_only
        && (ready.contains(&Some(true)) || note.awaits_merge && ready.contains(&None));
    let moved = note.review_why != why || note.awaits_merge != awaits_merge;
    note.review_why = why.to_string();
    note.awaits_merge = awaits_merge;
    moved
}

/// The pull requests of what is unread, which the links pass reads as often as an open session's,
/// so a merged one leaves Review within minutes (an item's other links wait half an hour).
pub(crate) fn watched_pull_requests() -> Vec<String> {
    watched().clone()
}

fn watched() -> std::sync::MutexGuard<'static, Vec<String>> {
    static WATCHED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    WATCHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The unread statuses with pull requests, checked against what the links pass just read: one that
/// is ready asks under Pings (merge_asks.rs), one that was merged moves down to Finished by itself.
/// Blocking.
pub(crate) fn settle_pull_requests(state: &AppState) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut links: Vec<String> = Vec::new();
    for (project_id, session_id, record) in records_with_pull_requests(&db) {
        for note in record
            .statuses
            .iter()
            .filter(|note| note.seen_at.is_empty())
        {
            for link in &note.pull_requests {
                crate::coordinators::note_item_github_link(link);
                if !links.contains(link) {
                    links.push(link.clone());
                }
            }
        }
        let key = (project_id.clone(), session_id.clone());
        if !super::merge_asks::settle(&db, &key, &mut record.clone()) {
            continue;
        }
        crate::session_chat_open_questions::read_up_to_date(
            state,
            &db,
            &repository,
            &project_id,
            &session_id,
        );
        let _lock = store::write_lock();
        let Ok(session) = session_of(&repository, &project_id, &session_id) else {
            continue;
        };
        let mut record = NeedsYouRecord::of(&session);
        let moved = super::merge_asks::settle(&db, &key, &mut record);
        if moved && store::write(&db, &project_id, &session_id, &record).is_ok() {
            changed(state, &db, &repository, &project_id, &session_id, &record);
            drop(_lock);
            super::merge_asks::alert(state, &repository, &key);
        }
    }
    *watched() = links;
}

fn records_with_pull_requests(db: &rusqlite::Connection) -> Vec<(String, String, NeedsYouRecord)> {
    let Ok(sessions) = session_marks(db) else {
        return Vec::new();
    };
    let Ok(mut statement) = db.prepare_cached(&format!(
        "SELECT json_extract(runtimeSettingsJson, '$.{RUNTIME_KEY}') FROM sessions WHERE projectId = ?1 AND sessionId = ?2"
    )) else {
        return Vec::new();
    };
    sessions
        .iter()
        .filter(|session| session.pull_requests)
        .filter_map(|session| {
            let (project_id, session_id) = (&session.project_id, &session.session_id);
            let raw = statement
                .query_row([project_id, session_id], |row| {
                    row.get::<_, Option<String>>(0)
                })
                .ok()??;
            let record = serde_json::from_str(&raw).ok()?;
            Some((project_id.clone(), session_id.clone(), record))
        })
        .collect()
}

pub(super) fn records_holding(
    db: &rusqlite::Connection,
    like: &str,
) -> Vec<(String, String, NeedsYouRecord)> {
    let Ok(mut statement) = db.prepare(&format!(
        "SELECT projectId, sessionId, json_extract(runtimeSettingsJson, '$.{RUNTIME_KEY}') FROM sessions WHERE runtimeSettingsJson LIKE ?1"
    )) else {
        return Vec::new();
    };
    let rows = statement.query_map([like], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    });
    rows.into_iter()
        .flatten()
        .flatten()
        .filter_map(|(project_id, session_id, raw)| {
            Some((
                project_id,
                session_id,
                serde_json::from_str(raw.as_deref()?).ok()?,
            ))
        })
        .collect()
}

fn keep(ids: &mut Vec<String>, id: &str) -> bool {
    if id.is_empty() || ids.iter().any(|known| known.eq_ignore_ascii_case(id)) {
        return false;
    }
    ids.push(id.to_string());
    if ids.len() > KEPT_IDS {
        ids.drain(..ids.len() - KEPT_IDS);
    }
    true
}

/// Notes that the user opened page `id`, which stays in Review, dimmed, until it is approved. Only
/// opens this gxserver saw are kept, so pages opened before Review existed stay in Recent.
pub(crate) fn note_opened(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    id: &str,
    opened: bool,
) {
    let _lock = store::write_lock();
    let Ok(session) = session_of(repository, project_id, session_id) else {
        return;
    };
    let mut record = NeedsYouRecord::of(&session);
    let moved = if opened {
        keep(&mut record.review_opened, id)
    } else {
        let before = record.review_opened.len();
        record
            .review_opened
            .retain(|known| !known.eq_ignore_ascii_case(id));
        record.review_opened.len() != before
    };
    if moved && store::write(db, project_id, session_id, &record).is_ok() {
        changed(state, db, repository, project_id, session_id, &record);
    }
}

/// How an item reads in a message to the agent: `S3 "Submit stays above the keyboard" (W6, from
/// thread "Live page submit", https://…/pull/2173)`. Everything comes from what gxserver holds,
/// never from the caller's words. `None` for an item this session does not have.
fn described(
    state: &AppState,
    record: &NeedsYouRecord,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> Option<String> {
    let clean = |title: &str| {
        title
            .replace('"', "'")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut about: Vec<String> = Vec::new();
    if store::is_status_reference(id) {
        let note = record
            .statuses
            .iter()
            .find(|note| note.id.eq_ignore_ascii_case(id))?;
        if !note.item.is_empty() {
            about.push(note.item.clone());
        }
        if !note.thread.is_empty() {
            about.push(format!("from thread \"{}\"", clean(&note.thread)));
        }
        about.extend(
            note.pull_requests
                .iter()
                .filter(|link| match note.awaits_merge {
                    // What a yes to it is for.
                    true => is_ready(link) == Some(true),
                    false => is_open(link),
                })
                .cloned(),
        );
        let about = if about.is_empty() {
            String::new()
        } else {
            format!(" ({})", about.join(", "))
        };
        return Some(format!("{} \"{}\"{about}", note.id, clean(&note.title)));
    }
    let Some(page) = crate::visual_pages::published_page_summary(
        &state.paths.root_dir,
        id,
        project_id,
        session_id,
    ) else {
        // A page this session did not publish itself, such as a section its cover links.
        let title = crate::visual_pages::page_title(&state.paths.root_dir, id)?;
        return Some(format!(
            "the Live page \"{}\" (/visual/{id})",
            clean(&title)
        ));
    };
    if let Some(thread) = page
        .from_thread
        .as_ref()
        .and_then(|thread| thread["title"].as_str())
        .filter(|title| !title.trim().is_empty())
    {
        about.push(format!("from thread \"{}\"", clean(thread)));
    }
    about.push(format!("/visual/{}", page.id));
    Some(format!(
        "the Live page \"{}\" ({})",
        clean(&page.title),
        about.join(", ")
    ))
}

/// How a Merge starts. Apps and phones find the chip of the message by it and [`GO_AHEAD_START`]
/// (gx-chat-core transcript/card_reply.rs), so neither changes.
pub(super) const APPROVED: &str = "The user approved ";
pub(super) const GO_AHEAD_START: &str = "Go ahead: merge what is still waiting to be merged.";
const GO_AHEAD: &str = "Go ahead: merge what is still waiting to be merged. That is only the pull requests named above. Pass it on to the thread it came from when it has one.";

/// Whether `text` is an approval's message or another answer to a merge question, so a coordinator
/// logs no new request for it.
pub(crate) fn is_approval_message(text: &str) -> bool {
    text.starts_with(APPROVED) && text.contains(GO_AHEAD_START)
        || super::merge_asks::is_message(text)
}

fn message_for(items: &[String]) -> String {
    let rest = GO_AHEAD;
    match items {
        [one] => format!("{APPROVED}{one}. {rest}"),
        many => format!(
            "{APPROVED}these {} items from Review:\n{}\n\n{rest}",
            many.len(),
            many.iter()
                .map(|item| format!("- {item}"))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    }
}

/// `/api/coordinatorBoard {item: "review", op, ids, approval}`:
///
/// - `approve`: an older app's Approve on `ids` (statuses by `S3`, pages by id). The agent hears of
///   the ones that wait for a merge once the Undo ran out, and that the others were seen with its
///   next message. The client takes the rows away itself with their own Seen calls.
/// - `undoApprove`: drops that message, `tooLate` when it already went out.
/// - `opened`: the user opened a status's link; it stays, dimmed.
/// - `nothingToCheck` / `check`: moves `ids` down to Finished, or back.
pub(super) fn handle(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    owner_caller: bool,
) -> Result<Value, DomainStateError> {
    let (project_id, session_id) = (text(params, "projectId"), text(params, "sessionId"));
    let op = text(params, "op");
    let ids: Vec<String> = params
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= 200)
        .take(MAX_ITEMS)
        .map(str::to_string)
        .collect();
    let approval = text(params, "approval");
    // An approval makes agents merge, so it only ever comes from the user's own devices.
    if !owner_caller && op != "opened" {
        return Err(bad(
            "Only the user can approve what waits in Review. Tell them it is there.",
        ));
    }
    let _lock = store::write_lock();
    let session = session_of(repository, &project_id, &session_id)?;
    let mut record = NeedsYouRecord::of(&session);
    match op.as_str() {
        "approve" | "undoApprove" if approval.is_empty() || approval.len() > 200 => {
            return Err(bad("An approval needs its id."));
        }
        "approve" => {
            // Sent again, or undone before it got here.
            if record.approvals.iter().any(|known| known.id == approval) {
                return Ok(json!({ "approval": approval }));
            }
            // Only what waits for a merge is a yes, whatever word an older app's button had (CDXC:Inbox
            // 2026-12-30 in merge_asks.rs).
            let (mut items, mut seen): (Vec<String>, Vec<String>) = Default::default();
            for id in &ids {
                let waits = (record.statuses.iter())
                    .find(|note| note.id.eq_ignore_ascii_case(id) && note.awaits_merge);
                // Left alone, neither a yes nor seen: its question under Pings is where it is
                // answered, once, also when this app still shows it from before; and right after a
                // start it is not known yet what a yes would be for.
                if waits.is_some_and(|note| {
                    let ready = |link: &String| is_ready(link) == Some(true);
                    record.is_asked(note) || !note.pull_requests.iter().any(ready)
                }) {
                    continue;
                }
                if let Some(item) = described(state, &record, &project_id, &session_id, id) {
                    let merges = waits.is_some();
                    let (list, item) = if merges {
                        (&mut items, item)
                    } else {
                        (
                            &mut seen,
                            format!("{item} (seen in Review, no yes to anything)"),
                        )
                    };
                    if !list.contains(&item) {
                        list.push(item);
                    }
                }
            }
            if items.is_empty() && seen.is_empty() {
                return Err(bad("There is nothing left to approve there."));
            }
            let tells = !items.is_empty();
            if tells {
                crate::server::stop_all_agents::resume_chat(repository, &project_id, &session_id)?;
            }
            record.approvals.push(Approval {
                id: approval.clone(),
                delivery: tells.then(|| AnswerDelivery {
                    message: message_for(&items),
                    request_id: format!("approval-{project_id}-{session_id}-{approval}"),
                    next_at: now_ms() + wait_of(params),
                    ..AnswerDelivery::default()
                }),
                seen: seen.clone(),
                undone: false,
            });
            prune_approvals(&mut record);
            store::write(db, &project_id, &session_id, &record)?;
            for name in &seen {
                crate::session_chat_dismissed::record(db, &project_id, &session_id, name);
            }
            drop(_lock);
            if tells {
                start((project_id, session_id, approval.clone()));
            }
            Ok(json!({ "approval": approval, "items": items.len() + seen.len() }))
        }
        "undoApprove" => {
            let too_late = match record
                .approvals
                .iter_mut()
                .find(|known| known.id == approval)
            {
                Some(known) => {
                    let quiet = known.delivery.is_none() && !known.seen.is_empty();
                    let sent = !known.undone
                        && !quiet
                        && known
                            .delivery
                            .as_ref()
                            .is_none_or(|job| job.attempts > 0 || job.next_at <= now_ms());
                    if !sent {
                        known.delivery = None;
                        known.undone = true;
                        crate::session_chat_dismissed::forget(
                            db,
                            &project_id,
                            &session_id,
                            &known.seen,
                        );
                    }
                    sent
                }
                None => {
                    record.approvals.push(Approval {
                        id: approval.clone(),
                        undone: true,
                        ..Approval::default()
                    });
                    false
                }
            };
            if too_late {
                return Err(bad("The agent was already told. Write to it in the chat."));
            }
            prune_approvals(&mut record);
            store::write(db, &project_id, &session_id, &record)?;
            Ok(json!({ "approval": approval, "undone": true }))
        }
        "opened" => {
            let mut moved = false;
            for id in &ids {
                moved |= keep(&mut record.review_opened, id);
            }
            if moved {
                store::write(db, &project_id, &session_id, &record)?;
                changed(state, db, repository, &project_id, &session_id, &record);
            }
            Ok(json!({ "opened": true }))
        }
        "nothingToCheck" | "check" => {
            let clear = op == "nothingToCheck";
            let mut told = Vec::new();
            for id in &ids {
                let Some(name) = described(state, &record, &project_id, &session_id, id) else {
                    continue;
                };
                if store::is_status_reference(id) {
                    for note in record
                        .statuses
                        .iter_mut()
                        .filter(|note| note.id.eq_ignore_ascii_case(id))
                    {
                        note.review_cleared = clear;
                        settle_why(note);
                        // Back from Recent, where it went by itself (news.rs), to stay.
                        if !clear && note.news == super::news::News::Waited {
                            note.seen_at.clear();
                            note.news = super::news::News::No;
                        }
                    }
                } else if clear {
                    keep(&mut record.review_cleared_pages, id);
                } else {
                    record
                        .review_cleared_pages
                        .retain(|known| !known.eq_ignore_ascii_case(id));
                }
                let name: String = name.chars().take(140).collect();
                told.push(format!("{name}: nothing to check, no need for Review"));
            }
            super::merge_asks::settle(db, &(project_id.clone(), session_id.clone()), &mut record);
            store::write(db, &project_id, &session_id, &record)?;
            changed(state, db, repository, &project_id, &session_id, &record);
            for name in &told {
                if clear {
                    crate::session_chat_dismissed::record(db, &project_id, &session_id, name);
                }
            }
            if !clear {
                crate::session_chat_dismissed::forget(db, &project_id, &session_id, &told);
            }
            Ok(json!({ "cleared": clear }))
        }
        other => Err(bad(format!("Review takes no {other}."))),
    }
}

/// Keeps every approval still on its way and the newest settled ones.
fn prune_approvals(record: &mut NeedsYouRecord) {
    let settled = |approval: &Approval| {
        approval
            .delivery
            .as_ref()
            .is_none_or(|job| job.failure.is_some())
    };
    let mut extra = record
        .approvals
        .iter()
        .filter(|approval| settled(approval))
        .count()
        .saturating_sub(KEPT_APPROVALS);
    record.approvals.retain(|approval| {
        if extra > 0 && settled(approval) {
            extra -= 1;
            return false;
        }
        true
    });
}

/// Puts `message`, the user's answer to a merge question, on its way: retried as an approval is,
/// with a ping when it can't get through. The caller writes `record` and then calls [`send`].
pub(super) fn queue_answer(
    record: &mut NeedsYouRecord,
    (project_id, session_id): (&str, &str),
    tag: &str,
    message: String,
) -> Job {
    let id = format!("merge-{tag}-{}", now_ms());
    record.approvals.push(Approval {
        id: id.clone(),
        delivery: Some(AnswerDelivery {
            message,
            request_id: format!("approval-{project_id}-{session_id}-{id}"),
            next_at: now_ms(),
            ..AnswerDelivery::default()
        }),
        ..Approval::default()
    });
    prune_approvals(record);
    (project_id.to_string(), session_id.to_string(), id)
}

pub(super) fn send(job: Job) {
    start(job);
}

pub(super) type Job = (String, String, String);

static STATE: OnceLock<(Weak<AppState>, tokio::runtime::Handle)> = OnceLock::new();

fn active() -> std::sync::MutexGuard<'static, HashSet<Job>> {
    static ACTIVE: OnceLock<Mutex<HashSet<Job>>> = OnceLock::new();
    ACTIVE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct Active(Job);

impl Drop for Active {
    fn drop(&mut self) {
        active().remove(&self.0);
    }
}

fn start(job: Job) {
    let Some((state, runtime)) = STATE
        .get()
        .and_then(|(state, runtime)| Some((state.upgrade()?, runtime.clone())))
    else {
        return;
    };
    if active().insert(job.clone()) {
        runtime.spawn(run(state, Active(job)));
    }
}

/// At gxserver start: keeps the state for new approvals and picks up the ones still on their way.
pub(crate) fn resume(state: Arc<AppState>) {
    let _ = STATE.set((Arc::downgrade(&state), tokio::runtime::Handle::current()));
    tokio::spawn(async move {
        let paths = state.paths.clone();
        let jobs = tokio::task::spawn_blocking(move || {
            super::review_old::sort_once(&state);
            crate::session_chat_open_questions::put_back_lost_opens_once(&state);
            let Ok(db) = crate::storage::open_gxserver_database(&paths) else {
                return Vec::new();
            };
            records_holding(&db, "%\"approvals\"%")
                .into_iter()
                .flat_map(|(project_id, session_id, record)| {
                    record
                        .approvals
                        .into_iter()
                        .filter(|approval| waiting(approval).is_some())
                        .map(move |approval| (project_id.clone(), session_id.clone(), approval.id))
                })
                .collect()
        })
        .await
        .unwrap_or_default();
        jobs.into_iter().for_each(start);
    });
}

fn waiting(approval: &Approval) -> Option<&AnswerDelivery> {
    approval
        .delivery
        .as_ref()
        .filter(|job| job.failure.is_none() && !approval.undone)
}

/// The message to send now, or how long to wait for it. Taking it counts the attempt under the
/// write lock, so an Undo either stops it or hears that it is too late, never both.
enum Next {
    Wait(i64),
    Send(AnswerDelivery),
    Over,
}

fn take(state: &AppState, (project_id, session_id, id): &Job) -> Next {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return Next::Over;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let _lock = store::write_lock();
    let Ok(session) = session_of(&repository, project_id, session_id) else {
        return Next::Over;
    };
    let mut record = NeedsYouRecord::of(&session);
    let Some(approval) = record.approvals.iter_mut().find(|known| known.id == *id) else {
        return Next::Over;
    };
    if waiting(approval).is_none() {
        return Next::Over;
    }
    let Some(job) = approval.delivery.as_mut() else {
        return Next::Over;
    };
    let wait = job.next_at - now_ms();
    if wait > 0 {
        return Next::Wait(wait);
    }
    job.attempts += 1;
    let job = job.clone();
    if store::write(&db, project_id, session_id, &record).is_err() {
        return Next::Over;
    }
    Next::Send(job)
}

/// Saves how an attempt went; returns whether to try again. Out of retries, the user gets a ping.
fn settle(state: &AppState, (project_id, session_id, id): &Job, failure: Option<String>) -> bool {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut again = false;
    {
        let _lock = store::write_lock();
        let Ok(session) = session_of(&repository, project_id, session_id) else {
            return false;
        };
        let mut record = NeedsYouRecord::of(&session);
        let Some(approval) = record.approvals.iter_mut().find(|known| known.id == *id) else {
            return false;
        };
        match (&failure, approval.delivery.as_mut()) {
            (Some(reason), Some(job)) => match RETRY_DELAYS.get(job.attempts.saturating_sub(1)) {
                Some(delay) => {
                    job.next_at = now_ms() + delay * 1000;
                    again = true;
                }
                None => job.failure = Some(reason.clone()),
            },
            _ => approval.delivery = None,
        }
        if store::write(&db, project_id, session_id, &record).is_err() {
            return false;
        }
    }
    if let (false, Some(reason)) = (again, failure) {
        let _ = super::api::add_ghostex_item(
            state,
            &db,
            &repository,
            project_id,
            session_id,
            "Answer not sent",
            &format!(
                "The agent did not hear your answer about a merge. {reason} Tell it again in the chat."
            ),
        );
    }
    again
}

async fn run(state: Arc<AppState>, guard: Active) {
    let job = guard.0.clone();
    loop {
        let (reading, key) = (state.clone(), job.clone());
        let next = tokio::task::spawn_blocking(move || take(&reading, &key))
            .await
            .unwrap_or(Next::Over);
        let delivery = match next {
            Next::Over => return,
            Next::Wait(ms) => {
                tokio::time::sleep(Duration::from_millis(ms as u64)).await;
                continue;
            }
            Next::Send(delivery) => delivery,
        };
        let (error, _) = crate::visual_pages::deliver_chat_message(
            &state,
            job.0.clone(),
            job.1.clone(),
            delivery.message,
            delivery.request_id,
            true,
            false,
        )
        .await;
        let failure = error.map(|error| crate::visual_pages::plain_send_reason(&error));
        let (saving, key) = (state.clone(), job.clone());
        let again = tokio::task::spawn_blocking(move || settle(&saving, &key, failure))
            .await
            .unwrap_or(false);
        if !again {
            return;
        }
    }
}
