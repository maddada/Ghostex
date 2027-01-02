//! `ghostex page retire`: an agent takes back pages it published and replaced, so they stop
//! waiting on the reader. Each page is removed from the open questions of every chat that shows
//! it the way the reader's own Dismiss or Mark all read removes it (`questionRemove`,
//! server/src/session_chat_open_questions/taken_off.rs `set_removed`): it leaves the dock, the ? pill, the
//! sidebar's dot, the board's Needs you and notifications on every client, and its questions stop
//! waiting. The page still opens; its record notes `retiredAt`.
//!
//! CDXC:Coordinators 2026-11-20 WHY:
//! A page's card shows in whichever chat prints its block, not only in the session that ran
//! `ghostex show` (the release smoke test shows a page from its own session and has another chat
//! echo it; a coordinator shows a page a thread wrote). Retiring only the publishing session left
//! the page waiting in the chat that showed it, in its Needs you and the waiting state
//! `clear-command` checks, for three releases running. So a retire reaches every chat whose
//! resource index or open questions hold the page, and a chat that shows a retired page later (or
//! before its index listed it) lets it go on its next refresh (`take_back_retired_pages`).
//!
//! CDXC:Coordinators 2026-11-16 DECISION:
//! User picked "reply and build" on issue #626, whose reporter asked for "a CLI command for
//! agents ... so the agent can retire a page it replaced": agents get `ghostex page retire <page>`
//! for a page and its open questions, with its own --help, and the coordinator playbook and Ghostex
//! Help say where it is documented.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::{
    domain::read_domain_rpc_params,
    protocol::rpc_success,
    server::{routed_json, AppState, RoutedResponse},
};

use super::store::{
    earlier_pages_among, earlier_pages_from, is_page_id, note_retired, read_record_shared,
};

pub const RETIRE_VISUAL_PAGES_ENDPOINT: &str = "/api/retireVisualPages";
/// How many pages one call retires at most.
const MAX_PAGES: usize = 200;

/// The page id in `text`: a bare id, or a page address (`…/visual/<id>`), any case.
pub(crate) fn page_id_of(text: &str) -> Option<String> {
    let text = text.trim();
    let path = text.split(['?', '#']).next().unwrap_or_default();
    let id = path
        .trim_end_matches('/')
        .rsplit_once("/visual/")
        .map_or(path, |(_, id)| id)
        .to_ascii_lowercase();
    is_page_id(&id).then_some(id)
}

/// `/api/retireVisualPages` `{pageIds: [...]}`: retires each page (ids, addresses, or source file
/// paths) and answers `{retired: [{id, title, chats, viaCoordinator?, coordinatorRef?}],
/// notFound: [...], noSession: [...], forbidden?: [...]}`. A page no chat shows and no session
/// published waits on nobody, so there is nothing to retire (`noSession`).
///
/// Active worker threads may retire Live pages held by their own parent coordinator (including
/// pages imported via `coordinator import` or published by a sibling thread); such retirements
/// record a passive-digest line on the coordinator.
pub(crate) async fn handle_retire_visual_pages_http(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = read_domain_rpc_params(body).ok();
    let discard = params
        .as_ref()
        .and_then(|params| params.get("discardAnswers"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let given: Vec<String> = params
        .as_ref()
        .and_then(|params| params.get("pageIds").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .take(MAX_PAGES)
        .collect();
    let worker = state.clone();
    let caller = caller.clone();
    let result = tokio::task::spawn_blocking(move || {
        retire_for_caller(&worker, &caller, &given, None, discard)
    })
    .await
    .unwrap_or_else(|_| json!({"retired": [], "notFound": [], "noSession": []}));
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    )
}

/// Retires `given` page ids internally without caller-session scoping (used after authorization
/// has already been checked, e.g. when `ghostex question withdraw` withdraws a page's last open
/// tag).
pub(crate) fn retire_pages(state: &AppState, given: &[String]) -> Value {
    let (allowed, kept) = keep_unsent(&state.paths.root_dir, given.to_vec());
    let mut out = if allowed.is_empty() {
        json!({"retired": [], "notFound": [], "noSession": []})
    } else {
        retire(state, &allowed)
    };
    if !kept.is_empty() {
        out["keptWithDraft"] = Value::Array(kept);
    }
    out
}

/// Splits `ids` into the pages that may be retired and the ones kept because the reader typed or
/// picked answers there and has not sent them (`{id, title}` each), which stay in the Inbox.
///
/// CDXC:SessionChat 2026-12-10 DECISION:
/// User approved Q1187: never retire a page that holds unsent typed answers; keep it in the Inbox until the reader sends or dismisses it. Untouched Recommended picks are not answers, so an unread page still retires (draft_carry.rs). A replacement retires the page after moving its draft (`carry_to_replacement`).
fn keep_unsent(dir: &std::path::Path, ids: Vec<String>) -> (Vec<String>, Vec<Value>) {
    let mut kept = Vec::new();
    let allowed = ids
        .into_iter()
        .filter(|text| {
            let Some(id) = page_id_of(text) else {
                return true;
            };
            if !super::draft_carry::has_unsent_edits(dir, &id) {
                return true;
            }
            let title = super::questions::page_title(dir, &id).unwrap_or_default();
            kept.push(json!({"id": id, "title": title}));
            false
        })
        .collect();
    (allowed, kept)
}

/// Caller scope for [`retire_for_caller`].
struct RetireCaller {
    session: (String, String),
    title: String,
    /// Present when `session` is an unresolved worker thread of this coordinator.
    coordinator: Option<(String, String)>,
    /// Present when `session` is a linked worker of this local lead.
    lead: Option<(String, String)>,
}

fn resolve_retire_caller(
    state: &AppState,
    db: &rusqlite::Connection,
    caller: &crate::security::Principal,
) -> Option<RetireCaller> {
    let crate::security::Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return None;
    };
    let coordinator = crate::coordinators::read_thread(db, project_id, session_id)
        .ok()
        .flatten()
        .filter(|t| !t.is_resolved())
        .map(|t| t.coordinator_key());
    let lead = if coordinator.is_none() {
        crate::agents::lead_links::read_lead_link(db, project_id, session_id)
            .ok()
            .flatten()
            .map(|l| l.lead_key())
    } else {
        None
    };
    let repo = crate::domain::DomainRepository::new(db, state.metadata.server_id.as_str());
    let title = repo
        .get_session(project_id, session_id)
        .ok()
        .flatten()
        .and_then(|s| s.get("title").and_then(Value::as_str).map(str::to_string))
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| session_id.clone());
    Some(RetireCaller {
        session: (project_id.clone(), session_id.clone()),
        title,
        coordinator,
        lead,
    })
}

/// Resolves a file path reference against `sourcePath` of stored unretired pages (checking the
/// caller's and parent coordinator's published lists first, then all records for owner callers).
fn page_ids_for_source_path(
    dir: &std::path::Path,
    db: &rusqlite::Connection,
    scope: Option<&RetireCaller>,
    raw_path: &str,
) -> Vec<String> {
    let trimmed = raw_path
        .trim()
        .strip_prefix("file://")
        .unwrap_or(raw_path.trim());
    if trimmed.is_empty()
        || (!trimmed.contains('/')
            && !trimmed.contains('\\')
            && !trimmed.ends_with(".html")
            && !trimmed.ends_with(".htm"))
    {
        return Vec::new();
    }
    let normalized = crate::coordinators::normalize_source_path(trimmed);
    let wanted = std::fs::canonicalize(&normalized).unwrap_or(normalized);
    let matches_source = |record: &Value| -> bool {
        let Some(src) = record.get("sourcePath").and_then(Value::as_str) else {
            return false;
        };
        if src.trim().is_empty() {
            return false;
        }
        let src_norm = crate::coordinators::normalize_source_path(src);
        let src_canon = std::fs::canonicalize(&src_norm).unwrap_or(src_norm);
        src_canon == wanted
    };
    let mut ids: Vec<String> = Vec::new();
    let mut scan_session = |key: &(String, String)| {
        for id in crate::session_chat_open_questions::read_published_page_ids(db, &key.0, &key.1) {
            if ids.iter().any(|known| known == &id) {
                continue;
            }
            if let Some(record) = read_record_shared(dir, &id) {
                if record.get("retiredAt").is_none() && matches_source(&record) {
                    ids.push(id);
                }
            }
        }
    };
    if let Some(caller) = scope {
        scan_session(&caller.session);
        if let Some(coord) = &caller.coordinator {
            scan_session(coord);
        }
        if let Some(lead) = &caller.lead {
            scan_session(lead);
        }
        return ids;
    }
    let pages_dir = dir.join("visual-pages");
    let Ok(entries) = std::fs::read_dir(pages_dir) else {
        return ids;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !is_page_id(stem) {
            continue;
        }
        if let Some(record) = read_record_shared(dir, stem) {
            if record.get("retiredAt").is_none() && matches_source(&record) {
                ids.push(stem.to_string());
            }
        }
    }
    ids
}

/// Whether `caller` may retire `record` (shown in `chats`), returning `Ok(via_coordinator)`.
fn authorize_retire(
    db: &rusqlite::Connection,
    caller: &RetireCaller,
    record: &Value,
    publisher: Option<&(String, String)>,
    chats: &[(String, String)],
) -> Result<bool, String> {
    if publisher == Some(&caller.session) || chats.contains(&caller.session) {
        return Ok(false);
    }
    // A coordinator or lead may retire any page owned by one of its threads / linked workers.
    if let Some((pub_pid, pub_sid)) = publisher {
        if crate::coordinators::read_thread(db, pub_pid, pub_sid)
            .ok()
            .flatten()
            .is_some_and(|t| t.coordinator_key() == caller.session)
            || crate::agents::lead_links::read_lead_link(db, pub_pid, pub_sid)
                .ok()
                .flatten()
                .is_some_and(|l| l.lead_key() == caller.session)
        {
            return Ok(false);
        }
    }
    if let Some(from) = record.get("fromThread").and_then(Value::as_object) {
        if let (Some(fp), Some(fs)) = (
            from.get("projectId").and_then(Value::as_str),
            from.get("sessionId").and_then(Value::as_str),
        ) {
            if (fp, fs) == (caller.session.0.as_str(), caller.session.1.as_str()) {
                return Ok(false);
            }
            if crate::coordinators::read_thread(db, fp, fs)
                .ok()
                .flatten()
                .is_some_and(|t| t.coordinator_key() == caller.session)
                || crate::agents::lead_links::read_lead_link(db, fp, fs)
                    .ok()
                    .flatten()
                    .is_some_and(|l| l.lead_key() == caller.session)
            {
                return Ok(false);
            }
        }
    }
    // An active worker thread may retire a page held by its own parent coordinator (including
    // imported pages or pages from sibling threads), routing the notice into the coordinator's
    // passive digest.
    if let Some(coord) = &caller.coordinator {
        if publisher == Some(coord) || chats.contains(coord) {
            return Ok(true);
        }
    }
    Err("This Live page belongs to another session; only its owner, its coordinator, or an active thread of that coordinator can retire it.".to_string())
}

/// Whether `caller` has a say over the page: who may retire it may also report on its cards
/// (cards.rs). A caller that is no session (the owner's own CLI or app) always has.
pub(super) fn may_manage_page(
    state: &AppState,
    db: &rusqlite::Connection,
    caller: &crate::security::Principal,
    id: &str,
    record: &Value,
) -> bool {
    let Some(scope) = resolve_retire_caller(state, db, caller) else {
        return true;
    };
    let publisher = record
        .get("sessionRef")
        .and_then(Value::as_str)
        .map(crate::agent_hooks::probing::parse_global_session_ref)
        .and_then(|(project_id, session_id)| project_id.zip(session_id));
    let chats = chats_showing(db, id, publisher.clone());
    authorize_retire(db, &scope, record, publisher.as_ref(), &chats).is_ok()
}

/// Retires `given` (page ids, `/visual/<id>` URLs, or source file paths) enforcing `caller`
/// authorization and recording a passive-digest line when an active worker thread retires a page
/// through its parent coordinator. `replaced_by` is `Some((new_id, new_title))` for
/// `ghostex show --replaces`.
pub(super) fn retire_for_caller(
    state: &AppState,
    caller: &crate::security::Principal,
    given: &[String],
    replaced_by: Option<(&str, &str)>,
    discard_answers: bool,
) -> Value {
    let dir = &state.paths.root_dir;
    let db = match crate::storage::open_gxserver_database(&state.paths) {
        Ok(db) => db,
        Err(error) => {
            log_failure(state, None, &error);
            return json!({"retired": [], "notFound": [], "noSession": given});
        }
    };
    let scope = resolve_retire_caller(state, &db, caller);
    let mut allowed: Vec<String> = Vec::new();
    let mut via_coord: HashMap<String, (String, String)> = HashMap::new();
    let mut not_found: Vec<Value> = Vec::new();
    let mut no_session: Vec<Value> = Vec::new();
    let mut forbidden: Vec<Value> = Vec::new();

    for text in given {
        let resolved_ids: Vec<String> = if let Some(id) = page_id_of(text) {
            if read_record_shared(dir, &id).is_some() {
                vec![id]
            } else {
                Vec::new()
            }
        } else {
            page_ids_for_source_path(dir, &db, scope.as_ref(), text)
        };
        if resolved_ids.is_empty() {
            not_found.push(json!(text));
            continue;
        }
        for id in resolved_ids {
            if allowed.iter().any(|known| known == &id) {
                continue;
            }
            let Some(record) = read_record_shared(dir, &id) else {
                not_found.push(json!(text));
                continue;
            };
            let publisher = record
                .get("sessionRef")
                .and_then(Value::as_str)
                .map(crate::agent_hooks::probing::parse_global_session_ref)
                .and_then(|parsed| match parsed {
                    (Some(project_id), Some(session_id)) => Some((project_id, session_id)),
                    _ => None,
                });
            let chats = chats_showing(&db, &id, publisher.clone());
            if chats.is_empty() {
                no_session.push(json!(id));
                continue;
            }
            if let Some(ref caller_scope) = scope {
                match authorize_retire(&db, caller_scope, &record, publisher.as_ref(), &chats) {
                    Ok(true) => {
                        if let Some(coord) = &caller_scope.coordinator {
                            via_coord.insert(id.clone(), coord.clone());
                        }
                    }
                    Ok(false) => {}
                    Err(reason) => {
                        forbidden.push(json!({ "id": id, "reason": reason }));
                        continue;
                    }
                }
            }
            allowed.push(id);
        }
    }

    let mut kept_with_draft = Vec::new();
    match replaced_by {
        Some((new_id, _)) => {
            // A page no chat shows is not retired, but what the reader typed there still moves.
            let unshown: Vec<String> = no_session
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            super::draft_carry::carry_to_replacement(&state.paths.root_dir, &allowed, new_id);
            super::draft_carry::carry_to_replacement(&state.paths.root_dir, &unshown, new_id);
        }
        None if discard_answers => {
            for id in &allowed {
                if let Some(id) = page_id_of(id) {
                    super::draft_carry::discard_draft(&state.paths.root_dir, &id);
                }
            }
        }
        None => (allowed, kept_with_draft) = keep_unsent(&state.paths.root_dir, allowed),
    }
    let mut out = if allowed.is_empty() {
        json!({"retired": [], "notFound": [], "noSession": []})
    } else {
        retire(state, &allowed)
    };
    if !kept_with_draft.is_empty() {
        out["keptWithDraft"] = Value::Array(kept_with_draft);
    }
    if let Some(retired_arr) = out.get_mut("retired").and_then(Value::as_array_mut) {
        for item in retired_arr.iter_mut() {
            let Some(id) = item.get("id").and_then(Value::as_str).map(str::to_string) else {
                continue;
            };
            if let Some(coord) = via_coord.get(&id) {
                let coord_ref = crate::ids::create_global_session_ref(
                    state.metadata.server_id.as_str(),
                    &coord.0,
                    &coord.1,
                );
                item["viaCoordinator"] = json!(true);
                item["coordinatorRef"] = json!(coord_ref);
                let old_title = item
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Live page");
                let thread_title = scope.as_ref().map(|s| s.title.as_str()).unwrap_or("thread");
                let line = match replaced_by {
                    Some((new_id, new_title)) => format!(
                        "Thread \"{thread_title}\" retired Live page \"{old_title}\" ({id}), replaced by \"{new_title}\" ({new_id})."
                    ),
                    None => format!(
                        "Thread \"{thread_title}\" retired Live page \"{old_title}\" ({id})."
                    ),
                };
                crate::coordinators::record_coordinator_digest(&db, coord, &line);
            }
        }
    }
    if let Some(arr) = out.get_mut("notFound").and_then(Value::as_array_mut) {
        arr.extend(not_found);
    }
    if let Some(arr) = out.get_mut("noSession").and_then(Value::as_array_mut) {
        arr.extend(no_session);
    }
    if !forbidden.is_empty() {
        out["forbidden"] = Value::Array(forbidden);
    }
    out
}

pub(super) fn retire(state: &AppState, given: &[String]) -> Value {
    let dir = &state.paths.root_dir;
    let (mut retired, mut not_found, mut no_session) = (Vec::new(), Vec::new(), Vec::new());
    let db = match crate::storage::open_gxserver_database(&state.paths) {
        Ok(db) => db,
        Err(error) => {
            log_failure(state, None, &error);
            return json!({"retired": [], "notFound": [], "noSession": given});
        }
    };
    // The pages a retired cover's links made, retired with it after the loop.
    let mut sections: Vec<String> = Vec::new();
    for text in given {
        let Some((id, record)) =
            page_id_of(text).and_then(|id| read_record_shared(dir, &id).map(|record| (id, record)))
        else {
            not_found.push(json!(text));
            continue;
        };
        let publisher = record
            .get("sessionRef")
            .and_then(Value::as_str)
            .map(crate::agent_hooks::probing::parse_global_session_ref)
            .and_then(|parsed| match parsed {
                (Some(project_id), Some(session_id)) => Some((project_id, session_id)),
                _ => None,
            });
        let chats = chats_showing(&db, &id, publisher);
        if chats.is_empty() {
            no_session.push(json!(id));
            continue;
        }
        let mut noted_chats = Vec::new();
        for (project_id, session_id) in &chats {
            match note_retired_in_session(&db, project_id, session_id, &id) {
                Ok(()) => noted_chats.push((project_id.clone(), session_id.clone())),
                Err(error) => log_failure(state, Some(&id), &error),
            }
        }
        if noted_chats.is_empty() {
            no_session.push(json!(id));
            continue;
        }
        // Record `retiredAt` on disk and in the memo before `set_removed` runs `refresh`, so the
        // refresh sees the page as retired immediately and flips `session_chat_resources` status
        // from `waiting` to `withdrawn` on the first pass instead of leaving stale `waiting` rows.
        note_retired(dir, &id);
        remember_retired(&id);
        super::one_question::take_back_card(state, &db, &record);
        super::user_actions::forget_active_change_request(dir, &id, None);
        let retired_title = record
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Live page");
        // The page that replaces this one (`carry_to_replacement`), unless the reader asked for
        // changes: that new version is one they wait for.
        let newest = record
            .pointer("/replacedBy/id")
            .and_then(Value::as_str)
            .filter(|_| record.get("changeRequest").is_none_or(Value::is_null));
        if let Some(newest) = newest {
            // Not only `noted_chats`: a coordinator puts off its thread's page, which is the
            // thread's own.
            for (project_id, session_id) in
                crate::session_chat_open_questions::sessions_putting_off(&db, &id)
            {
                if let Err(error) = crate::session_chat_open_questions::carry_later(
                    state,
                    &db,
                    &project_id,
                    &session_id,
                    &id,
                    newest,
                ) {
                    log_failure(state, Some(&id), &error);
                }
                if !noted_chats.contains(&(project_id.clone(), session_id.clone())) {
                    emit_frame(state, &project_id, &session_id);
                }
            }
        }
        let mut taken_back = 0;
        for (project_id, session_id) in &noted_chats {
            crate::coordinators::forget_unlinked_coordinator_pages(
                &db,
                &(project_id.clone(), session_id.clone()),
                std::slice::from_ref(&id),
            );
            crate::coordinators::drop_page_update(
                &db,
                &(project_id.clone(), session_id.clone()),
                retired_title,
            );
            if let Err(error) =
                crate::session_chat_open_questions::set_removed(state, project_id, session_id, &id)
            {
                log_failure(state, Some(&id), &error);
                continue;
            }
            taken_back += 1;
            // A page the reader had already dismissed changed no removed list, so no frame went
            // out.
            emit_frame(state, project_id, session_id);
        }
        if taken_back == 0 {
            no_session.push(json!(id));
            continue;
        }
        sections.extend(super::file_page::sections_of(dir, &id));
        retired.push(json!({
            "id": id,
            "title": record.get("title").and_then(Value::as_str).unwrap_or("Live page"),
            "chats": taken_back,
        }));
    }
    // A cover's sections answer to its agent only through the cover (file_page.rs
    // `page_for_cover_link`): retiring the cover takes them back too, so none keeps waiting on the
    // reader. Sections record their cover, never another section, so this goes one level deep.
    //
    // CDXC:SessionChat 2026-11-21 DECISION:
    // Security review of linked sections (Fable), smallest fix: "retiring a cover (ghostex page
    // retire, or a re-publish that replaces it) also retires the pages its links made, and a
    // retired cover's links open read-only".
    sections.retain(|id| {
        !given
            .iter()
            .any(|text| page_id_of(text).as_deref() == Some(id))
    });
    if !sections.is_empty() {
        let more = retire(state, &sections);
        retired.extend(more["retired"].as_array().cloned().unwrap_or_default());
    }
    json!({"retired": retired, "notFound": not_found, "noSession": no_session})
}

fn log_failure(state: &AppState, id: Option<&str>, error: &anyhow::Error) {
    let _ = state.logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: "visualPages.retireFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(error.to_string()),
        details: id.map(|id| json!({ "pageId": id })),
    });
}

/// The chats that show the page: its publishing session, and every session whose resource index
/// lists it or whose open questions still count it. Page ids are 32 random hex characters, so a
/// plain text match finds no other page.
pub(super) fn chats_showing(
    db: &rusqlite::Connection,
    id: &str,
    publisher: Option<(String, String)>,
) -> Vec<(String, String)> {
    let mut chats: Vec<(String, String)> = publisher.into_iter().collect();
    let found = db
        .prepare(&format!(
            "SELECT projectId, sessionId FROM session_chat_resources WHERE instr(pagesJson, ?1) > 0
            UNION SELECT projectId, sessionId FROM sessions
            WHERE instr(COALESCE(json_extract(runtimeSettingsJson, '$.{}'), ''), ?1) > 0",
            crate::session_chat_open_questions::RUNTIME_KEY
        ))
        .and_then(|mut statement| {
            statement
                .query_map(rusqlite::params![id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default();
    for chat in found {
        if !chats.contains(&chat) {
            chats.push(chat);
        }
    }
    chats
}

/// Whether each page seen by a refresh was retired, so its record is read once per run of
/// gxserver: `retiredAt` is written only by [`retire`], which updates this too.
fn retired_memo() -> &'static Mutex<HashMap<String, bool>> {
    static MEMO: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    MEMO.get_or_init(Default::default)
}

pub(super) fn remember_retired(id: &str) {
    if let Ok(mut memo) = retired_memo().lock() {
        memo.insert(id.to_string(), true);
    }
}

/// Clears `id` from the in-memory retirement cache (used when the user undoes "Withdraw page"
/// within the 10-second Undo window).
pub(crate) fn forget_retired(id: &str) {
    if let Ok(mut memo) = retired_memo().lock() {
        memo.insert(id.to_string(), false);
    }
}

/// Whether page `id` was retired or is deleted: either way it waits on nobody.
pub(crate) fn is_page_retired(dir: &std::path::Path, id: &str) -> bool {
    page_retired(dir, id) || super::gone::has_note(dir, id)
}

fn page_retired(dir: &std::path::Path, id: &str) -> bool {
    if let Some(known) = retired_memo()
        .lock()
        .ok()
        .and_then(|memo| memo.get(id).copied())
    {
        return known;
    }
    let retired =
        read_record_shared(dir, id).is_some_and(|record| record.get("retiredAt").is_some());
    if let Ok(mut memo) = retired_memo().lock() {
        memo.insert(id.to_string(), retired);
    }
    retired
}

/// Of `waiting` (pages this chat still counts), the ones their agent retired: each is marked
/// Replaced and removed here, as [`retire`] does, and returned so the caller stops counting it.
/// The caller (`session_chat_open_questions::refresh`) brings the count up to date itself.
pub(crate) fn take_back_retired_pages<'a>(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    waiting: impl Iterator<Item = &'a str>,
) -> Vec<String> {
    let dir = &state.paths.root_dir;
    let mut taken = Vec::new();
    let noted = read_retired_page_ids(db, project_id, session_id);
    for id in waiting {
        if !is_page_retired(dir, id) {
            continue;
        }
        // Both lists are bounded: a page either has dropped is not put back, or two pages would
        // push each other out on every refresh.
        if noted.iter().any(|known| known == id)
            || (noted.len() >= RETIRED_LIMIT && super::gone::has_note(dir, id))
        {
            taken.push(id.to_string());
            continue;
        }
        let result = note_retired_in_session(db, project_id, session_id, id).and_then(|()| {
            crate::session_chat_open_questions::remove_without_refresh(
                state, db, project_id, session_id, id,
            )
        });
        match result {
            Ok(_) => taken.push(id.to_string()),
            Err(error) => log_failure(state, Some(id), &error),
        }
    }
    taken
}

/// Synchronously retires earlier unretired copies from `source` already listed in `candidates`
/// (the publishing session's own `sessionChatPublishedPages` list) before the immediate open
/// questions refresh announces `newest`, avoiding any duplicate flash on a republish.
pub(crate) fn retire_earlier_in_candidates(
    state: &AppState,
    candidates: &[String],
    newest: &str,
    source: &str,
) {
    let earlier = earlier_pages_among(&state.paths.root_dir, candidates, source, newest);
    if !earlier.is_empty() {
        super::draft_carry::carry_to_replacement(&state.paths.root_dir, &earlier, newest);
        retire(state, &earlier);
    }
}

/// After `ghostex show` published `newest` from the file at `source`: the pages published from that
/// file before are retired in every chat that shows them, on a background thread. A chat that
/// holds both cards already reads the older one Replaced (gx-chat-core matches the block's
/// `source`); this also reaches a chat that shows only the older card.
pub(crate) fn retire_earlier_from_same_file(state: &Arc<AppState>, newest: &str, source: &str) {
    let (state, newest, source) = (state.clone(), newest.to_string(), source.to_string());
    tokio::task::spawn_blocking(move || {
        let earlier = prepare_retirement(&state.paths.root_dir, &source, &newest);
        if !earlier.is_empty() {
            retire(&state, &earlier);
        }
    });
}

/// A card cannot receive a draft, even when an older CLI kept a read-only copy.
/// Pages from this file in other chats may still have unsent answers.
fn prepare_retirement(dir: &std::path::Path, source: &str, newest: &str) -> Vec<String> {
    let earlier = earlier_pages_from(dir, source, newest);
    if read_record_shared(dir, newest)
        .is_none_or(|record| record.get(super::one_question::CARD_KEY).is_some())
    {
        return keep_unsent(dir, earlier).0;
    }
    super::draft_carry::carry_to_replacement(dir, &earlier, newest);
    earlier
}

/// Where a session keeps the pages its agent retired (page ids), beside the removed list.
///
/// CDXC:Coordinators 2026-11-16 DECISION:
/// User: a page an agent retires with `ghostex page retire` says Replaced on its card, not Seen or
/// Canceled, on the desktop and the phone, "even though it needs a separate list on gxserver";
/// older phones may keep showing Seen or Canceled. The chat frames carry the list as
/// `retiredPageIds` (gx-chat-core transcript/document.rs marks those cards Replaced).
const RETIRED_KEY: &str = "sessionChatPagesRetired";
/// How many retired pages a session keeps at most; the oldest are dropped first.
const RETIRED_LIMIT: usize = 500;

/// The pages this session's agent retired, for the chat's frames (`retiredPageIds`).
/// The same from a chat's settings.
pub(crate) fn retired_page_ids(runtime: &Value) -> Vec<String> {
    crate::domain::repository::kept_session::json_setting(runtime, RETIRED_KEY)
        .and_then(|ids| serde_json::from_value(ids).ok())
        .unwrap_or_default()
}

pub(crate) fn read_retired_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    use rusqlite::OptionalExtension;
    let value: Option<String> = db
        .query_row(
            &format!(
                "SELECT json_extract(runtimeSettingsJson, '$.{RETIRED_KEY}') FROM sessions WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![project_id, session_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten();
    value
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub(super) fn note_retired_in_session(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> anyhow::Result<()> {
    let mut ids = read_retired_page_ids(db, project_id, session_id);
    if ids.iter().any(|known| known == id) {
        return Ok(());
    }
    ids.push(id.to_string());
    if ids.len() > RETIRED_LIMIT {
        ids.drain(..ids.len() - RETIRED_LIMIT);
    }
    db.execute(
        &format!(
            r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{RETIRED_KEY}', json(?3))
            WHERE projectId = ?1 AND sessionId = ?2"#
        ),
        rusqlite::params![project_id, session_id, serde_json::to_string(&ids)?],
    )?;
    Ok(())
}

/// Removes `id` from `sessionChatPagesRetired` when the user undoes "Withdraw page" within 10s.
pub(super) fn unnote_retired_in_session(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> anyhow::Result<()> {
    let mut ids = read_retired_page_ids(db, project_id, session_id);
    let before = ids.len();
    ids.retain(|known| !known.eq_ignore_ascii_case(id));
    if ids.len() == before {
        return Ok(());
    }
    db.execute(
        &format!(
            r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{RETIRED_KEY}', json(?3))
            WHERE projectId = ?1 AND sessionId = ?2"#
        ),
        rusqlite::params![project_id, session_id, serde_json::to_string(&ids)?],
    )?;
    Ok(())
}

/// Sends the session's chat its state frame again, which carries `retiredPageIds`.
pub(super) fn emit_frame(state: &AppState, project_id: &str, session_id: &str) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    if let Ok(Some(session)) = repository.get_session(project_id, session_id) {
        crate::session_chat_interactive::emit_session_chat_prompt_state_frame(state, &session);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_keeps_other_chats_drafts_and_leaves_no_replacement_link() {
        use crate::visual_pages::store;
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let source = root.join("colors.html");
        let old = |draft: Value| {
            store::write_page_marked(
                root,
                "Colors",
                "<p>Colors</p>",
                None,
                Some(&source),
                &[
                    ("createdAt", json!("2020-01-01T00:00:00Z")),
                    ("draft", draft),
                ],
            )
            .unwrap()
        };
        let draft = json!({"fields": {"color": "blue"}});
        let picked = old(draft.clone());
        let untouched = old(Value::Null);
        let card = store::write_publication(
            root,
            "Colors",
            None,
            None,
            Some(&source),
            &[("questionCard", json!({"tag":"Q1"}))],
        )
        .unwrap();
        let retiring = prepare_retirement(root, &source.to_string_lossy(), &card);
        assert_eq!(retiring, [untouched.clone()]);
        assert_eq!(read_record_shared(root, &picked).unwrap()["draft"], draft);
        for id in [picked, untouched] {
            assert!(read_record_shared(root, &id)
                .unwrap()
                .get("replacedBy")
                .is_none());
        }
    }

    #[test]
    fn a_page_is_named_by_its_id_or_its_address() {
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(page_id_of(id).as_deref(), Some(id));
        assert_eq!(
            page_id_of(&format!(
                "http://127.0.0.1:1/visual/{}/?x=1",
                id.to_uppercase()
            ))
            .as_deref(),
            Some(id)
        );
        assert!(page_id_of("Q12").is_none());
    }
}
