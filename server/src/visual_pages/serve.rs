use std::path::PathBuf;

use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode},
    response::IntoResponse,
};

use bytes::Bytes;

use crate::server::RoutedResponse;

use super::{
    assets::{self, ASSETS_QUERY},
    builtin::{
        block_kit_version, block_len_hint, local_kit_version, published_block, push_block,
        relayed_block, with_current_block,
    },
    file_page::opened_from_file,
    prepare::PAGE_CONTENT_SECURITY_POLICY,
    serve_lane,
    store::{is_page_id, read_page, read_record, visual_pages_dir},
    theme::PAGE_STATE_MARKER,
    version::{is_current_layout, is_modern_page, uses_standard_layout, PAGE_VERSION_META_TAG},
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
static PAGE_SCRIPT: &str =
    include_str!("../../../apps/desktop/src/app/window/visual_page_modal/page_script.js");

/// `GET /visual/<id>`: a page `ghostex show` published, answered before the auth gate.
///
/// CDXC:ServerApi 2026-10-06 WHY:
/// The browser page that opens a chat card has no gxserver auth token, so the unguessable 128-bit id in the path is the only grant, as the `/open-file/` tokens are. The `sandbox` policy in the response header gives the page an opaque origin: its scripts run, but they cannot read gxserver's cookies or storage or call it as a same-origin page, and the content policy beside it keeps every fetch on https:.
///
/// CDXC:SessionChat 2026-10-06 DECISION:
/// User: no JavaScript engine is added to the desktop. An HTML page runs only in a browser page (Ghostex's browser, the system browser, or the phone's WebView) that opens this URL, never inline in the GPUI chat.
enum ServedBody {
    Raw(Bytes),
    Gzip(Bytes),
}

pub(crate) async fn serve(
    paths: crate::paths::GxserverPaths,
    server_id: String,
    path: String,
    query: Option<String>,
    linked_port: Option<u16>,
    request_headers: HeaderMap,
) -> RoutedResponse {
    let host = request_headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let in_app = super::saves::opened_in_app(&request_headers);
    let gxserver_state_dir: PathBuf = paths.root_dir.clone();
    let Some(id) = path
        .strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)
        .filter(|id| is_page_id(id))
        .map(str::to_string)
    else {
        return status(StatusCode::NOT_FOUND);
    };
    let wants_gzip =
        crate::server::link_compression::request_allows_compression(&Method::GET, &request_headers);
    let page_script = query
        .as_deref()
        .is_some_and(|query| query.split('&').any(|pair| pair == PAGE_SCRIPT_QUERY));
    // Split pictures only for a viewer whose picture viewer takes them (assets.rs): one that asks,
    // or one that runs gxserver's own page script.
    let wants_assets = page_script
        || query
            .as_deref()
            .is_some_and(|query| query.split('&').any(|pair| pair == ASSETS_QUERY));
    let prefix = linked_port
        .map(|_| format!("{}{}", super::computer::PREFIX, server_id))
        .unwrap_or_default();
    let linked_host = linked_port.map(|port| format!("127.0.0.1:{port}{prefix}"));
    let host = linked_host
        .as_deref()
        .or_else(|| served_host(host.as_deref()));
    let assets = wants_assets && host.is_some();
    let pictures = super::phone_pictures::asked(query.as_deref()).filter(|_| assets);
    let policy = served_policy(&id, host, assets);
    let content_security_policy = format!("{}; {policy}", super::saves::sandbox(in_app));
    let read_only = query
        .as_deref()
        .is_some_and(|query| query.split('&').any(|pair| pair == READ_ONLY_QUERY));
    // A v2 coordinator's thread's page takes answers wherever it is opened (thread_answers.rs).
    // That reads the database, which can wait on a lock, so it is asked here and not on the lane.
    let answers_to_thread = if read_only {
        let check_state_dir = gxserver_state_dir.clone();
        let check_id = id.clone();
        let check_paths = paths.clone();
        let check_server_id = server_id.clone();
        crate::server::blocking_section(move || {
            read_record(&check_state_dir, &check_id).is_some_and(|record| {
                super::thread_answers::answers_to_v2_thread(&check_paths, &check_server_id, &record)
            })
        })
        .await
    } else {
        false
    };
    let settings_paths = paths.clone();
    let asked_id = id.clone();
    let page = serve_lane::run(move || {
        let pages_dir = visual_pages_dir(&gxserver_state_dir);
        // Broadcast mode (`screenshotMode`, synced everywhere): the page is served masked.
        let broadcast = crate::session_chat_notice::screenshot_mode_on_at(&settings_paths);
        // Stamped before it is read, so a page rewritten meanwhile is read again next time.
        let stamp = serve_lane::FileStamp::of(&pages_dir.join(format!("{id}.html")))?;
        let record_bytes = std::fs::read(pages_dir.join(format!("{id}.json"))).ok();
        let key = serve_lane::ServedKey {
            id: id.clone(),
            page: stamp,
            record: record_bytes,
            page_script,
            read_only,
            answers_to_thread,
            in_app,
            assets,
            pictures,
            policy: policy.clone(),
            broadcast,
        };
        if let Some((raw, cached_gzip)) = serve_lane::cached(&key) {
            if !wants_gzip {
                return Some(ServedBody::Raw(raw));
            }
            return Some(match cached_gzip {
                Some(Some(gz)) => ServedBody::Gzip(gz),
                Some(None) => ServedBody::Raw(raw),
                None => {
                    let gz = crate::server::link_compression::encode_gzip(&raw).map(Bytes::from);
                    serve_lane::keep_gzip(&key, gz.clone());
                    match gz {
                        Some(gz) => ServedBody::Gzip(gz),
                        None => ServedBody::Raw(raw),
                    }
                }
            });
        }
        let record: Option<serde_json::Value> = key
            .record
            .as_deref()
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            // Answers the page shows read-only are masked like its text (broadcast_mask.rs).
            .map(|record| {
                if broadcast {
                    super::broadcast_mask::masked_record(record)
                } else {
                    record
                }
            });
        // A page opened from its file that no session published has no agent to answer to.
        let note = if read_only && !answers_to_thread {
            Some(WORKER_PAGE_NOTE)
        } else if record.as_ref().is_some_and(opened_from_file) {
            Some(FILE_PAGE_NOTE)
        } else {
            None
        };
        let page = read_page(&gxserver_state_dir, &id)?;
        let body = Bytes::from(page_body(
            page,
            &id,
            &prefix,
            record.as_ref(),
            &policy,
            note,
            PageAsked {
                page_script,
                in_app,
                assets,
                pictures,
                broadcast,
            },
        ));
        // The app hands the page its own picture (CDXC:LivePages in cover.rs).
        let body = if in_app {
            body
        } else {
            let html = String::from_utf8_lossy(&body).into_owned();
            Bytes::from(super::cover::with_cover(
                html,
                super::cover::Reader::Browser,
            ))
        };
        if wants_gzip {
            let gz = crate::server::link_compression::encode_gzip(&body).map(Bytes::from);
            serve_lane::keep(key, body.clone(), Some(gz.clone()));
            Some(match gz {
                Some(gz) => ServedBody::Gzip(gz),
                None => ServedBody::Raw(body),
            })
        } else {
            serve_lane::keep(key, body.clone(), None);
            Some(ServedBody::Raw(body))
        }
    })
    .await
    .flatten();
    let Some(page) = page else {
        let policy = served_policy(&asked_id, host, false);
        let mut routed = crate::server::blocking_section(move || {
            super::gone::respond(&paths, &server_id, &asked_id, &policy)
        })
        .await;
        routed.response = crate::server::link_compression::compress_html_response(
            &Method::GET,
            &request_headers,
            routed.response,
        )
        .await;
        return routed;
    };
    // No token reaches this route, so no client; counted once an hour (capture.rs).
    crate::telemetry::feature_used("live_page", "opened", None);
    let (body, gzipped_len, raw_len) = match page {
        ServedBody::Gzip(gz) => {
            let len = gz.len();
            (Body::from(gz), Some(len), 0)
        }
        ServedBody::Raw(raw) => {
            let len = raw.len();
            (Body::from(raw), None, len)
        }
    };
    let mut response = RoutedResponse {
        endpoint_path: None,
        response: Response::new(body),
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
    if let Some(len) = gzipped_len {
        crate::server::link_compression::apply_gzip_headers(response.response.headers_mut(), len);
    } else {
        response
            .response
            .headers_mut()
            .insert(header::CONTENT_LENGTH, HeaderValue::from(raw_len));
        crate::server::link_compression::append_vary_accept_encoding(
            response.response.headers_mut(),
        );
    }
    response
}

/// How a page was asked for, and whether Broadcast mode is on.
#[derive(Clone, Copy)]
struct PageAsked {
    page_script: bool,
    /// In the app, where the page may start a download (saves.rs).
    in_app: bool,
    assets: bool,
    /// The width a phone wants large pictures at (phone_pictures.rs).
    pictures: Option<u32>,
    broadcast: bool,
}

/// Tells the page's own script (saves.js) that the app shows it.
const APP_PAGE_SCRIPT: &str = "<script>window.__gxAppPage=true</script>";

/// The stored `page` as this response sends it: its large pictures split out, its text masked, and
/// today's built-in block with `policy` and `record` in it.
fn page_body(
    page: Vec<u8>,
    id: &str,
    prefix: &str,
    record: Option<&serde_json::Value>,
    policy: &str,
    note: Option<&str>,
    asked: PageAsked,
) -> Vec<u8> {
    // Before anything is changed in it: a page made of parts is drawn anew from its own list.
    let page = with_todays_parts(page);
    let page = if asked.assets {
        assets::split_page_at(page, id, prefix)
    } else {
        page
    };
    let page = match std::str::from_utf8(&page) {
        Ok(html) if asked.broadcast => super::broadcast_mask::masked_page(html).into_bytes(),
        _ => page,
    };
    // A page shown through the computer it is linked from asks that way for its recordings too.
    let page = if prefix.is_empty() {
        page
    } else {
        super::shared::with_video_prefix(page, prefix)
    };
    let page = match asked.pictures {
        Some(width) => super::phone_pictures::sized(page, width),
        None => page,
    };
    let mut body = render(page, record, asked.page_script, policy, note);
    if asked.in_app {
        body = match String::from_utf8(body) {
            Ok(html) => in_head(html, APP_PAGE_SCRIPT).into_bytes(),
            Err(error) => error.into_bytes(),
        };
    }
    if asked.broadcast {
        super::broadcast_mask::with_marker(body)
    } else {
        body
    }
}

/// The read-only note of a page a v1 coordinator's Resources list opened (`?gx-readonly=1`).
const WORKER_PAGE_NOTE: &str =
    "You can review this page here, but it belongs to a Worker. To reply, type your answer in the coordinator’s chat.";
/// The read-only note of a page opened from its file that no session published
/// (`file_page.rs`).
const FILE_PAGE_NOTE: &str =
    "You can read this file, but it isn’t linked to an agent. To reply, open the original Live page in chat or send a chat message.";

/// The page opened read-only: `window.__gxReadOnly` makes the page API's `submit` refuse (so no
/// answers leave it, whatever the page's own script does), and the info button explains why.
///
/// CDXC:SessionChat 2026-12-08 DECISION:
/// User (Q4, picked "Send straight to the thread"): a page a v2 coordinator's thread posted takes answers wherever it is opened, and they go straight to that thread (thread_answers.rs), so `serve` no longer opens it read-only. This supersedes the 2026-10-30 rule ("a page opened from the coordinator's list must not send answers on its own") for v2 coordinators only: a v1 coordinator's list still opens its threads' pages read-only, with replies handled in the coordinator’s chat. A page opened from its file that no session published stays read-only everywhere.
pub(super) fn with_read_only(page: Vec<u8>, note: &str) -> Vec<u8> {
    let script = read_only_script(note);
    let Ok(html) = String::from_utf8(page) else {
        return Vec::new();
    };
    in_head(html, &script).into_bytes()
}

/// The script [`with_read_only`] puts after `<head>`.
fn read_only_script(note: &str) -> String {
    format!(
        "<script>window.__gxReadOnly=true;window.__gxReadOnlyWhy={};</script>",
        serde_json::Value::from(note)
            .to_string()
            .replace('<', "\\u003c")
    )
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
///
/// With `assets` (a host is named), `img-src` also allows the page's own picture route
/// (assets.rs), named by address for the same reason as its connect rule.
pub(super) fn served_policy(id: &str, host: Option<&str>, assets: bool) -> String {
    match host {
        Some(host) => {
            let policy = PAGE_CONTENT_SECURITY_POLICY.replace(
                "connect-src https: 'self'",
                &format!("connect-src https: http://{host}{VISUAL_PAGE_ROUTE_PREFIX}{id}/"),
            );
            let policy = policy.replace(
                "media-src data: blob: https:",
                &format!("media-src data: blob: https: http://{host}/visual/video/"),
            );
            // Pictures kept beside the page come from where its recordings do (videos/files.rs).
            let mut pictures = format!("img-src data: blob: https: http://{host}/visual/video/");
            if assets {
                pictures.push(' ');
                pictures.push_str(&assets::image_source(host, id));
            }
            policy.replace("img-src data: blob: https:", &pictures)
        }
        None => {
            PAGE_CONTENT_SECURITY_POLICY.replace("connect-src https: 'self'", "connect-src https:")
        }
    }
}

/// The request's `Host` when it can be written into the page's content policy as is.
fn served_host(host: Option<&str>) -> Option<&str> {
    host.filter(|host| {
        !host.is_empty()
            && host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
    })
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
    render(page, record.as_ref(), page_script, policy, None)
}

/// Upgrades a Live page relayed from an older connected computer (`computer.rs`) to this server's
/// built-in block when the peer's block carries an older [`KIT_REV`], keeping the peer's
/// `<script>window.ghostex&&ghostex.__state(...);</script>` state and adding [`PAGE_SCRIPT`] when
/// asked. Never downgrades a page from a peer at the same or newer revision, and leaves any page
/// whose block or state script cannot be placed intact.
///
/// CDXC:LivePages 2026-12-30 DECISION:
/// User, opening a page hosted on an older connected computer (15.0.0) from an updated Mac: still saw a stray Picked button on a Merge-it page even though the Mac already had the kit fix, because `computer::relay` passed the older server's built-in block through verbatim. Upgrading older peer blocks here makes connected-computer views immediately benefit from the viewing computer's newest kit.
pub(super) fn upgrade_relayed_page(page: Vec<u8>, policy: &str, page_script: bool) -> Vec<u8> {
    let html = match String::from_utf8(page) {
        Ok(html) => html,
        Err(error) => return error.into_bytes(),
    };
    let Some(upgraded) = upgrade_relayed_html(&html, policy, page_script) else {
        return html.into_bytes();
    };
    upgraded.into_bytes()
}

fn upgrade_relayed_html(html: &str, policy: &str, page_script: bool) -> Option<String> {
    let block = relayed_block(html)?;
    let old = &html[block.clone()];
    if block_kit_version(old) >= local_kit_version() {
        return None;
    }
    const STATE_OPEN: &str = "<script>window.ghostex&&ghostex.__state(";
    const STATE_CLOSE: &str = ");</script>";
    let state_start = old.find(STATE_OPEN)?;
    let state_end = old[state_start..].find(STATE_CLOSE)? + state_start + STATE_CLOSE.len();
    let mut at_state = String::with_capacity(state_end - state_start + 64);
    at_state.push_str(&old[state_start..state_end]);
    at_state.push_str(&page_script_element(page_script));

    let prefix = &html[..block.start];
    let suffix = &html[block.end..];
    let mut out = String::with_capacity(
        prefix.len() + block_len_hint(policy) + at_state.len() + suffix.len(),
    );
    out.push_str(prefix);
    push_block(&mut out, policy, &at_state);
    out.push_str(suffix);
    Some(out)
}

/// `page` drawn with today's parts when it is made of them (parts/page.rs `today`).
pub(super) fn with_todays_parts(page: Vec<u8>) -> Vec<u8> {
    match std::str::from_utf8(&page)
        .ok()
        .and_then(super::parts::page::today)
    {
        Some(html) => html.into_bytes(),
        None => page,
    }
}

/// The page as it is served: [`with_page_state`], then [`with_read_only`] when `note` is given,
/// built in one pass over the stored page where its built-in block is found.
///
/// CDXC:SessionChat 2026-12-08 WHY:
/// Opening an 8.36 MB page (inline pictures) took 477 ms at the median on the user's computer: the
/// block swap, the state splice and the read-only note each copied the whole page, and the layout
/// checks lowercased all of it twice more (version.rs, 75 ms each in a local build). The stored
/// page is now copied once, into the response, and the layout checks only look at its tags (149 ms
/// to 10 ms for that page on a test server). Pages whose start this cannot place exactly (no block,
/// a `<head>` after it) take the old passes; all 781 pages on the user's computer were served byte
/// for byte as before.
pub(super) fn render(
    page: Vec<u8>,
    record: Option<&serde_json::Value>,
    page_script: bool,
    policy: &str,
    note: Option<&str>,
) -> Vec<u8> {
    let html = match String::from_utf8(with_todays_parts(page)) {
        Ok(html) => html,
        // The passes below send such a page as stored, and nothing when it is read-only.
        Err(_) if note.is_some() => return Vec::new(),
        Err(error) => return error.into_bytes(),
    };
    if let Some(out) = render_in_one_pass(&html, record, page_script, policy, note) {
        return out.into_bytes();
    }
    let page = with_page_state_in_passes(html, record, page_script, policy);
    match note {
        Some(note) => with_read_only(page, note),
        None => page,
    }
}

/// [`render`] for a page whose built-in block `published_block` finds and whose `<head>` tag
/// comes before it: the prefix (with the read-only script after `<head>`), today's block with the
/// state where its marker was, the v2 marker when the page only forgot it, then the rest, in one
/// buffer. The layout checks give what they give on the page with today's block in place: they
/// read the author's own parts, and today's block counts for nothing in them (`uses_standard_layout`
/// skips any built-in block, and [`new_block_is_current`] checks the other).
fn render_in_one_pass(
    html: &str,
    record: Option<&serde_json::Value>,
    page_script: bool,
    policy: &str,
    note: Option<&str>,
) -> Option<String> {
    let block = published_block(html)?;
    let (prefix, old, suffix) = (
        &html[..block.start],
        &html[block.clone()],
        &html[block.end..],
    );
    if prefix.contains(PAGE_STATE_MARKER) {
        return None;
    }
    let read_only = match note {
        Some(note) => {
            let head = prefix.find("<head")?;
            let at = head + prefix[head..].find('>')? + 1;
            Some((at, read_only_script(note)))
        }
        None => None,
    };
    // `add_version_meta` as builtin.rs `with_current_block` decides it on the stored page, and
    // `modern` as `is_modern_page` answers on the page with today's block in place.
    let (add_version_meta, modern) = if is_current_layout(prefix) || is_current_layout(suffix) {
        (false, true)
    } else {
        let standard = uses_standard_layout(prefix) || uses_standard_layout(suffix);
        let add = !is_current_layout(old) && (standard || uses_standard_layout(old));
        (add, add || standard || new_block_is_current())
    };
    let mut state = String::new();
    push_state_script(&mut state, record, modern, page_script);
    let read_only_len = read_only.as_ref().map_or(0, |(_, script)| script.len());
    let mut out = String::with_capacity(
        prefix.len()
            + read_only_len
            + block_len_hint(policy)
            + state.len()
            + PAGE_VERSION_META_TAG.len()
            + suffix.len(),
    );
    match &read_only {
        Some((at, script)) => {
            out.push_str(&prefix[..*at]);
            out.push_str(script);
            out.push_str(&prefix[*at..]);
        }
        None => out.push_str(prefix),
    }
    push_block(&mut out, policy, &state);
    if add_version_meta {
        out.push_str(PAGE_VERSION_META_TAG);
    }
    out.push_str(suffix);
    Some(out)
}

/// Whether today's built-in block itself reads as carrying the v2 marker (it does not; checked
/// once, so [`render_in_one_pass`] answers as a check of the whole served page would).
fn new_block_is_current() -> bool {
    static CURRENT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CURRENT.get_or_init(|| is_current_layout(&super::builtin::current_block()))
}

/// [`PAGE_SCRIPT`] as a script element, or nothing.
fn page_script_element(page_script: bool) -> String {
    if page_script {
        // `</` never appears raw inside the script, so nothing in it can close the element.
        format!("<script>{}</script>", PAGE_SCRIPT.replace("</", "<\\/"))
    } else {
        String::new()
    }
}

/// [`with_page_state`] as separate passes over the page, for a page [`render_in_one_pass`] cannot
/// place exactly.
fn with_page_state_in_passes(
    html: String,
    record: Option<&serde_json::Value>,
    page_script: bool,
    policy: &str,
) -> Vec<u8> {
    let html = with_current_block(html, policy);
    let Some(at) = html.find(PAGE_STATE_MARKER) else {
        return match html.find("</head>").filter(|_| page_script) {
            Some(head_end) => {
                let mut out = html;
                out.insert_str(head_end, &page_script_element(true));
                out.into_bytes()
            }
            None => html.into_bytes(),
        };
    };
    let mut state = String::new();
    push_state_script(&mut state, record, is_modern_page(&html), page_script);
    let mut out = String::with_capacity(html.len() + state.len());
    out.push_str(&html[..at]);
    out.push_str(&state);
    out.push_str(&html[at + PAGE_STATE_MARKER.len()..]);
    out.into_bytes()
}

/// The script that hands the page API its state (whether the reader already sent answers, what
/// they were, and when, or else the draft they left; the delivery state; `oldLayout` for a page
/// that is not `modern`), then [`PAGE_SCRIPT`] when `page_script` asks for it.
fn push_state_script(
    out: &mut String,
    record: Option<&serde_json::Value>,
    modern: bool,
    page_script: bool,
) {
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
        if let Some(taken) = super::take_back::page_state(record).filter(|_| answered_at.is_none())
        {
            state["takenBack"] = taken;
        }
        // Its Replaced banner and its Undo bar for answers brought over (draft_carry.rs).
        for (key, value) in super::draft_carry::page_notices(record) {
            if key == "carried" && answered_at.is_some() {
                continue;
            }
            state[key] = value;
        }
        // Only reader-facing status crosses into the page. The on-disk jobs also contain
        // internal send data and may include submissions by other visitors.
        if let Some(jobs) = record["answerDeliveries"].as_object() {
            let failures: serde_json::Map<String, serde_json::Value> = jobs
                .iter()
                // A card sent on its own shows its own state (`sentCards`).
                // A change request that failed is back in the page's change box (`changeUnsent`).
                .filter(|(key, _)| {
                    !super::cards::is_card_job(key)
                        && !super::card_pages::is_job(key)
                        && !super::change_send::is_change_job(key)
                })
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
        // A page of any length takes single cards here (kit/send_one.js `anyCard`).
        state["anyCard"] = serde_json::Value::Bool(true);
        // The Live pages asked for from its cards (kit/card_page.js); there even when empty.
        state[super::card_pages::RECORD_KEY] = super::card_pages::served(record);
        if let Some(cards) = super::cards::served_cards(record) {
            state["sentCards"] = cards;
        }
        if let Some(cr) = record.get("changeRequest") {
            state["changeRequest"] = cr.clone();
        }
        if let Some(words) = super::change_send::unsent_words(record) {
            state["changeUnsent"] = words;
        }
        if let Some(w) = record
            .get("withdrawn")
            .and_then(serde_json::Value::as_object)
        {
            if w.get("by").and_then(serde_json::Value::as_str) == Some("user") {
                state["withdrawn"] = serde_json::json!({
                    "by": "user",
                    "at": w.get("at").cloned().unwrap_or(serde_json::Value::Null),
                });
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
    if !modern {
        state["oldLayout"] = serde_json::Value::Bool(true);
        state["noticeDismissed"] = serde_json::Value::Bool(
            record
                .as_ref()
                .is_some_and(|record| record.get("layoutNoticeDismissedAt").is_some()),
        );
    }
    // `<` never appears raw inside the script, so no value can close it.
    let state = state.to_string().replace('<', "\\u003c");
    out.push_str("<script>window.ghostex&&ghostex.__state(");
    out.push_str(&state);
    out.push_str(");</script>");
    out.push_str(&page_script_element(page_script));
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

    const ID: &str = "0123456789abcdef0123456789abcdef";

    /// The page as the app asks for it (`?gx-assets=1`), published with an old block, and the
    /// policy its response header carries.
    fn served_with_a_picture(broadcast: bool, picture_bytes: usize) -> (String, String) {
        use base64::Engine as _;
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.resize(picture_bytes, 7);
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        let page = format!(
            "<!doctype html><html><head>{}<title>t</title></head><body><p>me@example.com</p>\
             <figure><img src=\"data:image/png;base64,{data}\" alt=\"\"></figure></body></html>",
            current_block().replace("window.", "window.old=1;window.")
        );
        let policy = served_policy(ID, Some("127.0.0.1:58744"), true);
        let body = page_body(
            page.into_bytes(),
            ID,
            "",
            None,
            &policy,
            None,
            PageAsked {
                page_script: false,
                in_app: false,
                assets: true,
                pictures: None,
                broadcast,
            },
        );
        (String::from_utf8(body).unwrap(), policy)
    }

    #[test]
    fn a_page_in_broadcast_mode_may_load_its_own_pictures() {
        for picture_bytes in [20_000, 6_000_000] {
            for broadcast in [false, true] {
                let (html, policy) = served_with_a_picture(broadcast, picture_bytes);
                assert!(html.contains(&format!("src=\"/visual/{ID}/asset/")));
                // The page's own policy tag is the response's, so it allows the picture's address.
                assert_eq!(
                    html.matches("http-equiv=\"Content-Security-Policy\"")
                        .count(),
                    1
                );
                assert!(
                    html.contains(&format!("content=\"{policy}\"")),
                    "{broadcast}"
                );
                // Today's block, not the one the page was published with.
                assert!(!html.contains("window.old=1"), "{broadcast}");
                assert_eq!(html.contains("window.__gxBroadcast=true"), broadcast);
                assert_eq!(html.contains("me@example.com"), !broadcast);
            }
        }
    }

    #[test]
    fn a_picture_left_in_a_masked_page_keeps_every_byte() {
        // Base64 that holds what the detector looks for: a key's prefix and long random runs.
        let data = format!(
            "iVBORw0KGgo{}sk-ant-api03{}==",
            "Ab9/".repeat(400_000),
            "xoxb".repeat(9)
        );
        for tag in [
            format!("<img src=\"data:image/png;base64,{data}\" alt=\"\">"),
            format!("<img alt=x src='data:image/png;base64,{data}'>"),
            format!("<img src=data:image/png;base64,{data}>"),
            format!("<style>.a{{background:url(data:image/png;base64,{data})}}</style>"),
            format!("<div style=\"background:url(data:image/png;base64,{data})\"></div>"),
        ] {
            let page = format!("<html><head></head><body>{tag}<p>me@example.com</p></body></html>");
            let masked = super::super::broadcast_mask::masked_page(&page);
            assert!(masked.contains(&tag), "{}", &tag[..40]);
            assert!(!masked.contains("me@example.com"));
        }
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

    #[test]
    fn relayed_page_from_older_peer_gets_upgraded_kit_and_keeps_state() {
        // Simulates a Live page served by an older connected computer (15.0.0, no `<!--gx-kit:N-->`
        // stamp) carrying its own older kit and a saved draft in `ghostex.__state(...)`.
        let older_peer_html = "<!doctype html><html><head><script>window.__gxReadOnly=true;</script><!--gx-builtin--><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'\"><style id=\"ghostex-kit\">/* old 15.0.0 kit */</style><script>window.ghostex&&ghostex.__state({\"answered\":false,\"draft\":{\"kit\":{\"merge\":\"merge\"}}});</script><!--/gx-builtin--><meta name=\"ghostex-page\" content=\"v2\"><title>Leads</title></head><body><gx-questions></gx-questions></body></html>";
        let local_policy = served_policy(
            "8df59b601187e7dfa18868f1c37c16e3",
            Some("127.0.0.1:58744/linked/S1u"),
            true,
        );
        let upgraded = String::from_utf8(upgrade_relayed_page(
            older_peer_html.as_bytes().to_vec(),
            &local_policy,
            true,
        ))
        .unwrap();
        assert!(upgraded.contains("<!--gx-kit:"), "{upgraded}");
        assert!(
            upgraded.contains("data-gx-solo"),
            "newest kit CSS/JS swapped in"
        );
        assert!(
            !upgraded.contains("/* old 15.0.0 kit */"),
            "old peer kit removed"
        );
        assert!(
            upgraded.contains("window.__gxReadOnly=true;"),
            "prefix scripts preserved"
        );
        assert!(
            upgraded.contains(&local_policy),
            "CSP meta updated to local relayed policy"
        );
        let state = state_of(upgraded.as_bytes().to_vec());
        assert_eq!(state["draft"]["kit"]["merge"], "merge");

        // A peer at a newer marketing version is never downgraded.
        let newer_peer_html = "<!doctype html><html><head><!--gx-builtin--><!--gx-kit:99.0.0:1--><style id=\"ghostex-kit\">/* future kit */</style><script>window.ghostex&&ghostex.__state({\"answered\":false});</script><!--/gx-builtin--><title>Future</title></head><body></body></html>";
        let kept = String::from_utf8(upgrade_relayed_page(
            newer_peer_html.as_bytes().to_vec(),
            &local_policy,
            false,
        ))
        .unwrap();
        assert_eq!(kept, newer_peer_html);
    }
}
