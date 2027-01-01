use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::{
    domain::{read_domain_rpc_params, DomainStateError},
    protocol::rpc_success,
    server::{domain_error_response, routed_json, AppState, RoutedResponse},
};

use super::{
    serve::VISUAL_PAGE_ROUTE_PREFIX,
    store::{
        clip_chars, is_requested_page, note_awaits_seen, note_requested_page, note_thread_origin,
        page_source_path, write_page, VISUAL_PAGE_MAX_BYTES, VISUAL_PAGE_TITLE_MAX_CHARS,
    },
};

pub(crate) const PUBLISH_VISUAL_PAGE_ENDPOINT: &str = "/api/publishVisualPage";
/// The JSON body carries the page as an escaped string, which can grow it to twice its size.
pub(crate) const PUBLISH_VISUAL_PAGE_BODY_LIMIT_BYTES: usize =
    2 * VISUAL_PAGE_MAX_BYTES + 64 * 1024;

/// `/api/publishVisualPage` `{title, html, sessionRef?, sourcePath?, awaitsSeen?}`: stores a page
/// `ghostex show` prepared and answers `{id, title, path}`, where `path` is the `/visual/<id>`
/// route that serves it. `sourcePath` is the HTML file it was prepared from, kept for Refresh
/// (`source.rs`). `awaitsSeen` marks a page that asks nothing as waiting until the reader marks it
/// seen.
///
/// CDXC:SessionChat 2026-11-11 DECISION:
/// User, of the dock above the chat box that lists what needs him: "and if it's just a page that i can look at (doesn't have questions) then still show it but i need to scroll to bottom and reply with Mark as read and should have area to reply on the document of course". `ghostex show` sends `awaitsSeen: true` for a page with no `<gx-questions>` and no `ghostex.submit` of its own, and prints `"awaitsSeen": true` in its block. The kit then ends the page with a reply box and Mark as read (kit.rs `SEEN_FOOTER`), which posts `{"seen": true, "reply": …}` through the page's answers route, so gxserver stores it and tells the publishing agent as it does a page's answers. Until then the chat counts the page as waiting (packages/gx-chat-core/src/transcript/open_questions.rs) and the page window's hidden tab shows its dot (questions.rs `questions_left_in`). Only pages published from now on carry the mark: a page published before it has no `awaitsSeen` on its record or its block, so it neither shows the footer nor waits in the dock. Older apps and phones read neither field and treat the page as before.
pub(crate) fn handle_publish_visual_page_http(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let Some(html) = params
        .get("html")
        .and_then(Value::as_str)
        .filter(|html| !html.trim().is_empty())
    else {
        return bad_request(
            endpoint_path,
            request_id,
            "publishVisualPage requires html.",
        );
    };
    if html.len() > VISUAL_PAGE_MAX_BYTES {
        return bad_request(
            endpoint_path,
            request_id,
            "The page is larger than the 8 MiB limit.",
        );
    }
    let Some(title) = text("title").map(|title| clip_chars(title, VISUAL_PAGE_TITLE_MAX_CHARS))
    else {
        return bad_request(
            endpoint_path,
            request_id,
            "publishVisualPage requires title.",
        );
    };
    let source_buf = text("sourcePath")
        .map(crate::coordinators::normalize_source_path)
        .filter(|path| path.is_absolute() && path.is_file());
    let remote_source_buf = text("remoteSourcePath")
        .map(crate::coordinators::normalize_source_path)
        .filter(|path| path.is_absolute());
    let source = source_buf.as_deref();
    let awaits_seen = params.get("awaitsSeen").and_then(Value::as_bool) == Some(true);
    let session_ref = text("sessionRef");
    let keep_local = params.get("keepLocal").and_then(Value::as_bool) == Some(true);
    let replaces: Vec<String> = params
        .get("replaces")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .take(50)
                .collect()
        })
        .unwrap_or_default();
    // `ghostex show` can say that a page's one question went out as a buttons card (one_question.rs).
    let mut stays_page = String::new();
    if params.get("oneQuestionCard").and_then(Value::as_bool) == Some(true) {
        match super::one_question::publish(
            state,
            caller,
            &title,
            html,
            session_ref,
            source,
            &replaces,
        ) {
            Ok(card) => {
                if let Some(about) = text("about") {
                    let _ = super::card_pages::note_made(state, caller, about, &card.id, &title);
                }
                if let Some(purpose) =
                    text("purpose").and_then(crate::coordinators::LinkPurpose::parse)
                {
                    super::store::note_page_purpose(&state.paths.root_dir, &card.id, purpose);
                }
                crate::telemetry::feature_used("live_page", "one_question_card", Some("cli"));
                crate::library::note_published(&card.id);
                return routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(
                        request_id,
                        json!({
                            "id": &card.id,
                            "title": title,
                            "path": format!("{VISUAL_PAGE_ROUTE_PREFIX}{}", card.id),
                            "questionCard": {
                                "tag": card.tag,
                                "answers": card.answers,
                                "coordinator": card.coordinator,
                                "linked": card.linked,
                            },
                        }),
                    ),
                );
            }
            Err(why) => stays_page = why,
        }
    }
    let outcome = match publish_page_detailed(
        state,
        Some(caller),
        &title,
        html,
        session_ref,
        source,
        awaits_seen,
        keep_local,
        &replaces,
    ) {
        Ok(outcome) => outcome,
        Err(PublishError::Refused(refusal)) => {
            return bad_request(endpoint_path, request_id, &refusal)
        }
        Err(PublishError::Io(error)) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: format!("Could not save the page: {error}"),
                },
            )
        }
    };
    let id = outcome.id;
    // `ghostex show --about <page>#<card>`: the page a card asked for (card_pages.rs).
    let about =
        text("about").map(|about| super::card_pages::note_made(state, caller, about, &id, &title));
    // `ghostex show --purpose <word>`: what the page is for, read by a Finished card linking it
    // (coordinators/link_purpose.rs). An unknown word is refused by the CLI and ignored here.
    if let Some(purpose) = text("purpose").and_then(crate::coordinators::LinkPurpose::parse) {
        super::store::note_page_purpose(&state.paths.root_dir, &id, purpose);
    }
    if source.is_none() {
        if let (Some(remote_source), Some((project_id, session_id))) = (
            remote_source_buf.as_deref(),
            session_ref
                .map(crate::agent_hooks::probing::parse_global_session_ref)
                .and_then(|parts| match parts {
                    (Some(project_id), Some(session_id)) => Some((project_id, session_id)),
                    _ => None,
                }),
        ) {
            if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
                crate::coordinators::note_page_shown(
                    &db,
                    &(project_id, session_id),
                    &title,
                    Some(remote_source),
                    &id,
                );
            }
        }
    }
    // Here, not in `publish_page`: forward.rs also calls that to copy a thread's page to its
    // coordinator, which is not another page. Only the `ghostex` CLI calls this route.
    crate::telemetry::feature_used("live_page", "published", Some("cli"));
    if session_ref.is_some() {
        crate::achievements::note(state, "show-me");
    }
    super::picture_maker::published(&state.paths, &id);
    crate::library::note_published(&id);
    let mut payload = json!({
        "id": &id,
        "title": title,
        "path": format!("{VISUAL_PAGE_ROUTE_PREFIX}{id}"),
    });
    if !stays_page.is_empty() {
        payload["staysPage"] = json!(stays_page);
    }
    if outcome.forwarded_to_coordinator {
        payload["forwardedToCoordinator"] = json!(true);
        if let Some(coord_ref) = outcome.coordinator_ref {
            payload["coordinatorRef"] = json!(coord_ref);
        }
    }
    if outcome.forwarded_to_lead {
        payload["forwardedToLead"] = json!(true);
        if let Some(lead_ref) = outcome.lead_ref {
            payload["leadRef"] = json!(lead_ref);
        }
    }
    if outcome.auto_surfaced_in_inbox {
        payload["autoSurfacedInInbox"] = json!(true);
    }
    if !outcome.assigned_tags.is_empty() {
        payload["assignedTags"] = json!(outcome.assigned_tags);
        // Every tag the page asks now, the author's own included, for the block `show` prints.
        payload["questionTags"] = json!(outcome.question_tags);
    }
    if let Some(html) = super::store::read_page(&state.paths.root_dir, &id) {
        let numbers = super::source::section_numbers_json(&String::from_utf8_lossy(&html));
        if numbers
            .as_array()
            .is_some_and(|numbers| !numbers.is_empty())
        {
            payload["numbers"] = numbers;
        }
    }
    match about {
        Some(Ok(())) => payload["aboutCard"] = json!(true),
        Some(Err(why)) => payload["aboutProblem"] = json!(why),
        None => {}
    }
    if !outcome.retired.is_empty() {
        payload["retired"] = Value::Array(outcome.retired);
    }
    if !outcome.retire_not_found.is_empty() {
        payload["retireNotFound"] = Value::Array(outcome.retire_not_found);
    }
    if !outcome.retire_forbidden.is_empty() {
        payload["retireForbidden"] = Value::Array(outcome.retire_forbidden);
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, payload),
    )
}

/// Why [`publish_page`] did not store the page.
#[derive(Debug)]
pub(crate) enum PublishError {
    /// One of its question tags already belongs to another question in that chat.
    Refused(String),
    Io(std::io::Error),
}

/// Outcome of [`publish_page_detailed`], reporting direct coordinator routing and any auto-assigned Q tags.
pub(crate) struct PublishOutcome {
    pub(crate) id: String,
    pub(crate) forwarded_to_coordinator: bool,
    pub(crate) forwarded_to_lead: bool,
    pub(crate) auto_surfaced_in_inbox: bool,
    pub(crate) coordinator_ref: Option<String>,
    pub(crate) lead_ref: Option<String>,
    pub(crate) assigned_tags: Vec<String>,
    pub(crate) question_tags: Vec<String>,
    pub(crate) retired: Vec<Value>,
    pub(crate) retire_not_found: Vec<Value>,
    pub(crate) retire_forbidden: Vec<Value>,
}

struct WorkerOrigin {
    worker_key: (String, String),
    worker_ref: String,
    thread_title: String,
    target_key: (String, String),
    target_ref: String,
    is_lead: bool,
}

/// Stores an internal gxserver-generated page (e.g. Coordinators v2 "Look at the numbers" or the
/// interactive v1 -> v2 Import checklist) with explicit record `marks` from its first write.
pub(crate) fn publish_system_page(
    state: &Arc<AppState>,
    title: &str,
    html: &str,
    session_ref: Option<&str>,
    marks: &[(&str, Value)],
) -> std::io::Result<String> {
    super::store::write_page_marked(&state.paths.root_dir, title, html, session_ref, None, marks)
}

/// Stores a prepared page for the session `session_ref` (a global ref) and returns its id: the
/// steps `/api/publishVisualPage` takes, also used to show a coordinator's thread's page in the
/// coordinator's own chat (forward.rs) and turn-end fallback status pages (stop_guard.rs).
pub(crate) fn publish_page(
    state: &Arc<AppState>,
    title: &str,
    html: &str,
    session_ref: Option<&str>,
    source: Option<&std::path::Path>,
    awaits_seen: bool,
) -> Result<String, PublishError> {
    publish_page_detailed(
        state,
        None,
        title,
        html,
        session_ref,
        source,
        awaits_seen,
        false,
        &[],
    )
    .map(|outcome| outcome.id)
}

/// CDXC:SessionChat 2026-12-30 DECISION:
/// User (Q3650 on #3244 follow-up): `ghostex show --keep-local` sends `keepLocal` so a worker of a
/// lead (such as a sub-lead talking directly to the user) can keep a Live page in the chat that
/// made it instead of forwarding it to its lead. Only for workers of a lead: threads of a
/// coordinator keep going to the coordinator's Inbox and are refused with one clear line.
const KEEP_LOCAL_COORDINATOR_REFUSAL: &str = "Refused: --keep-local is only for workers of a lead; coordinator threads always publish to their coordinator's Inbox.";

fn resolve_worker_origin(
    state: &Arc<AppState>,
    caller_key: &(String, String),
    keep_local: bool,
) -> Result<Option<WorkerOrigin>, PublishError> {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return Ok(None);
    };
    let repo = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let (target_key, thread_title, is_lead) = if let Some(thread) =
        crate::coordinators::read_thread(&db, &caller_key.0, &caller_key.1)
            .ok()
            .flatten()
            .filter(|t| !t.is_resolved())
    {
        if keep_local {
            return Err(PublishError::Refused(
                KEEP_LOCAL_COORDINATOR_REFUSAL.to_string(),
            ));
        }
        let coord_key = thread.coordinator_key();
        if !crate::coordinators::is_coordinator_v2(&db, &coord_key) {
            return Ok(None);
        }
        let title = repo
            .get_session(&caller_key.0, &caller_key.1)
            .ok()
            .flatten()
            .and_then(|s| s.get("title").and_then(Value::as_str).map(str::to_string))
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| caller_key.1.clone());
        (coord_key, title, false)
    } else if let Some(link) =
        crate::agents::lead_links::read_lead_link(&db, &caller_key.0, &caller_key.1)
            .ok()
            .flatten()
    {
        if keep_local {
            return Ok(None);
        }
        let lead_key = link.lead_key();
        if repo
            .get_session(&lead_key.0, &lead_key.1)
            .ok()
            .flatten()
            .is_none()
        {
            return Ok(None);
        }
        let title = repo
            .get_session(&caller_key.0, &caller_key.1)
            .ok()
            .flatten()
            .and_then(|s| s.get("title").and_then(Value::as_str).map(str::to_string))
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| caller_key.1.clone());
        (lead_key, title, true)
    } else {
        // Automation runs configured with `reportTo` pointing at a live v2 coordinator
        // forward `ghostex show` pages straight onto that coordinator's Inbox (#1459).
        let Some(session) = repo
            .get_session(&caller_key.0, &caller_key.1)
            .ok()
            .flatten()
        else {
            return Ok(None);
        };
        let Some(target) = crate::automations::automation_reports_to_of(&session) else {
            return Ok(None);
        };
        if target.project_id == caller_key.0 && target.session_id == caller_key.1 {
            return Ok(None);
        }
        let coord_key = (target.project_id, target.session_id);
        if !crate::coordinators::is_coordinator_v2(&db, &coord_key) {
            return Ok(None);
        }
        if crate::automations::live_session_title(&repo, &coord_key.0, &coord_key.1).is_none() {
            return Ok(None);
        }
        if keep_local {
            return Err(PublishError::Refused(
                KEEP_LOCAL_COORDINATOR_REFUSAL.to_string(),
            ));
        }
        (
            coord_key,
            format!("Automation: {}", target.automation_name),
            false,
        )
    };
    let worker_ref = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        &caller_key.0,
        &caller_key.1,
    );
    let target_ref = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        &target_key.0,
        &target_key.1,
    );
    Ok(Some(WorkerOrigin {
        worker_key: caller_key.clone(),
        worker_ref,
        thread_title,
        target_key,
        target_ref,
        is_lead,
    }))
}

#[allow(clippy::too_many_arguments)]
fn publish_page_detailed(
    state: &Arc<AppState>,
    caller: Option<&crate::security::Principal>,
    title: &str,
    html: &str,
    session_ref: Option<&str>,
    source: Option<&std::path::Path>,
    awaits_seen: bool,
    keep_local: bool,
    replaces: &[String],
) -> Result<PublishOutcome, PublishError> {
    // Here too, so an older `ghostex` or another computer's page cannot get past it.
    if let Some(refusal) = super::doubled_page_refusal(html) {
        return Err(PublishError::Refused(refusal));
    }
    let raw_publisher = session_ref
        .map(crate::agent_hooks::probing::parse_global_session_ref)
        .and_then(|parts| match parts {
            (Some(project_id), Some(session_id)) => Some((project_id, session_id)),
            _ => None,
        });
    if raw_publisher
        .as_ref()
        .is_some_and(|(project_id, _)| crate::autopilot::is_supervisor_project_id(project_id))
    {
        return Err(PublishError::Refused(
            crate::autopilot::NOBODY_READS_THIS_CHAT.to_string(),
        ));
    }
    // Coordinators v2 and Leads: when an unresolved local worker thread or linked lead worker
    // publishes a validated page via `ghostex show`, publish it directly onto its parent
    // coordinator's Inbox or lead's chat (`sessionRef = target_ref`) with `fromThread` and
    // `replyToSessionRef` metadata so user answers route straight back to the worker.
    // `keepLocal` suppresses forwarding ONLY for workers of a lead; coordinator threads (and
    // coordinator-bound automations) are refused so their pages always reach the Inbox.
    let worker_origin: Option<WorkerOrigin> = match raw_publisher.as_ref() {
        Some(caller_key) => resolve_worker_origin(state, caller_key, keep_local)?,
        None => None,
    };
    let effective_ref_owned: Option<String> = worker_origin
        .as_ref()
        .map(|origin| origin.target_ref.clone())
        .or_else(|| session_ref.map(str::to_string));
    let effective_ref = effective_ref_owned.as_deref();
    let publisher = worker_origin
        .as_ref()
        .map(|origin| origin.target_key.clone())
        .or(raw_publisher);

    // Coordinators v2: auto-assign fresh monotonic `Q<n>` tags for `tag="auto"` / `tag="Q?"` /
    // empty tags, AND automatically re-tag colliding question tags on worker-published pages so
    // parallel worker threads never collide or need `ghostex coordinator next-tag`.
    let (final_html, assigned_tags) = if let Some(key) = &publisher {
        rewrite_question_tags_if_needed(state, key, html, source, worker_origin.is_some(), replaces)
    } else {
        (html.to_string(), Vec::new())
    };
    let parsed_questions = super::questions::parse_questions(&final_html);
    let tags = super::questions::tags_of(&parsed_questions);
    let asks = !parsed_questions.is_empty() || final_html.contains("ghostex.submit(");
    if let (Some(key), false) = (&publisher, tags.is_empty()) {
        if let Some(refusal) = taken_tag_refusal(state, key, &tags, source, replaces) {
            return Err(PublishError::Refused(refusal));
        }
    }
    let final_html = super::section_numbers::number_sections(
        &final_html,
        replaced_html(state, publisher.as_ref(), source, replaces).as_deref(),
    );
    let id = write_page(
        &state.paths.root_dir,
        title,
        &final_html,
        effective_ref,
        source,
    )
    .map_err(PublishError::Io)?;
    super::videos::prepare_copies(&final_html);
    if awaits_seen {
        let _ = note_awaits_seen(&state.paths.root_dir, &id);
        if shows_pictures(html) {
            let _ = super::store::note_has_pictures(&state.paths.root_dir, &id);
        }
    }
    if let Some(origin) = &worker_origin {
        let from_thread = json!({
            "projectId": origin.worker_key.0,
            "sessionId": origin.worker_key.1,
            "globalRef": origin.worker_ref,
            "title": origin.thread_title,
        });
        let reply_ref = (!awaits_seen && asks).then_some(origin.worker_ref.as_str());
        let _ = note_thread_origin(&state.paths.root_dir, &id, from_thread, reply_ref);
        if !origin.is_lead {
            crate::coordinators::note_thread_page_published(
                &origin.worker_key,
                &id,
                title,
                awaits_seen,
                asks,
                &tags,
            );
        }
    }
    let mut auto_surfaced_in_inbox = false;
    let mut replaced_ids: Vec<String> = Vec::new();
    if let Some(key) = &publisher {
        let mut prior_published = Vec::new();
        if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
            if worker_origin.is_none() && crate::coordinators::is_coordinator_v2(&db, key) {
                auto_surfaced_in_inbox = true;
            }
            if source.is_some() {
                prior_published = crate::session_chat_open_questions::read_published_page_ids(
                    &db, &key.0, &key.1,
                );
            }
            // Remember that `key` published this page so gxserver can still put it in Needs you
            // if the agent ends its turn without pasting the ```visual block (Card 2).
            crate::session_chat_open_questions::note_published_page(state, &db, key, &id);
            // Its tags are taken from now on, before the chat even shows the page: an ask or
            // `next-tag` right after gives the tag after them.
            if let Some(highest) = highest_tag(&tags) {
                let _ = crate::session_needs_you::hold_tags(&db, key, highest);
            }
        }
        if source.is_some() {
            replaced_ids.extend(
                prior_published
                    .iter()
                    .filter(|old_id| {
                        old_id.as_str() != id.as_str()
                            && same_source_file(
                                source,
                                page_source_path(&state.paths.root_dir, old_id).as_deref(),
                            )
                    })
                    .cloned(),
            );
        }
        // Synchronously retire any earlier copy from the same file in this session's published
        // list before announcing `id`, so republishing replaces the old Ping and card cleanly
        // without a duplicate flash.
        if let (Some(source), false) = (source, prior_published.is_empty()) {
            super::retire::retire_earlier_in_candidates(
                state,
                &prior_published,
                &id,
                &source.to_string_lossy(),
            );
        }
    }
    let mut retired: Vec<Value> = Vec::new();
    let mut retire_not_found: Vec<Value> = Vec::new();
    let mut retire_forbidden: Vec<Value> = Vec::new();
    if !replaces.is_empty() {
        let filtered: Vec<String> = replaces
            .iter()
            .filter(|text| super::retire::page_id_of(text).as_deref() != Some(id.as_str()))
            .cloned()
            .collect();
        if !filtered.is_empty() {
            let report = match caller {
                Some(principal) => super::retire::retire_for_caller(
                    state,
                    principal,
                    &filtered,
                    Some((&id, title)),
                    false,
                ),
                None => {
                    let ids: Vec<String> = filtered
                        .iter()
                        .filter_map(|text| super::retire::page_id_of(text))
                        .collect();
                    super::draft_carry::carry_to_replacement(&state.paths.root_dir, &ids, &id);
                    super::retire::retire(state, &filtered)
                }
            };
            retired = report["retired"].as_array().cloned().unwrap_or_default();
            retire_not_found = report["notFound"].as_array().cloned().unwrap_or_default();
            retire_forbidden = report["forbidden"].as_array().cloned().unwrap_or_default();
            for item in &retired {
                if let Some(old_id) = item.get("id").and_then(Value::as_str) {
                    if !replaced_ids
                        .iter()
                        .any(|seen| seen.eq_ignore_ascii_case(old_id))
                    {
                        replaced_ids.push(old_id.to_string());
                    }
                }
            }
        }
    }
    // Questions this page shares (same tag or issue number) with another unsent page of the chat
    // open with the reader's answers to them (draft_carry.rs).
    if let Some(key) = &publisher {
        if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
            let mut candidates =
                crate::session_chat_open_questions::read_published_page_ids(&db, &key.0, &key.1);
            candidates.retain(|old_id| !replaced_ids.iter().any(|gone| gone == old_id));
            super::draft_carry::carry_overlapping(&state.paths.root_dir, &candidates, &id);
        }
    }
    // A page the user was waiting for leaves In progress now that it is shown
    // (coordinators/coming_pages.rs). Run before `session_chat_open_questions::refresh` so
    // `requested: true` is persisted onto the page record before the frame's `ResourceEntry` is
    // built, and preserve `requested` across same-file and `--replaces` republishes (W151 Q1059).
    let mut requested = replaced_ids
        .iter()
        .any(|old_id| is_requested_page(&state.paths.root_dir, old_id));
    let replaced_titles: Vec<String> = replaced_ids
        .iter()
        .filter_map(|old_id| {
            super::store::read_record(&state.paths.root_dir, old_id)
                .and_then(|rec| rec.get("title").and_then(Value::as_str).map(str::to_string))
        })
        .collect();
    if let Some(key) = &publisher {
        if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
            let is_lead_origin = worker_origin.as_ref().is_some_and(|origin| origin.is_lead);
            if !is_lead_origin {
                let settled_by_worker = worker_origin.as_ref().is_some_and(|origin| {
                    crate::coordinators::note_page_shown_with_replaced(
                        &db,
                        &origin.worker_key,
                        title,
                        source,
                        &id,
                        &replaced_titles,
                    )
                });
                let settled_by_owner = if !settled_by_worker {
                    crate::coordinators::note_page_shown_with_replaced(
                        &db,
                        key,
                        title,
                        source,
                        &id,
                        &replaced_titles,
                    )
                } else {
                    false
                };
                let settled_replaced = !replaced_titles.is_empty()
                    && crate::coordinators::settle_replaced_coming_pages(
                        &db,
                        key,
                        &replaced_titles,
                        &id,
                    );
                if settled_by_worker || settled_by_owner || settled_replaced {
                    requested = true;
                }
                if requested {
                    let _ = note_requested_page(&state.paths.root_dir, &id);
                }
            }
            if let Some(origin) = worker_origin.as_ref().filter(|origin| !origin.is_lead) {
                let bucket = if awaits_seen || !asks {
                    "Statuses".to_string()
                } else if tags.is_empty() {
                    "Pings".to_string()
                } else {
                    let tag_summary = match tags.as_slice() {
                        [only] => only.clone(),
                        [first, .., last] if tags.len() > 3 => {
                            format!("{first} to {last}, {} questions", tags.len())
                        }
                        _ => tags.join(", "),
                    };
                    format!("Pings ({tag_summary})")
                };
                let url = format!("http://127.0.0.1:{}/visual/{id}", state.metadata.port);
                let _ = crate::coordinators::attach_page_link_to_thread_item(
                    &state.paths.root_dir,
                    &db,
                    &origin.target_key,
                    &origin.worker_key,
                    &url,
                    &replaced_ids,
                    &tags,
                    awaits_seen,
                );
                if !replaced_ids.is_empty() {
                    crate::coordinators::forget_unlinked_coordinator_pages(
                        &db,
                        &origin.target_key,
                        &replaced_ids,
                    );
                }
                let source_key = source.map(|path| super::source_key_of(&path.to_string_lossy()));
                // CDXC:Coordinators 2026-12-23 DECISION (Q1129 `one-place-no-auto-mirror`):
                // v2 coordinators already get worker Live pages straight in Inbox and chat cards;
                // never record legacy `coordinatorUnlinkedPages` entries that nag v2 to echo links.
                if !crate::coordinators::is_coordinator_v2(&db, &origin.target_key) {
                    crate::coordinators::record_unlinked_coordinator_page(
                        &db,
                        &origin.target_key,
                        crate::coordinators::PendingPageLink {
                            id: id.clone(),
                            title: title.to_string(),
                            thread_title: origin.thread_title.clone(),
                            bucket,
                            url,
                            source: source_key,
                            requested,
                            recorded_at: chrono::Utc::now()
                                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                        },
                    );
                }
            }
        }
    }
    if let Some(key) = &publisher {
        // Trigger an immediate refresh when directly forwarded from a worker or published by a v2
        // coordinator, plus the delayed refresh past idle grace so unpasted pages land promptly.
        if worker_origin.is_some() || auto_surfaced_in_inbox {
            crate::session_chat_open_questions::refresh(state, &key.0, &key.1, None);
        }
        let refresh_state = Arc::clone(state);
        let (project_id, session_id) = key.clone();
        std::thread::spawn(move || {
            let delay = (crate::session_chat_open_questions::UNPASTED_IDLE_GRACE_MS.max(0) as u64)
                .saturating_add(150);
            std::thread::sleep(std::time::Duration::from_millis(delay));
            crate::session_chat_open_questions::refresh(
                &refresh_state,
                &project_id,
                &session_id,
                None,
            );
        });
    }
    // Cross-chat retirement: also retire earlier copies from the same file published by other
    // sessions on a background thread (ordered by `createdAt` so retries never retire newer ones).
    if let Some(source) = source {
        super::retire::retire_earlier_from_same_file(state, &id, &source.to_string_lossy());
    }
    let forwarded_to_coordinator = worker_origin.as_ref().is_some_and(|o| !o.is_lead);
    let forwarded_to_lead = worker_origin.as_ref().is_some_and(|o| o.is_lead);
    let coordinator_ref = worker_origin
        .as_ref()
        .filter(|o| !o.is_lead)
        .map(|o| o.target_ref.clone());
    let lead_ref = worker_origin
        .as_ref()
        .filter(|o| o.is_lead)
        .map(|o| o.target_ref.clone());
    Ok(PublishOutcome {
        id,
        forwarded_to_coordinator,
        forwarded_to_lead,
        auto_surfaced_in_inbox,
        coordinator_ref,
        lead_ref,
        assigned_tags,
        question_tags: tags,
        retired,
        retire_not_found,
        retire_forbidden,
    })
}

/// The page a new one takes the place of, whose section numbers it keeps: the one the agent names
/// with `--replaces`, else the newest its chat has from the same file.
fn replaced_html(
    state: &AppState,
    publisher: Option<&(String, String)>,
    source: Option<&std::path::Path>,
    replaces: &[String],
) -> Option<String> {
    let root = &state.paths.root_dir;
    let read = |id: &str| {
        super::store::read_page(root, id).and_then(|bytes| String::from_utf8(bytes).ok())
    };
    let named = replaces.iter().find_map(|text| {
        super::retire::page_id_of(text)
            .and_then(|id| read(&id))
            .or_else(|| {
                from_file(state, publisher, std::path::Path::new(text)).and_then(|id| read(&id))
            })
    });
    named.or_else(|| read(&from_file(state, publisher, source?)?))
}

/// The newest page `publisher` published from `file`.
fn from_file(
    state: &AppState,
    publisher: Option<&(String, String)>,
    file: &std::path::Path,
) -> Option<String> {
    let (project_id, session_id) = publisher?;
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let root = &state.paths.root_dir;
    crate::session_chat_open_questions::read_published_page_ids(&db, project_id, session_id)
        .into_iter()
        .rev()
        .find(|id| same_source_file(Some(file), page_source_path(root, id).as_deref()))
}

/// Replaces placeholder tags (`tag="auto"`, `tag="Q?"`, `tag=""`) on `<gx-question>` elements and,
/// when `retag_collisions` is true (parallel worker threads), any tag already taken in `owner`,
/// with atomically reserved `Q<n>` tags from `session_needs_you::reserve_tag`. A question written
/// without a tag gets one too on a worker's page and on a v2 coordinator's own, so both wait, are
/// named and are answered alike.
pub(super) fn rewrite_question_tags_if_needed(
    state: &AppState,
    owner: &(String, String),
    html: &str,
    source: Option<&std::path::Path>,
    retag_collisions: bool,
    replaces: &[String],
) -> (String, Vec<String>) {
    if !html.contains("<gx-question") {
        return (html.to_string(), Vec::new());
    }
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return (html.to_string(), Vec::new());
    };
    let existing = super::questions::page_tags(html);
    let has_collision = retag_collisions
        && !existing.is_empty()
        && taken_tag_refusal(state, owner, &existing, source, replaces).is_some();
    let has_placeholder = html.contains("tag=\"auto\"")
        || html.contains("tag='auto'")
        || html.contains("tag=\"AUTO\"")
        || html.contains("tag=\"Q?\"")
        || html.contains("tag='Q?'")
        || html.contains("tag=\"\"")
        || super::questions::parse_questions(html)
            .iter()
            .any(|question| {
                !question.tag.trim().is_empty()
                    && super::question_numbers::is_placeholder(&question.tag)
            });
    let has_missing_tag = has_question_without_tag(html)
        && (retag_collisions || crate::coordinators::is_coordinator_v2(&db, owner));
    if !has_placeholder && !has_collision && !has_missing_tag {
        return (html.to_string(), Vec::new());
    }
    let ask_max = crate::coordinators::list_work_items(&db, owner)
        .unwrap_or_default()
        .iter()
        .flat_map(|item| item.asks.iter())
        .filter_map(|ask| ask.tag.strip_prefix('Q')?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    let mut floor = crate::session_chat_open_questions::highest_question_tag(&owner.0, &owner.1)
        .max(ask_max)
        .max(crate::session_needs_you::highest_tag(&db, owner))
        // The tags the author wrote on this page, so a question without one never gets the same.
        .max(
            existing
                .iter()
                .filter_map(|tag| tag.trim().strip_prefix(['Q', 'q'])?.parse::<u64>().ok())
                .max()
                .unwrap_or(0),
        );
    // Only a real tag gets a new attribute: the same words in the page's own script are inside a
    // string there, which the added quotes would end.
    let real: std::collections::HashMap<usize, usize> = question_tags(html).collect();
    let mut out = String::with_capacity(html.len() + 32);
    let mut cursor = 0;
    let mut remapped: Vec<(String, String)> = Vec::new();
    let mut assigned: Vec<String> = Vec::new();
    while let Some(rel) = html[cursor..].find("<gx-question") {
        let start = cursor + rel;
        let after_name = html.as_bytes().get(start + "<gx-question".len()).copied();
        if !matches!(after_name, Some(b' ' | b'\t' | b'\n' | b'\r' | b'>')) {
            out.push_str(&html[cursor..start + "<gx-question".len()]);
            cursor = start + "<gx-question".len();
            continue;
        }
        let Some(end) = real
            .get(&start)
            .copied()
            .or_else(|| html[start..].find('>').map(|gt| start + gt + 1))
        else {
            break;
        };
        out.push_str(&html[cursor..start]);
        let tag_str = &html[start..end];
        let mut replaced = tag_str.to_string();
        if let Some((old_val, val_start, val_end)) = find_tag_attr_value(tag_str) {
            let trimmed = old_val.trim();
            let is_placeholder = super::question_numbers::is_placeholder(trimmed);
            let collides = retag_collisions
                && !trimmed.is_empty()
                && taken_tag_refusal(state, owner, &[trimmed.to_string()], source, replaces)
                    .is_some();
            if is_placeholder || collides {
                if let Ok(num) = crate::session_needs_you::reserve_tag(&db, owner, floor) {
                    floor = floor.max(num);
                    let new_tag = format!("Q{num}");
                    replaced = format!(
                        "{}{}{}",
                        &tag_str[..val_start],
                        new_tag,
                        &tag_str[val_end..]
                    );
                    if !is_placeholder {
                        remapped.push((trimmed.to_string(), new_tag.clone()));
                    }
                    assigned.push(new_tag);
                }
            }
        } else if has_missing_tag && real.contains_key(&start) {
            if let Ok(num) = crate::session_needs_you::reserve_tag(&db, owner, floor) {
                floor = floor.max(num);
                let new_tag = format!("Q{num}");
                let insert_at = "<gx-question".len();
                replaced = format!(
                    "{} tag=\"{new_tag}\"{}",
                    &tag_str[..insert_at],
                    &tag_str[insert_at..]
                );
                assigned.push(new_tag);
            }
        }
        out.push_str(&replaced);
        cursor = end;
    }
    out.push_str(&html[cursor..]);
    out = super::question_numbers::rename_references(&out, &remapped.into_iter().collect());
    (out, assigned)
}

/// Rewrites colliding `<gx-question tag="Q<old>">` attributes (and matching `data-question`) on a
/// stored page using `remap` (`UPPER_OLD -> UPPER_NEW`), saving atomically via `replace_page_html`
/// so the question parser's `(len, mtime)` cache invalidates immediately.
pub(crate) fn rewrite_stored_page_tags(
    gxserver_state_dir: &std::path::Path,
    id: &str,
    remap: &std::collections::HashMap<String, String>,
) -> Result<bool, String> {
    if remap.is_empty() {
        return Ok(false);
    }
    let Some(bytes) = super::store::read_page(gxserver_state_dir, id) else {
        return Ok(false);
    };
    let html = String::from_utf8(bytes).map_err(|err| err.to_string())?;
    let mut out = String::with_capacity(html.len() + 32);
    let mut cursor = 0;
    let mut applied: Vec<(String, String)> = Vec::new();
    while let Some(rel) = html[cursor..].find("<gx-question") {
        let start = cursor + rel;
        let after = html.as_bytes().get(start + "<gx-question".len()).copied();
        if !matches!(after, Some(b' ' | b'\t' | b'\n' | b'\r' | b'>')) {
            out.push_str(&html[cursor..start + "<gx-question".len()]);
            cursor = start + "<gx-question".len();
            continue;
        }
        let Some(gt_rel) = html[start..].find('>') else {
            break;
        };
        let end = start + gt_rel + 1;
        out.push_str(&html[cursor..start]);
        let tag_str = &html[start..end];
        let mut replaced = tag_str.to_string();
        if let Some((old_val, val_start, val_end)) = find_tag_attr_value(tag_str) {
            let trimmed = old_val.trim();
            let upper = trimmed.to_ascii_uppercase();
            if let Some(new_tag) = remap.get(&upper) {
                if !new_tag.eq_ignore_ascii_case(trimmed) {
                    replaced = format!(
                        "{}{}{}",
                        &tag_str[..val_start],
                        new_tag,
                        &tag_str[val_end..]
                    );
                    applied.push((trimmed.to_string(), new_tag.clone()));
                }
            }
        }
        out.push_str(&replaced);
        cursor = end;
    }
    if applied.is_empty() {
        return Ok(false);
    }
    out.push_str(&html[cursor..]);
    out = super::question_numbers::rename_references(&out, &applied.into_iter().collect());
    let mtime = super::store::read_record(gxserver_state_dir, id)
        .and_then(|rec| rec.get("sourceModifiedMs").and_then(Value::as_u64));
    super::store::replace_page_html(gxserver_state_dir, id, &out, mtime).map_err(
        |err| match err {
            super::store::StoreAnswersError::NotFound => "page not found".to_string(),
            super::store::StoreAnswersError::AlreadyAnswered(at) => {
                format!("already answered at {at}")
            }
            super::store::StoreAnswersError::Io(io) => io.to_string(),
        },
    )?;
    Ok(true)
}

/// Where each `<gx-question` start tag of the page begins and ends, none in scripts, styles or
/// comments.
fn question_tags(html: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    super::markup::tokens(html).filter_map(|token| match token {
        super::markup::Token::Start(tag) if tag.name == "gx-question" => Some((tag.start, tag.end)),
        _ => None,
    })
}

fn has_question_without_tag(html: &str) -> bool {
    question_tags(html).any(|(start, end)| {
        html[start..].starts_with("<gx-question")
            && find_tag_attr_value(&html[start..end]).is_none()
    })
}

pub(super) fn find_tag_attr_value(open_tag: &str) -> Option<(&str, usize, usize)> {
    let bytes = open_tag.as_bytes();
    let mut i = 0;
    while i + 4 < bytes.len() {
        let boundary = i == 0 || bytes[i - 1].is_ascii_whitespace();
        if boundary && open_tag[i..].starts_with("tag=") {
            let q = bytes[i + 4];
            if q == b'"' || q == b'\'' {
                let start = i + 5;
                if let Some(rel_end) = open_tag[start..].find(q as char) {
                    return Some((&open_tag[start..start + rel_end], start, start + rel_end));
                }
            }
        }
        i += 1;
    }
    None
}

/// Canonical ```visual block for a published page summary, matching `ghostex show` output (Q674).
pub(crate) fn visual_block_for_published_page(port: u16, summary: &PublishedPageSummary) -> String {
    let url = format!(
        "http://127.0.0.1:{port}{VISUAL_PAGE_ROUTE_PREFIX}{}",
        summary.id
    );
    let mut page = json!({
        "title": summary.title,
        "url": url,
        "open": "popup",
    });
    if let Some(source_path) = summary.source_path.as_deref() {
        let path = std::path::Path::new(source_path);
        if let Some(file_name) = path.file_name().and_then(|name| name.to_str()) {
            page["file"] = json!(file_name);
        }
        let hash = source_path
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        page["source"] = json!(format!("{hash:016x}"));
    }
    if !summary.tags.is_empty() {
        page["questions"] = json!(summary.tags);
    } else if summary.awaits_seen {
        page["awaitsSeen"] = json!(true);
    }
    format!("```visual\n{}\n```", json!({ "page": page }))
}

/// Fills in, for the pages from before the Inbox's Review section that still wait to be read,
/// whether they show pictures. Blocking.
pub(crate) fn note_pictures_of_unread_pages(gxserver_state_dir: &std::path::Path) {
    let Ok(files) = std::fs::read_dir(super::store::visual_pages_dir(gxserver_state_dir)) else {
        return;
    };
    for file in files.flatten() {
        let name = file.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .filter(|id| super::store::is_page_id(id))
        else {
            continue;
        };
        let waits = super::store::read_record(gxserver_state_dir, id).is_some_and(|record| {
            record["awaitsSeen"] == true
                && record["hasPictures"] != true
                && record["retiredAt"].is_null()
                && record["answeredAt"].is_null()
        });
        if waits
            && super::store::read_page(gxserver_state_dir, id)
                .is_some_and(|html| shows_pictures(&String::from_utf8_lossy(&html)))
        {
            let _ = super::store::note_has_pictures(gxserver_state_dir, id);
        }
    }
}

/// Whether the agent's page holds a picture or a video of its own (an inline drawing or an icon is
/// neither). Styles, scripts and comments are skipped: the ones Ghostex adds name `<img>` themselves.
fn shows_pictures(html: &str) -> bool {
    let mut html = html.to_ascii_lowercase();
    for (open, close) in [
        ("<style", "</style"),
        ("<script", "</script"),
        ("<!--", "-->"),
    ] {
        let mut kept = String::with_capacity(html.len());
        let mut rest = html.as_str();
        while let Some(at) = rest.find(open) {
            kept.push_str(&rest[..at]);
            rest = rest[at..]
                .find(close)
                .map_or("", |end| &rest[at + end + close.len()..]);
        }
        kept.push_str(rest);
        html = kept;
    }
    ["<img", "<picture", "<video"].iter().any(|tag| {
        html.match_indices(tag).any(|(at, _)| {
            html[at + tag.len()..]
                .chars()
                .next()
                .is_some_and(|next| next.is_whitespace() || matches!(next, '>' | '/'))
        })
    })
}

/// Metadata read back from `<id>.json` and `<id>.html` for a page published via `ghostex show`.
pub(crate) struct PublishedPageSummary {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) tags: Vec<String>,
    /// The page asks, but none of its questions carries a tag (`tags` is empty). Never set by
    /// [`published_page_metadata`], which does not read the page.
    pub(crate) untagged_questions: bool,
    pub(crate) awaits_seen: bool,
    pub(crate) requested: bool,
    pub(crate) has_pictures: bool,
    pub(crate) created_ms: Option<i64>,
    pub(crate) imported_ms: Option<i64>,
    pub(crate) answered: bool,
    pub(crate) retired: bool,
    pub(crate) source_path: Option<String>,
    pub(crate) from_thread: Option<Value>,
    pub(crate) immediate_surface: bool,
}

pub(crate) enum PublishedPageSummaryRead {
    Found(PublishedPageSummary),
    NotApplicable,
    ReadFailed,
}

#[derive(Clone, Copy)]
enum TagsReadMode {
    /// Require `<id>.html` to be readable; return `ReadFailed` if HTML stat/read fails.
    Checked,
    /// Compatibility mode for existing `Option` callers: fall back to empty tags on HTML read
    /// failure while still returning readable JSON metadata.
    BestEffort,
    /// Metadata-only: do not read `<id>.html` and leave `tags` empty.
    Skip,
}

fn read_published_page_summary_with_mode(
    gxserver_state_dir: &std::path::Path,
    id: &str,
    project_id: &str,
    session_id: &str,
    tags_mode: TagsReadMode,
) -> PublishedPageSummaryRead {
    let record = match super::store::read_record_shared_checked(gxserver_state_dir, id) {
        super::store::RecordRead::Found(record) => record,
        super::store::RecordRead::Missing => return PublishedPageSummaryRead::NotApplicable,
        super::store::RecordRead::ReadFailed => return PublishedPageSummaryRead::ReadFailed,
    };
    if record.get("openedFromFile") == Some(&Value::Bool(true))
        || super::file_page::linked_from(&record).is_some()
    {
        return PublishedPageSummaryRead::NotApplicable;
    }
    let Some(session_ref) = record.get("sessionRef").and_then(Value::as_str) else {
        return PublishedPageSummaryRead::NotApplicable;
    };
    let (project, session) = crate::agent_hooks::probing::parse_global_session_ref(session_ref);
    if project.as_deref() != Some(project_id) || session.as_deref() != Some(session_id) {
        return PublishedPageSummaryRead::NotApplicable;
    }
    let tags = match tags_mode {
        TagsReadMode::Checked => {
            if let Some(indexed) =
                super::store::indexed_question_tags(gxserver_state_dir, id, &record)
            {
                indexed
            } else {
                let Some(tags) = super::questions::stored_page_tags_checked(gxserver_state_dir, id)
                else {
                    return PublishedPageSummaryRead::ReadFailed;
                };
                tags
            }
        }
        TagsReadMode::BestEffort => {
            super::store::indexed_question_tags(gxserver_state_dir, id, &record)
                .unwrap_or_else(|| super::questions::stored_page_tags(gxserver_state_dir, id))
        }
        TagsReadMode::Skip => Vec::new(),
    };
    let awaits_seen = record.get("awaitsSeen") == Some(&Value::Bool(true));
    // Only a page with no tags that is not marked as asking nothing needs its questions read.
    let untagged_questions =
        if tags.is_empty() && !awaits_seen && !matches!(tags_mode, TagsReadMode::Skip) {
            match super::questions::stored_page_asks(gxserver_state_dir, id) {
                Some(asks) => asks,
                None if matches!(tags_mode, TagsReadMode::Checked) => {
                    return PublishedPageSummaryRead::ReadFailed
                }
                None => false,
            }
        } else {
            false
        };
    let title = record
        .get("title")
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty())
        .unwrap_or("Live page")
        .to_string();
    let created_ms = record
        .get("createdAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis());
    let imported_ms = record
        .get("importedAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis());
    let source_path = record
        .get("sourcePath")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    let from_thread = record
        .get("fromThread")
        .filter(|value| value.is_object())
        .cloned();
    let immediate_surface = from_thread.is_some();
    PublishedPageSummaryRead::Found(PublishedPageSummary {
        id: id.to_string(),
        title,
        tags,
        untagged_questions,
        awaits_seen,
        requested: record.get("requested") == Some(&Value::Bool(true)),
        has_pictures: record.get("hasPictures") == Some(&Value::Bool(true)),
        created_ms,
        imported_ms,
        answered: record.get("answeredAt").is_some_and(|at| !at.is_null()),
        retired: record.get("retiredAt").is_some_and(|at| !at.is_null()),
        source_path,
        from_thread,
        immediate_surface,
    })
}

/// Summary of `id` if it was published by `(project_id, session_id)` (not opened from file or
/// created from a cover's link), distinguishing transient record/HTML read failures from absent or
/// non-applicable pages.
pub(crate) fn read_published_page_summary(
    gxserver_state_dir: &std::path::Path,
    id: &str,
    project_id: &str,
    session_id: &str,
) -> PublishedPageSummaryRead {
    read_published_page_summary_with_mode(
        gxserver_state_dir,
        id,
        project_id,
        session_id,
        TagsReadMode::Checked,
    )
}

/// JSON-only metadata summary of `id` if it was published by `(project_id, session_id)` without
/// reading `<id>.html` (`tags` is left empty). Used by metadata-only flows such as scope-bump
/// review retirement so transient HTML failures cannot skip retiring a stale review.
pub(crate) fn published_page_metadata(
    gxserver_state_dir: &std::path::Path,
    id: &str,
    project_id: &str,
    session_id: &str,
) -> Option<PublishedPageSummary> {
    match read_published_page_summary_with_mode(
        gxserver_state_dir,
        id,
        project_id,
        session_id,
        TagsReadMode::Skip,
    ) {
        PublishedPageSummaryRead::Found(summary) => Some(summary),
        PublishedPageSummaryRead::NotApplicable | PublishedPageSummaryRead::ReadFailed => None,
    }
}

/// Whether `id` is a page a session other than `chat` published here that is neither taken back nor
/// answered (a thread's page its coordinator lists).
pub(crate) fn another_sessions_page_waits(
    gxserver_state_dir: &std::path::Path,
    id: &str,
    chat: (&str, &str),
) -> bool {
    let publisher = super::store::read_record_shared(gxserver_state_dir, id).and_then(|record| {
        let session_ref = record.get("sessionRef")?.as_str()?;
        Some(crate::agent_hooks::probing::parse_global_session_ref(
            session_ref,
        ))
    });
    let Some((Some(project_id), Some(session_id))) = publisher else {
        return false;
    };
    (project_id.as_str(), session_id.as_str()) != chat
        && published_page_metadata(gxserver_state_dir, id, &project_id, &session_id)
            .is_some_and(|page| !page.retired && !page.answered)
}

/// Summary of `id` if it was published by `(project_id, session_id)` (not opened from file or
/// created from a cover's link).
pub(crate) fn published_page_summary(
    gxserver_state_dir: &std::path::Path,
    id: &str,
    project_id: &str,
    session_id: &str,
) -> Option<PublishedPageSummary> {
    match read_published_page_summary_with_mode(
        gxserver_state_dir,
        id,
        project_id,
        session_id,
        TagsReadMode::BestEffort,
    ) {
        PublishedPageSummaryRead::Found(summary) => Some(summary),
        PublishedPageSummaryRead::NotApplicable | PublishedPageSummaryRead::ReadFailed => None,
    }
}

pub(super) fn same_source_file(source: Option<&std::path::Path>, other: Option<&str>) -> bool {
    let (Some(left), Some(right)) = (source, other) else {
        return false;
    };
    let right_path = std::path::Path::new(right);
    match (
        std::fs::canonicalize(left),
        std::fs::canonicalize(right_path),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => left == right_path,
    }
}

/// The highest `Q` number among `tags`.
fn highest_tag(tags: &[String]) -> Option<u64> {
    tags.iter()
        .filter_map(|tag| tag.strip_prefix('Q')?.parse::<u64>().ok())
        .max()
}

/// Why the page may not be published into the chat of `key`, or `None`: one of its question tags
/// already belongs to another question there (a work item's own ask, a Needs you to-do, another
/// form or page in the transcript, or another published page from a different file). Republishing
/// a newer version of the same unanswered HTML file is allowed because `retire_earlier_from_same_file`
/// replaces the earlier copy.
///
/// CDXC:Coordinators 2026-11-25 WHY:
/// A thread's Live page tagged Q4846 collided with W1026's own ask Q4846.
/// CDXC:Coordinators 2026-12-06 DECISION (work-items review Card 2):
/// Three consecutive pages reused colliding tags Q1-Q6 after compaction, knocking open questions
/// out of the dock. Now also checks open and settled chat tags and previously published pages
/// from other files (including same-turn `ghostex show` calls not yet pasted into chat).
pub(super) fn taken_tag_refusal(
    state: &AppState,
    key: &(String, String),
    tags: &[String],
    source: Option<&std::path::Path>,
    replaces: &[String],
) -> Option<String> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let todos = crate::session_needs_you::todo_tags(&db, key);
    let chat_tags = crate::session_chat_open_questions::asked_question_tags(&key.0, &key.1);
    let published_ids =
        crate::session_chat_open_questions::read_published_page_ids(&db, &key.0, &key.1);
    let published: Vec<PublishedPageSummary> = published_ids
        .iter()
        .filter_map(|id| published_page_summary(&state.paths.root_dir, id, &key.0, &key.1))
        .collect();
    // The sections opened through links on this chat's pages, each with whether its tags are this
    // page's to take: an unanswered page of this file.
    let linked: Vec<(super::file_page::LinkedPageSummary, bool)> =
        crate::session_chat_open_questions::read_linked_page_ids(&db, &key.0, &key.1)
            .iter()
            .filter_map(|id| {
                let root = &state.paths.root_dir;
                let page = super::file_page::linked_page_summary(root, id, &key.0, &key.1)?;
                let own = !page.answered
                    && same_source_file(source, page_source_path(root, id).as_deref());
                // One `--replaces` names passes its tags on, as a published page does.
                let own = own
                    || (!page.answered
                        && replaces
                            .iter()
                            .filter_map(|text| super::retire::page_id_of(text))
                            .any(|old| old.eq_ignore_ascii_case(id)));
                Some((page, own))
            })
            .collect();
    // Tags on an earlier unanswered copy of this exact file are replaced on republish, not taken.
    let same_file_open_tags: std::collections::HashSet<String> = published
        .iter()
        .filter(|page| {
            !page.retired && !page.answered && same_source_file(source, page.source_path.as_deref())
        })
        .flat_map(|page| page.tags.iter().map(|tag| tag.to_ascii_uppercase()))
        .collect();
    // Also allow republishing an earlier unanswered page in the transcript from the exact same
    // file when it was published before `sessionChatPublishedPages` existed.
    let mut same_file_open_tags = same_file_open_tags;
    same_file_open_tags.extend(
        linked
            .iter()
            .filter(|(_, own)| *own)
            .flat_map(|(page, _)| page.tags.iter().cloned()),
    );
    // A page named by `--replaces` is retired right after this one is stored, so its open tags
    // pass to the new page instead of making it take new numbers (the reader's answers follow
    // them, draft_carry.rs).
    //
    // CDXC:SessionChat 2026-12-10 WHY:
    // The tag check ran before the replaced page was retired, so a worker's updated Triage page always took brand-new Q numbers for the same issues; the replaced page's tags are its own.
    let replaced_open: Vec<String> = replaces
        .iter()
        .filter_map(|text| super::retire::page_id_of(text))
        .filter(|old_id| !super::questions::page_answered(&state.paths.root_dir, old_id))
        .collect();
    for old_id in &replaced_open {
        same_file_open_tags.extend(
            super::questions::stored_page_tags(&state.paths.root_dir, old_id)
                .into_iter()
                .map(|tag| tag.to_ascii_uppercase()),
        );
    }
    if let Some(src) = source {
        let entries = crate::session_chat_resources::read_entries(&db, &key.0, &key.1);
        for entry in entries {
            if entry.kind != "page" || entry.status != "waiting" {
                continue;
            }
            if let Some(summary) =
                published_page_summary(&state.paths.root_dir, &entry.id, &key.0, &key.1)
            {
                if !summary.retired
                    && !summary.answered
                    && same_source_file(Some(src), summary.source_path.as_deref())
                {
                    same_file_open_tags
                        .extend(summary.tags.into_iter().map(|t| t.to_ascii_uppercase()));
                }
            }
        }
    }
    let taken: Vec<String> = tags
        .iter()
        .filter_map(|tag| {
            let upper = tag.to_ascii_uppercase();
            if let Some(holder) = crate::coordinators::own_ask_holding(&db, key, &upper) {
                return Some(format!("{upper} is {holder}"));
            }
            if todos.iter().any(|todo| todo == &upper) {
                return Some(format!("{upper} is a Needs you to-do"));
            }
            if let Some(other) = published.iter().find(|page| {
                !page.retired
                    && !replaced_open.iter().any(|old_id| old_id == &page.id)
                    && (page.answered || !same_source_file(source, page.source_path.as_deref()))
                    && page.tags.iter().any(|t| t.eq_ignore_ascii_case(&upper))
            }) {
                return Some(if other.answered {
                    format!("{upper} was already answered on page “{}”", other.title)
                } else {
                    format!("{upper} is already on published page “{}”", other.title)
                });
            }
            if let Some((page, _)) = linked
                .iter()
                .find(|(page, own)| !*own && page.tags.contains(&upper))
            {
                return Some(format!("{upper} is already on page “{}”", page.title));
            }
            match chat_tags.get(&upper) {
                Some(true) => Some(format!(
                    "{upper} was already answered or settled in this chat"
                )),
                Some(false) if !same_file_open_tags.contains(&upper) => Some(format!(
                    "{upper} is already open on another page or form in this chat"
                )),
                _ => None,
            }
        })
        .collect();
    if taken.is_empty() {
        return None;
    }
    let asked: Vec<String> = crate::coordinators::list_work_items(&db, key)
        .unwrap_or_default()
        .iter()
        .flat_map(|item| item.asks.iter().map(|ask| ask.tag.to_ascii_uppercase()))
        .collect();
    let published_tags: Vec<String> = published
        .iter()
        .flat_map(|page| page.tags.iter().map(|tag| tag.to_ascii_uppercase()))
        .collect();
    let floor = crate::session_chat_open_questions::highest_question_tag(&key.0, &key.1)
        .max(crate::session_needs_you::highest_tag(&db, key))
        .max(highest_tag(&asked).unwrap_or(0))
        .max(highest_tag(&published_tags).unwrap_or(0))
        .max(highest_tag(tags).unwrap_or(0));
    Some(format!(
        "This page's question tag is already taken in that chat: {}. A tag means one question, and an answer on the page would settle or overwrite that one. Give the page's question a new tag (Q{} is free; `ghostex coordinator next-tag` gives one) and publish it again.",
        taken.join("; "),
        floor + 1
    ))
}

fn bad_request(endpoint_path: String, request_id: String, message: &str) -> RoutedResponse {
    domain_error_response(
        endpoint_path,
        request_id,
        DomainStateError::bad_request(message),
    )
}
