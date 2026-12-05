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
        clip_chars, note_awaits_seen, read_page, read_record, write_page, VISUAL_PAGE_MAX_BYTES,
        VISUAL_PAGE_TITLE_MAX_CHARS,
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
/// User, of the dock above the chat box that lists what needs him: "and if it's just a page that i can look at (doesn't have questions) then still show it but i need to scroll to bottom and reply with Mark as read and should have area to reply on the document of course". `ghostex show` sends `awaitsSeen: true` for a page with no `<gx-questions>` and no `ghostex.submit` of its own, and prints `"awaitsSeen": true` in its block. The kit then ends the page with a reply box and Mark as read (kit.rs `SEEN_FOOTER`), which posts `{"seen": true, "reply": …}` through the page's answers route, so gxserver stores it and tells the publishing agent as it does a page's answers. Until then the chat counts the page as waiting (packages/gx-chat-core/src/transcript/open_questions.rs) and the page window's hidden tab shows its dot (`page_questions_left`). Only pages published from now on carry the mark: a page published before it has no `awaitsSeen` on its record or its block, so it neither shows the footer nor waits in the dock. Older apps and phones read neither field and treat the page as before.
pub(crate) fn handle_publish_visual_page_http(
    state: &Arc<AppState>,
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
    let id = match publish_page(state, &title, html, session_ref, source, awaits_seen) {
        Ok(id) => id,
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
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "id": id,
                "title": title,
                "path": format!("{VISUAL_PAGE_ROUTE_PREFIX}{id}"),
            }),
        ),
    )
}

/// Why [`publish_page`] did not store the page.
pub(crate) enum PublishError {
    /// One of its question tags already belongs to another question in that chat.
    Refused(String),
    Io(std::io::Error),
}

/// Stores a prepared page for the session `session_ref` (a global ref) and returns its id: the
/// steps `/api/publishVisualPage` takes, also used to show a coordinator's thread's page in the
/// coordinator's own chat (forward.rs).
pub(crate) fn publish_page(
    state: &Arc<AppState>,
    title: &str,
    html: &str,
    session_ref: Option<&str>,
    source: Option<&std::path::Path>,
    awaits_seen: bool,
) -> Result<String, PublishError> {
    let publisher = session_ref
        .map(crate::agent_hooks::probing::parse_global_session_ref)
        .and_then(|parts| match parts {
            (Some(project_id), Some(session_id)) => Some((project_id, session_id)),
            _ => None,
        });
    let tags = super::questions::page_tags(html);
    if let (Some(key), false) = (&publisher, tags.is_empty()) {
        if let Some(refusal) = taken_tag_refusal(state, key, &tags, source) {
            return Err(PublishError::Refused(refusal));
        }
    }
    let id = write_page(&state.paths.root_dir, title, html, session_ref, source)
        .map_err(PublishError::Io)?;
    if awaits_seen {
        let _ = note_awaits_seen(&state.paths.root_dir, &id);
    }
    if let Some(source) = source {
        super::retire::retire_earlier_from_same_file(state, &id, &source.to_string_lossy());
    }
    if let Some(key) = &publisher {
        if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
            // Remember that `key` published this page so gxserver can still put it in Needs you
            // if the agent ends its turn without pasting the ```visual block (Card 2).
            crate::session_chat_open_questions::note_published_page(state, &db, key, &id);
            // Its tags are taken from now on, before the chat even shows the page: an ask or
            // `next-tag` right after gives the tag after them.
            if let Some(highest) = highest_tag(&tags) {
                let _ = crate::session_needs_you::hold_tags(&db, key, highest);
            }
        }
        // Q673: trigger an early background refresh just past idle grace so an idle or hook-free
        // publisher surfaces into Needs you in ~2s instead of waiting for the 10-second sweep.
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
    // A page the user was waiting for leaves their Being built list now that it is shown
    // (coordinators/coming_pages.rs).
    if let Some(key) = &publisher {
        if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
            crate::coordinators::note_page_shown(&db, key, title, source, &id);
        }
    }
    Ok(id)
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

/// Metadata read back from `<id>.json` and `<id>.html` for a page published via `ghostex show`.
pub(crate) struct PublishedPageSummary {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) tags: Vec<String>,
    pub(crate) awaits_seen: bool,
    pub(crate) created_ms: Option<i64>,
    pub(crate) answered: bool,
    pub(crate) retired: bool,
    pub(crate) source_path: Option<String>,
}

/// Summary of `id` if it was published by `(project_id, session_id)` (not opened from file or
/// created from a cover's link).
pub(crate) fn published_page_summary(
    gxserver_state_dir: &std::path::Path,
    id: &str,
    project_id: &str,
    session_id: &str,
) -> Option<PublishedPageSummary> {
    let record = read_record(gxserver_state_dir, id)?;
    if record.get("openedFromFile") == Some(&Value::Bool(true))
        || super::file_page::linked_from(&record).is_some()
    {
        return None;
    }
    let (project, session) = crate::agent_hooks::probing::parse_global_session_ref(
        record.get("sessionRef").and_then(Value::as_str)?,
    );
    if project.as_deref() != Some(project_id) || session.as_deref() != Some(session_id) {
        return None;
    }
    let html = read_page(gxserver_state_dir, id)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    let tags = super::questions::page_tags(&html);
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
    let source_path = record
        .get("sourcePath")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    Some(PublishedPageSummary {
        id: id.to_string(),
        title,
        tags,
        awaits_seen: record.get("awaitsSeen") == Some(&Value::Bool(true)),
        created_ms,
        answered: record.get("answeredAt").is_some_and(|at| !at.is_null()),
        retired: record.get("retiredAt").is_some_and(|at| !at.is_null()),
        source_path,
    })
}

fn same_source_file(source: Option<&std::path::Path>, other: Option<&str>) -> bool {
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
fn taken_tag_refusal(
    state: &AppState,
    key: &(String, String),
    tags: &[String],
    source: Option<&std::path::Path>,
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
                    && (page.answered || !same_source_file(source, page.source_path.as_deref()))
                    && page.tags.iter().any(|t| t.eq_ignore_ascii_case(&upper))
            }) {
                return Some(if other.answered {
                    format!("{upper} was already answered on page “{}”", other.title)
                } else {
                    format!("{upper} is already on published page “{}”", other.title)
                });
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
