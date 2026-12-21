//! `/api/chatQuestions`: `ghostex question show Q12` (or `G9jt7.Q12` for another chat's) reads
//! one question whole, found as the quote under a message finds it (question.rs), and
//! `ghostex question withdraw Q12...` withdraws any open question a session or coordinator holds
//! (work-item asks, Needs you to-dos, imported inline forms, chat forms, one-click questions, and
//! published or imported Live pages).

use std::collections::{HashMap, HashSet};

use ghostex_gx_chat_core::transcript::open_questions::AskerKind;
use serde_json::{json, Map, Value};

use super::question::find_question;
use super::quote::Scope;
use crate::domain::{DomainRepository, DomainStateError};
use crate::security::Principal;
use crate::storage::open_gxserver_database;

/// `/api/chatQuestions`: `ghostex question show` and `ghostex question withdraw`.
pub(crate) const CHAT_QUESTIONS_ENDPOINT: &str = "/api/chatQuestions";

/// Upper bound on tags expanded in one `withdraw` call.
const MAX_WITHDRAW_TAGS: usize = 200;

/// `/api/chatQuestions`, off the async workers: it reads the database and the chat's transcript.
pub(crate) async fn handle_chat_questions_http(
    state: std::sync::Arc<crate::server::AppState>,
    caller: Principal,
    endpoint_path: String,
    request_id: String,
    body: Value,
) -> crate::server::RoutedResponse {
    let params = match crate::domain::read_domain_rpc_params(&body) {
        Ok(params) => params,
        Err(error) => {
            return crate::server::domain_error_response(endpoint_path, request_id, error)
        }
    };
    let answer = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        handle_chat_questions_request(&state, &db, &caller, &params)
    })
    .await;
    match answer {
        Ok(Ok(value)) => crate::server::routed_json(
            Some(endpoint_path),
            axum::http::StatusCode::OK,
            crate::protocol::rpc_success(request_id, value),
        ),
        Ok(Err(error)) => crate::server::domain_error_response(endpoint_path, request_id, error),
        Err(error) => crate::server::domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: error.to_string(),
            },
        ),
    }
}

/// `/api/chatQuestions`:
/// - `{projectId, sessionId, op: "show", ref}`: each question `ref` names (`Q12`, `Q12.Q13`,
///   `G9jt7.Q12`) in the scope of the calling chat (its coordinator's too for a thread), or that
///   other chat's for a session in front.
/// - `{projectId, sessionId, op: "withdraw", refs: [...] | tags: [...] | ref}`: withdraws open
///   questions held by the target session (work-item asks, Needs you to-dos, transcript forms,
///   and published/imported Live pages). An active worker thread may withdraw asks on its own
///   attached work item(s), its own Needs you to-dos, and Live page questions held by its parent
///   coordinator (recording a passive-digest note on the coordinator).
fn handle_chat_questions_request(
    state: &crate::server::AppState,
    db: &rusqlite::Connection,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let bad = |message: String| DomainStateError {
        code: "invalidParams",
        message,
    };
    let op = text("op");
    match op.as_str() {
        "show" => handle_show(state, db, params, &text, &bad),
        "withdraw" => handle_withdraw(state, db, caller, params, &text, &bad),
        _ => Err(bad(format!(
            "chatQuestions does not know \"{op}\": use show or withdraw."
        ))),
    }
}

fn handle_show(
    state: &crate::server::AppState,
    db: &rusqlite::Connection,
    _params: &Map<String, Value>,
    text: &dyn Fn(&str) -> String,
    bad: &dyn Fn(String) -> DomainStateError,
) -> Result<Value, DomainStateError> {
    let written = text("ref");
    let reference =
        ghostex_gx_chat_core::transcript::item_references::parse_question_href(&format!(
            "{}{}",
            ghostex_gx_chat_core::transcript::item_references::QUESTION_LINK_SCHEME,
            written.trim_start_matches('#')
        ))
        .ok_or_else(|| {
            bad(format!(
                "\"{written}\" is not a question tag. Write it as Q12, or G9jt7.Q12 for another chat's."
            ))
        })?;
    let (project_id, session_id) = (text("projectId"), text("sessionId"));
    let scope = match &reference.session_id {
        Some(other) if *other != session_id => {
            Scope::of_session(db, other).ok_or_else(|| DomainStateError {
                code: "notFound",
                message: format!("This computer has no session {other}."),
            })?
        }
        _ => Scope::of(db, &project_id, &session_id),
    };
    let mut questions: Vec<Value> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for tag in &reference.tags {
        let written = match &reference.session_id {
            Some(session) => format!("{session}.{tag}"),
            None => tag.clone(),
        };
        match find_question(state, db, &scope, tag) {
            Some(found) => questions.push(found.json(&written)),
            None => missing.push(written),
        }
    }
    if questions.is_empty() {
        return Err(DomainStateError {
            code: "notFound",
            message: format!(
                "Ghostex has nothing tagged {} in this chat.",
                missing.join(", ")
            ),
        });
    }
    Ok(json!({ "questions": questions, "missing": missing }))
}

/// Expands tag tokens (`Q12`, `Q12.Q13`, `Q12,Q13`, `Q977-Q984`, `Q977..Q984`, `Q977\u{2013}Q984`)
/// into deduplicated uppercased tags, preserving order.
pub(crate) fn expand_question_tags(raw_tokens: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_tag = |tag: String| -> Result<(), String> {
        let upper = tag.to_ascii_uppercase();
        if seen.insert(upper.clone()) {
            if out.len() >= MAX_WITHDRAW_TAGS {
                return Err(format!(
                    "At most {MAX_WITHDRAW_TAGS} question tags can be withdrawn in one call."
                ));
            }
            out.push(upper);
        }
        Ok(())
    };
    for raw in raw_tokens {
        for piece in raw.split([',', ';', ' ', '\t', '\n']) {
            let piece = piece.trim().trim_start_matches('#');
            if piece.is_empty() {
                continue;
            }
            if let Some((start_s, end_s)) = split_q_range(piece) {
                let Some(start) = parse_q_number(start_s) else {
                    return Err(format!("\"{piece}\" is not a valid question tag range."));
                };
                let Some(end) = parse_q_number(end_s) else {
                    return Err(format!("\"{piece}\" is not a valid question tag range."));
                };
                if end < start {
                    return Err(format!(
                        "Question tag range \"{piece}\" ends before it starts."
                    ));
                }
                if end - start >= MAX_WITHDRAW_TAGS as u64 {
                    return Err(format!(
                        "Question tag range \"{piece}\" exceeds the {MAX_WITHDRAW_TAGS}-tag limit."
                    ));
                }
                for n in start..=end {
                    push_tag(format!("Q{n}"))?;
                }
                continue;
            }
            if let Some(parsed) =
                ghostex_gx_chat_core::transcript::item_references::parse_question_href(&format!(
                    "{}{piece}",
                    ghostex_gx_chat_core::transcript::item_references::QUESTION_LINK_SCHEME
                ))
            {
                for tag in parsed.tags {
                    push_tag(tag)?;
                }
                continue;
            }
            return Err(format!(
                "\"{piece}\" is not a question tag (use Q12 or a range like Q977-Q984)."
            ));
        }
    }
    Ok(out)
}

fn split_q_range(text: &str) -> Option<(&str, &str)> {
    for sep in ["..", "\u{2013}", "-"] {
        if let Some((left, right)) = text.split_once(sep) {
            if parse_q_number(left).is_some() && parse_q_number(right).is_some() {
                return Some((left, right));
            }
        }
    }
    None
}

fn parse_q_number(text: &str) -> Option<u64> {
    let digits = text.trim().strip_prefix(['Q', 'q'])?;
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

fn handle_withdraw(
    state: &crate::server::AppState,
    db: &rusqlite::Connection,
    caller: &Principal,
    params: &Map<String, Value>,
    text: &dyn Fn(&str) -> String,
    bad: &dyn Fn(String) -> DomainStateError,
) -> Result<Value, DomainStateError> {
    let mut raw_tokens: Vec<String> = Vec::new();
    for key in ["tags", "refs"] {
        if let Some(arr) = params.get(key).and_then(Value::as_array) {
            for val in arr {
                if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    raw_tokens.push(s.to_string());
                }
            }
        }
    }
    let single = text("ref");
    if !single.is_empty() {
        raw_tokens.push(single);
    }
    if raw_tokens.is_empty() {
        return Err(bad(
            "withdraw needs at least one question tag (e.g. Q977 or Q977-Q984).".to_string(),
        ));
    }
    let tags = expand_question_tags(&raw_tokens).map_err(bad)?;
    if tags.is_empty() {
        return Err(bad(
            "withdraw needs at least one question tag (e.g. Q977 or Q977-Q984).".to_string(),
        ));
    }

    let req_pid = text("projectId");
    let req_sid = text("sessionId");
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());

    // Resolve caller scope and enforce session isolation.
    let mut worker_context: Option<((String, String), String, (String, String))> = None;
    let target_key: (String, String) = match caller {
        Principal::Session {
            project_id: caller_pid,
            session_id: caller_sid,
            ..
        } => {
            let caller_key = (caller_pid.clone(), caller_sid.clone());
            let active_coord = crate::coordinators::read_thread(db, caller_pid, caller_sid)
                .ok()
                .flatten()
                .filter(|t| !t.is_resolved())
                .map(|t| t.coordinator_key());
            let requested = (!req_pid.is_empty() && !req_sid.is_empty())
                .then(|| (req_pid.clone(), req_sid.clone()));
            if let Some(coord) = active_coord {
                if let Some(ref req) = requested {
                    if *req != caller_key && *req != coord {
                        return Err(DomainStateError {
                            code: "forbidden",
                            message: "A worker thread can only withdraw questions on its own item or Live pages held by its own coordinator.".to_string(),
                        });
                    }
                }
                let thread_title = repository
                    .get_session(caller_pid, caller_sid)
                    .ok()
                    .flatten()
                    .and_then(|s| s.get("title").and_then(Value::as_str).map(str::to_string))
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| caller_sid.clone());
                worker_context = Some((caller_key, thread_title, coord.clone()));
                coord
            } else {
                if let Some(ref req) = requested {
                    if *req != caller_key {
                        return Err(DomainStateError {
                            code: "forbidden",
                            message: "A session can only withdraw questions it holds itself."
                                .to_string(),
                        });
                    }
                }
                caller_key
            }
        }
        _ => {
            if req_pid.is_empty() || req_sid.is_empty() {
                return Err(bad(
                    "withdraw needs projectId and sessionId (pass --session or run inside a Ghostex session).".to_string(),
                ));
            }
            let key = (req_pid, req_sid);
            if repository.get_session(&key.0, &key.1)?.is_none() {
                return Err(DomainStateError::not_found(format!(
                    "No such session {}:{}.",
                    key.0, key.1
                )));
            }
            key
        }
    };

    let wanted: HashSet<String> = tags.iter().cloned().collect();
    let now_ts = now_ms();
    let mut handled: HashMap<String, Value> = HashMap::new();
    let mut forbidden: Vec<Value> = Vec::new();
    let mut forbidden_tags: HashSet<String> = HashSet::new();
    let mut board_changed = false;

    // 1. Open work-item asks on `target_key`.
    let allowed_worker_items: Option<HashSet<i64>> = worker_context.as_ref().map(|(wkey, ..)| {
        crate::coordinators::list_work_items(db, &target_key)
            .unwrap_or_default()
            .into_iter()
            .filter(|item| item.dropped_at.is_none() && item.has_thread(&wkey.0, &wkey.1))
            .map(|item| item.number)
            .collect()
    });
    if let Some(ref owned_items) = allowed_worker_items {
        // Check if any requested tag belongs to an open ask on another work item of the coordinator.
        for item in crate::coordinators::list_work_items(db, &target_key).unwrap_or_default() {
            if item.dropped_at.is_some() || owned_items.contains(&item.number) {
                continue;
            }
            for ask in &item.asks {
                let upper = ask.tag.to_ascii_uppercase();
                if ask.is_open() && wanted.contains(&upper) && forbidden_tags.insert(upper.clone())
                {
                    forbidden.push(json!({
                        "tag": upper,
                        "reason": format!(
                            "{upper} is an open ask on {} (another line of work); only its own thread or the coordinator can withdraw it.",
                            item.reference()
                        ),
                    }));
                }
            }
        }
    }
    let ask_items: HashSet<String> = if let Some(ref owned_items) = allowed_worker_items {
        crate::coordinators::list_work_items(db, &target_key)
            .unwrap_or_default()
            .into_iter()
            .filter(|item| item.dropped_at.is_none() && owned_items.contains(&item.number))
            .flat_map(|item| {
                item.asks
                    .into_iter()
                    .filter(|ask| ask.is_open())
                    .map(|ask| ask.tag.to_ascii_uppercase())
            })
            .filter(|tag| wanted.contains(tag))
            .collect()
    } else {
        wanted.clone()
    };
    if !ask_items.is_empty() {
        let removed_asks = crate::coordinators::withdraw_asks_with(db, &target_key, |tag, _| {
            ask_items.contains(&tag.to_ascii_uppercase())
        })?;
        for (item_ref, tag) in removed_asks {
            let upper = tag.to_ascii_uppercase();
            board_changed = true;
            handled.insert(
                upper.clone(),
                json!({
                    "tag": upper,
                    "source": "workItem",
                    "item": item_ref,
                }),
            );
        }
    }

    // 2. Open Needs you to-dos (including inline forms imported by `coordinator import`).
    let todo_target = if let Some((ref wkey, ..)) = worker_context {
        // Check coordinator's own to-dos: workers cannot withdraw arbitrary coordinator to-dos.
        if let Ok(Some(coord_session)) = repository.get_session(&target_key.0, &target_key.1) {
            let rec = crate::session_needs_you::NeedsYouRecord::of(&coord_session);
            for item in &rec.open {
                let upper = item.tag.to_ascii_uppercase();
                if wanted.contains(&upper)
                    && !handled.contains_key(&upper)
                    && forbidden_tags.insert(upper.clone())
                {
                    forbidden.push(json!({
                        "tag": upper,
                        "reason": format!(
                            "{upper} is a coordinator Needs you to-do; only the coordinator can withdraw it."
                        ),
                    }));
                }
            }
        }
        wkey
    } else {
        &target_key
    };
    let dropped_todos = crate::session_needs_you::withdraw_todos_with(
        state,
        db,
        &todo_target.0,
        &todo_target.1,
        |tag, _| {
            let upper = tag.to_ascii_uppercase();
            wanted.contains(&upper) && !handled.contains_key(&upper)
        },
    )?;
    for tag in dropped_todos {
        let upper = tag.to_ascii_uppercase();
        handled.insert(
            upper.clone(),
            json!({
                "tag": upper,
                "source": "needsYou",
            }),
        );
    }

    // 3. Open Live pages (unpasted/imported/worker-published or pasted) and transcript forms on
    // `target_key`. Worker threads may withdraw open Live page questions held by their parent
    // coordinator (recording a digest note), but not arbitrary transcript forms of the coordinator.
    let open_askers =
        crate::session_chat_open_questions::open_askers(state, &target_key.0, &target_key.1);
    let mut tags_to_persist: Vec<String> = Vec::new();
    let mut persist_ts = now_ts;
    let mut pages_to_retire: Vec<String> = Vec::new();
    let mut affected_page_titles: HashMap<String, String> = HashMap::new();
    let mut retired_page_set: HashSet<String> = HashSet::new();
    let mut needs_refresh = false;

    for asker in &open_askers {
        let asker_tags: Vec<String> = asker
            .waiting_tags()
            .into_iter()
            .map(|t| t.to_ascii_uppercase())
            .collect();
        let matched: Vec<String> = asker_tags
            .iter()
            .filter(|t| {
                wanted.contains(*t) && !handled.contains_key(*t) && !forbidden_tags.contains(*t)
            })
            .cloned()
            .collect();
        if matched.is_empty() {
            continue;
        }
        if asker.kind == AskerKind::Form && worker_context.is_some() {
            for upper in matched {
                if forbidden_tags.insert(upper.clone()) {
                    forbidden.push(json!({
                        "tag": upper,
                        "reason": format!(
                            "{upper} is in the coordinator's own chat form; only the coordinator can withdraw it."
                        ),
                    }));
                }
            }
            continue;
        }
        let all_cleared = asker_tags.iter().all(|t| matched.contains(t));
        let page_title = if asker.kind == AskerKind::Page {
            let title = crate::visual_pages::page_title(&state.paths.root_dir, &asker.id)
                .unwrap_or_else(|| "Live page".to_string());
            affected_page_titles.insert(asker.id.clone(), title.clone());
            Some(title)
        } else {
            None
        };
        if let Some(asked_at) = asker.asked_at() {
            persist_ts = persist_ts.max(asked_at);
        }
        for upper in matched {
            tags_to_persist.push(upper.clone());
            let mut row = json!({
                "tag": upper,
                "source": if asker.kind == AskerKind::Page { "page" } else { "form" },
            });
            if let Some(ref title) = page_title {
                row["page"] = json!({ "id": asker.id, "title": title });
                row["pageRetired"] = json!(all_cleared);
            } else {
                row["formId"] = json!(asker.id);
            }
            handled.insert(upper, row);
        }
        if asker.kind == AskerKind::Page && all_cleared {
            if retired_page_set.insert(asker.id.clone()) {
                pages_to_retire.push(asker.id.clone());
            }
        } else {
            needs_refresh = true;
        }
    }

    if !tags_to_persist.is_empty() {
        crate::session_chat_open_questions::record_withdrawn_tags(
            db,
            &target_key.0,
            &target_key.1,
            &tags_to_persist,
            persist_ts,
        )
        .map_err(|err| DomainStateError {
            code: "internalError",
            message: format!("Could not record withdrawn tags: {err}"),
        })?;
    }
    if !pages_to_retire.is_empty() {
        let _ = crate::visual_pages::retire_pages(state, &pages_to_retire);
    }
    if needs_refresh || !tags_to_persist.is_empty() {
        crate::session_chat_open_questions::refresh(state, &target_key.0, &target_key.1, None);
    }
    if board_changed {
        for (pid, sid) in crate::coordinators::refresh_coordinator_panels(db, &repository) {
            crate::server::republish_session_chat(state, &pid, &sid);
        }
    }

    // Build ordered outputs and classify any remaining tags as alreadySettled vs notFound.
    let scope = Scope::of(db, &target_key.0, &target_key.1);
    let mut withdrawn: Vec<Value> = Vec::new();
    let mut already_settled: Vec<Value> = Vec::new();
    let mut not_found: Vec<String> = Vec::new();
    let mut worker_digest_tags: Vec<String> = Vec::new();

    for tag in &tags {
        if let Some(mut entry) = handled.remove(tag) {
            if let Some((_, _, ref coord)) = worker_context {
                let coord_ref = crate::ids::create_global_session_ref(
                    state.metadata.server_id.as_str(),
                    &coord.0,
                    &coord.1,
                );
                entry["viaCoordinator"] = json!(true);
                entry["coordinatorRef"] = json!(coord_ref);
                worker_digest_tags.push(tag.clone());
            }
            withdrawn.push(entry);
            continue;
        }
        if forbidden_tags.contains(tag) {
            continue;
        }
        if let Some(found) = find_question(state, db, &scope, tag) {
            let info = found.json(tag);
            already_settled.push(json!({
                "tag": tag,
                "state": info["state"],
                "source": info["source"],
            }));
        } else {
            not_found.push(tag.clone());
        }
    }

    if let (Some((_, ref thread_title, ref coord)), false) =
        (&worker_context, worker_digest_tags.is_empty())
    {
        let tag_summary =
            ghostex_gx_chat_core::transcript::open_questions::tag_range(&worker_digest_tags);
        let retired_note = if pages_to_retire.is_empty() {
            String::new()
        } else {
            let names: Vec<String> = pages_to_retire
                .iter()
                .map(|id| {
                    let title = affected_page_titles
                        .get(id)
                        .map(String::as_str)
                        .unwrap_or("Live page");
                    format!("\"{title}\" ({id})")
                })
                .collect();
            format!(" and retired Live page {}", names.join(", "))
        };
        crate::coordinators::record_coordinator_digest(
            db,
            coord,
            &format!("Thread \"{thread_title}\" withdrew {tag_summary}{retired_note}."),
        );
    }

    if withdrawn.is_empty() && already_settled.is_empty() {
        if !forbidden.is_empty() {
            let msg = forbidden
                .iter()
                .filter_map(|row| row.get("reason").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            return Err(DomainStateError {
                code: "forbidden",
                message: msg,
            });
        }
        return Err(DomainStateError {
            code: "notFound",
            message: format!(
                "Ghostex has nothing tagged {} in this chat.",
                not_found.join(", ")
            ),
        });
    }

    let mut out = json!({
        "withdrawn": withdrawn,
        "alreadySettled": already_settled,
        "notFound": not_found,
        "retiredPages": pages_to_retire,
    });
    if !forbidden.is_empty() {
        out["forbidden"] = Value::Array(forbidden);
    }
    Ok(out)
}
