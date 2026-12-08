use axum::{
    body::Body,
    http::{header, HeaderValue, Response, StatusCode},
    response::IntoResponse,
};

use crate::paths::GxserverPaths;
use crate::server::RoutedResponse;

use super::{
    builtin::with_current_block,
    file_page::opened_from_file,
    prepare::PAGE_CONTENT_SECURITY_POLICY,
    store::{is_page_id, read_page, read_record},
    theme::PAGE_STATE_MARKER,
    version::is_modern_page,
};

pub(crate) const VISUAL_PAGE_ROUTE_PREFIX: &str = "/visual/";

/// The query that asks for [`PAGE_SCRIPT`] in the page: `/visual/<id>?gx-page-script=1`.
pub(crate) const PAGE_SCRIPT_QUERY: &str = "gx-page-script=1";

/// The query a viewer that holds the reader's Dark / Light choice in its own ⋯ menu loads a page
/// with: `/visual/<id>?gx-theme-menu=1` (the desktop's page window and Files view, the phone's page
/// sheet). The page then draws no Dark / Light switch of its own (kit.rs `addThemeSwitch`); a
/// viewer that does not ask (a browser, an older app or phone) keeps the switch on the page.
pub(crate) const THEME_MENU_QUERY: &str = "gx-theme-menu=1";
/// The query that opens a page read-only: `/visual/<id>?gx-readonly=1`. The Resources list of a
/// coordinator opens the pages its threads posted this way (gx-chat-core `READ_ONLY_QUERY`).
pub(crate) const READ_ONLY_QUERY: &str = "gx-readonly=1";

/// The floating page window's own script (its picture viewer and its scroll memory), put into the
/// page for a reader that cannot add it itself.
///
/// CDXC:SessionChat 2026-10-24 WHY:
/// The floating window adds this script through CEF; the Files view and the reader's own browser, where Settings > Chat > Open Ghostex pages in can send a page instead, have no way to. They load the page with `?gx-page-script=1`, so the same file gives them the same viewer and the same scroll position on gxserver (`/visual/<id>/scroll`). The phone keeps its own page sheet script (user decision) and never asks for it.
/// SEE-ALSO: apps/desktop/src/app/window/visual_page_modal/page_script.js (the script), apps/desktop/src/app/visual_page_modal_lifecycle.rs (the setting).
const PAGE_SCRIPT: &str =
    include_str!("../../../apps/desktop/src/app/window/visual_page_modal/page_script.js");

/// `GET /visual/<id>`: a page `ghostex show` published, answered before the auth gate.
///
/// CDXC:ServerApi 2026-10-06 WHY:
/// The browser page that opens a chat card has no gxserver auth token, so the unguessable 128-bit id in the path is the only grant, as the `/open-file/` tokens are. The `sandbox` policy in the response header gives the page an opaque origin: its scripts run, but they cannot read gxserver's cookies or storage or call it as a same-origin page, and the content policy beside it keeps every fetch on https:.
///
/// CDXC:SessionChat 2026-10-06 DECISION:
/// User: no JavaScript engine is added to the desktop. An HTML page runs only in a browser page (Ghostex's browser, the system browser, or the phone's WebView) that opens this URL, never inline in the GPUI chat.
pub(crate) async fn serve(
    paths: GxserverPaths,
    server_id: String,
    path: String,
    query: Option<String>,
    host: Option<String>,
) -> RoutedResponse {
    let Some(id) = path
        .strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)
        .filter(|id| is_page_id(id))
        .map(str::to_string)
    else {
        return status(StatusCode::NOT_FOUND);
    };
    let policy = served_policy(&id, host.as_deref());
    let content_security_policy =
        format!("sandbox allow-scripts allow-forms allow-popups; {policy}");
    let page_script = query
        .as_deref()
        .is_some_and(|query| query.split('&').any(|pair| pair == PAGE_SCRIPT_QUERY));
    let read_only = query
        .as_deref()
        .is_some_and(|query| query.split('&').any(|pair| pair == READ_ONLY_QUERY));
    let page = tokio::task::spawn_blocking(move || {
        let record = read_record(&paths.root_dir, &id);
        let note = read_only_note(&paths, &server_id, record.as_ref(), read_only);
        read_page(&paths.root_dir, &id)
            .map(|page| with_page_state(page, record, page_script, &policy))
            .map(|page| match note {
                Some(note) => with_read_only(page, note),
                None => page,
            })
    })
    .await
    .ok()
    .flatten();
    let Some(page) = page else {
        return status(StatusCode::NOT_FOUND);
    };
    // No token reaches this route, so no client; counted once an hour (capture.rs).
    crate::telemetry::feature_used("live_page", "opened", None);
    let mut response = RoutedResponse {
        endpoint_path: None,
        response: Response::new(Body::from(page)),
    };
    for (name, value) in [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (
            header::CONTENT_SECURITY_POLICY,
            content_security_policy.as_str(),
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        if let Ok(value) = HeaderValue::from_str(value) {
            response.response.headers_mut().insert(name, value);
        }
    }
    response
}

/// The read-only note of a page a coordinator's Resources list opened (`?gx-readonly=1`).
const WORKER_PAGE_NOTE: &str =
    "Read-only: a Worker posted this page, so answers sent from here go nowhere.";
/// The read-only note of a page opened from its file that no session published
/// (`file_page.rs`).
const FILE_PAGE_NOTE: &str =
    "Read-only: no agent sent this page, so answers sent from here go nowhere.";

/// What the page API's `submit` says when a page opened from its file refuses to send
/// (`window.__gxReadOnlyWhy`); a Worker's page keeps the API's own words.
const FILE_PAGE_REFUSAL: &str =
    "No agent sent this page, so it is read-only here. Nothing was sent.";

/// The read-only note for this served page, or `None` when answers can be sent.
fn read_only_note(
    paths: &GxserverPaths,
    server_id: &str,
    record: Option<&serde_json::Value>,
    read_only_query: bool,
) -> Option<&'static str> {
    // A page opened from its file that no session published has no agent to answer to.
    if record.is_some_and(opened_from_file) {
        return Some(FILE_PAGE_NOTE);
    }
    if !read_only_query {
        return None;
    }
    if record.is_some_and(|record| can_answer_read_only_worker_page(paths, server_id, record)) {
        return None;
    }
    Some(WORKER_PAGE_NOTE)
}

/// Whether a page requested with `?gx-readonly=1` can still take answers under Coordinators v2.
///
/// In v2, workers publish Live pages directly to their coordinator's Inbox (`sessionRef` is the
/// coordinator, with `fromThread` and `replyToSessionRef` naming the worker) and answers route
/// straight back to the active worker thread (or to the coordinator once resolved). Clients
/// (including older 11.2.1+ phones) open any resource-index entry carrying `thread` with
/// `?gx-readonly=1`; serving v2 pages answerable here fixes every client without changing the wire
/// format, while keeping Coordinator v1 worker copies read-only.
fn can_answer_read_only_worker_page(
    paths: &GxserverPaths,
    server_id: &str,
    record: &serde_json::Value,
) -> bool {
    if record
        .get("replyToSessionRef")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|r| !r.trim().is_empty())
    {
        return true;
    }
    let Some(session_ref) = record
        .get("sessionRef")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|r| !r.is_empty())
    else {
        return false;
    };
    let prefix = format!("{server_id}:");
    if !session_ref.starts_with(&prefix) {
        return false;
    }
    let (Some(project_id), Some(session_id)) =
        crate::agent_hooks::probing::parse_global_session_ref(session_ref)
    else {
        return false;
    };
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return false;
    };
    let key = (project_id, session_id);
    if crate::coordinators::is_coordinator_v2(&db, &key) {
        return true;
    }
    crate::coordinators::read_thread(&db, &key.0, &key.1)
        .ok()
        .flatten()
        .is_some_and(|thread| {
            crate::coordinators::is_coordinator_v2(&db, &thread.coordinator_key())
        })
}

/// The page opened read-only: `window.__gxReadOnly` makes the page API's `submit` refuse (so no
/// answers leave it, whatever the page's own script does), and a note says why.
///
/// CDXC:SessionChat 2026-10-30 DECISION:
/// User: a coordinator's Resources lists "any of the inline html files that were posted in a thread". A thread's questions are answered by its coordinator bringing them over, and a page answers to the session that published it, so a page opened from the coordinator's list must not send answers on its own. It opens read-only; pressing Send says nothing was sent and why. The thread's own chat opens the same page normally, and it still takes answers there.
///
/// CDXC:SessionChat 2026-12-08 DECISION:
/// User, after opening Live pages posted by Coordinator v2 workers and seeing the read-only note: "i see the live pages i get back i can't reply to. pls fix" (and picked "Send straight to the thread" on Q4). Supersedes the 2026-10-30 read-only rule for Coordinators v2: every Live page a v2 worker posts reaches the user answerable from the coordinator's Inbox, Resources list or chat (even when a client, including older 11.2.1+ phones, requests `?gx-readonly=1`), and answers go straight to the active worker thread with a passive digest note on the coordinator (falling back to the coordinator once the worker is resolved). The read-only note stays for Coordinator v1 worker copies opened from the coordinator's Resources list, file pages with no publisher session, and guest copies that cannot send anywhere.
pub(super) fn with_read_only(page: Vec<u8>, note: &str) -> Vec<u8> {
    let why = if note == FILE_PAGE_NOTE {
        format!(
            "window.__gxReadOnlyWhy={};",
            serde_json::Value::from(FILE_PAGE_REFUSAL)
                .to_string()
                .replace('<', "\\u003c")
        )
    } else {
        String::new()
    };
    let script = format!(
        "<script>window.__gxReadOnly=true;{why}document.addEventListener('DOMContentLoaded',function(){{var n=document.createElement('div');n.textContent={};n.style.cssText='position:fixed;top:8px;right:8px;z-index:2147483647;max-width:280px;padding:6px 10px;border-radius:8px;font:12px/1.35 system-ui,sans-serif;background:rgba(236,236,240,.86);color:#1c1c1e;-webkit-backdrop-filter:blur(14px);backdrop-filter:blur(14px);box-shadow:0 1px 6px rgba(0,0,0,.18);pointer-events:none';document.body.appendChild(n);}});</script>",
        serde_json::Value::from(note).to_string().replace('<', "\\u003c")
    );
    let Ok(html) = String::from_utf8(page) else {
        return Vec::new();
    };
    in_head(html, &script).into_bytes()
}

/// `html` with `script` just after its `<head>` tag (never before the doctype, which would put the
/// page in quirks mode), else after `<body>`, else first.
pub(super) fn in_head(html: String, script: &str) -> String {
    let at = html
        .find("<head")
        .and_then(|head| html[head..].find('>').map(|close| head + close + 1))
        .or_else(|| {
            html.find("<body")
                .and_then(|body| html[body..].find('>').map(|close| body + close + 1))
        })
        .unwrap_or(0);
    let mut out = html;
    out.insert_str(at, script);
    out
}

fn status(code: StatusCode) -> RoutedResponse {
    RoutedResponse {
        endpoint_path: None,
        response: code.into_response(),
    }
}

/// The page's content policy for this response, sent as its header and written into the page's own
/// policy tag (builtin.rs), so the browser gets the same resource policy twice. Its connect rule
/// is the published one's `https:` with this page's own routes over http (its answers, its draft
/// and its scroll position, under `/visual/<id>/`) in place of `'self'`, so it names no other
/// gxserver route. What `https:` reaches, and where a redirect from an allowed address leads, are
/// not narrowed by it, as before. The sandbox is the header's alone: a tag cannot carry one. `id`
/// is a page id and `host` is checked here, so the policy holds nothing that could end the tag's
/// attribute.
///
/// CDXC:ServerApi 2026-11-10 WHY:
/// A page's answers and drafts never left an iPhone: Send said "Not sent yet: Ghostex can't be reached" for good. Only the header named the page's address; the page's own tag said `'self'`, as it is stored (prepare.rs, where the address is not known: each reader reaches the page under its own, the phone under its forward's port). The response's sandbox gives the page an opaque origin, and WebKit matches `'self'` against that origin, so it matched nothing and the tag refused every request the header allowed; Chromium matches it against the address the page was loaded from, so the desktop and Android sent. The tag now carries the same policy as the header. It is not dropped from the served page instead, because a copy of the page that is saved or handed on without this response's header would then run under no policy at all.
fn served_policy(id: &str, host: Option<&str>) -> String {
    let host = host.filter(|host| {
        !host.is_empty()
            && host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
    });
    match host {
        Some(host) => PAGE_CONTENT_SECURITY_POLICY.replace(
            "connect-src https: 'self'",
            &format!("connect-src https: http://{host}{VISUAL_PAGE_ROUTE_PREFIX}{id}/"),
        ),
        None => {
            PAGE_CONTENT_SECURITY_POLICY.replace("connect-src https: 'self'", "connect-src https:")
        }
    }
}

/// The page with today's built-in block (builtin.rs) and its answered state where `PAGE_API`
/// reads it: whether the reader already sent
/// answers, what they were, and when, or else the draft they left; and, for a page written without
/// the v2 marker, `oldLayout` and whether its notice was closed. A page published before
/// answering existed has no marker. `page_script` adds [`PAGE_SCRIPT`] there too, or before
/// `</head>` in a page without the marker. `policy` is the content policy the block's tag gets:
/// the one of this response's header ([`served_policy`]), or the published one for a copy that
/// is not loaded from gxserver (a guest's, guest.rs).
pub(super) fn with_page_state(
    page: Vec<u8>,
    record: Option<serde_json::Value>,
    page_script: bool,
    policy: &str,
) -> Vec<u8> {
    let html = match String::from_utf8(page) {
        Ok(html) => with_current_block(html, policy),
        Err(error) => return error.into_bytes(),
    };
    let script = if page_script {
        // `</` never appears raw inside the script, so nothing in it can close the element.
        format!("<script>{}</script>", PAGE_SCRIPT.replace("</", "<\\/"))
    } else {
        String::new()
    };
    let Some(at) = html.find(PAGE_STATE_MARKER) else {
        return match html.find("</head>").filter(|_| page_script) {
            Some(head_end) => {
                let mut out = html;
                out.insert_str(head_end, &script);
                out.into_bytes()
            }
            None => html.into_bytes(),
        };
    };
    let answered_at = record
        .as_ref()
        .and_then(|record| record.get("answeredAt"))
        .and_then(serde_json::Value::as_str);
    let mut state = match answered_at {
        Some(answered_at) => serde_json::json!({
            "answered": true,
            "answeredAt": answered_at,
            "answers": record.as_ref().and_then(|record| record.get("answers")).cloned(),
        }),
        None => serde_json::json!({
            "answered": false,
            "draft": record.as_ref().and_then(|record| record.get("draft")).cloned(),
            "draftEditedAt": record.as_ref().and_then(|record| record.get("draftEditedAt")).cloned(),
        }),
    };
    if let Some(record) = &record {
        // Only reader-facing status crosses into the page. The on-disk jobs also contain
        // internal send data and may include submissions by other visitors.
        if let Some(jobs) = record["answerDeliveries"].as_object() {
            let failures: serde_json::Map<String, serde_json::Value> = jobs
                .iter()
                .filter_map(|(key, job)| {
                    job["failure"]
                        .as_str()
                        .map(|reason| (key.clone(), serde_json::json!(reason)))
                })
                .collect();
            if !failures.is_empty() {
                state["deliveryFailures"] = serde_json::Value::Object(failures);
            }
            if jobs
                .get(super::delivery::OWNER)
                .is_some_and(|job| job["failure"].is_null())
            {
                state["deliveryPending"] = serde_json::Value::Bool(true);
            }
        }
    }
    // A page that asks nothing and waits to be marked seen ends with the kit's Mark as read
    // footer (publish.rs), answered or not.
    if record
        .as_ref()
        .and_then(|record| record.get("awaitsSeen"))
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        state["awaitsSeen"] = serde_json::Value::Bool(true);
    }
    // Outside visitor answers submitted via a shared Live page link (never passed into shared.rs,
    // which supplies an empty record). The owner sees per-person preview chips in the top right
    // without touching their own draft or answered state.
    if let Some(outside_answers) = record
        .as_ref()
        .and_then(|record| record.get("outsideAnswers"))
        .filter(|value| value.as_array().is_some_and(|items| !items.is_empty()))
    {
        state["outsideAnswers"] = outside_answers.clone();
    }
    // A page written without the v2 marker shows the page API's old-layout notice until the
    // reader closes it (version.rs, notice.rs).
    if !is_modern_page(&html) {
        state["oldLayout"] = serde_json::Value::Bool(true);
        state["noticeDismissed"] = serde_json::Value::Bool(
            record
                .as_ref()
                .is_some_and(|record| record.get("layoutNoticeDismissedAt").is_some()),
        );
    }
    // `<` never appears raw inside the script, so no value can close it.
    let state = state.to_string().replace('<', "\\u003c");
    let mut out = String::with_capacity(html.len() + state.len() + script.len() + 64);
    out.push_str(&html[..at]);
    out.push_str("<script>window.ghostex&&ghostex.__state(");
    out.push_str(&state);
    out.push_str(");</script>");
    out.push_str(&script);
    out.push_str(&html[at + PAGE_STATE_MARKER.len()..]);
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_pages::builtin::current_block;

    fn page(head: &str) -> Vec<u8> {
        format!(
            "<!doctype html><html><head>{}{head}<title>t</title></head><body><p>x</p></body></html>",
            current_block()
        )
        .into_bytes()
    }

    fn state_of(served: Vec<u8>) -> serde_json::Value {
        let html = String::from_utf8(served).unwrap();
        let start = html.find("ghostex.__state(").unwrap() + "ghostex.__state(".len();
        let end = start + html[start..].find(");</script>").unwrap();
        serde_json::from_str(&html[start..end]).unwrap()
    }

    #[test]
    fn a_read_only_page_refuses_answers_and_keeps_its_doctype_first() {
        let served = String::from_utf8(with_read_only(page(""), WORKER_PAGE_NOTE)).unwrap();
        assert!(served.starts_with("<!doctype html>"));
        let head = served.find("<head>").unwrap();
        assert!(served.find("window.__gxReadOnly=true").unwrap() > head);
        // The page API's submit (every page `ghostex show` publishes carries it) checks the flag
        // before it posts anything.
        let api = super::super::theme::PAGE_API;
        let submit = &api[api.find("submit:").expect("PAGE_API defines submit")..];
        let check = submit
            .find("if(window.__gxReadOnly){reject(")
            .expect("submit checks the flag");
        let post = submit
            .find("fetch(base+\"/answers\"")
            .expect("submit posts the answers");
        assert!(
            check < post,
            "the check runs before any answers leave the page"
        );
        let served = String::from_utf8(with_read_only(
            with_page_state(page(""), None, false, PAGE_CONTENT_SECURITY_POLICY),
            FILE_PAGE_NOTE,
        ))
        .unwrap();
        assert!(served.contains("window.__gxReadOnly=true"));
        assert!(
            served.contains("if(window.__gxReadOnly){reject("),
            "a served page carries the guard"
        );
    }

    #[test]
    fn a_page_without_the_v2_marker_asks_for_the_old_layout_notice() {
        let state = state_of(with_page_state(
            page(""),
            None,
            false,
            PAGE_CONTENT_SECURITY_POLICY,
        ));
        assert_eq!(state["oldLayout"], true);
        assert_eq!(state["noticeDismissed"], false);
    }

    #[test]
    fn a_closed_notice_stays_closed_for_that_page() {
        let record = serde_json::json!({"layoutNoticeDismissedAt": "2026-10-27T00:00:00.000Z"});
        let state = state_of(with_page_state(
            page(""),
            Some(record),
            false,
            PAGE_CONTENT_SECURITY_POLICY,
        ));
        assert_eq!(state["oldLayout"], true);
        assert_eq!(state["noticeDismissed"], true);
    }

    #[test]
    fn a_page_is_served_its_draft_with_the_time_of_its_last_edit() {
        let record = serde_json::json!({"draft": {"kit": {"q": "a"}}, "draftEditedAt": 1_234});
        let state = state_of(with_page_state(
            page(""),
            Some(record),
            false,
            PAGE_CONTENT_SECURITY_POLICY,
        ));
        assert_eq!(state["draft"]["kit"]["q"], "a");
        assert_eq!(state["draftEditedAt"], 1_234);
    }

    #[test]
    fn a_v2_page_gets_no_notice() {
        let state = state_of(with_page_state(
            page("<meta name=\"ghostex-page\" content=\"v2\">"),
            None,
            false,
            PAGE_CONTENT_SECURITY_POLICY,
        ));
        assert!(state.get("oldLayout").is_none());
        assert_eq!(state["answered"], false);
    }
}
