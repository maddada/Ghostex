//! Downloads from a Live page: `POST /visual/<id>/save` keeps one file for a minute,
//! `GET /visual/<id>/save/<ticket>` is Ghostex's own page that saves it and goes back, and
//! `GET /visual/<id>/save/<ticket>/file` is the file. A shared page keeps its file in the visitor's
//! browser instead (`shared_page`), so nobody outside can fill this computer's memory.
//!
//! CDXC:SessionChat 2026-12-29 WHY:
//! A Live page's sandbox leaves out `allow-downloads`, so the browser blocked every download on one:
//! the sound player's Download, a download link, a page's Export button. With the flag a page's
//! script could save files by itself, many at once, at the user's and at a visitor's. So the page
//! still can't download. It leaves for the page here, which saves at once only when the browser says
//! the reader's own press led to it (`Sec-Fetch-User: ?1`, a header no script can set), and shows a
//! Download button otherwise (Safari sends no such header). Leaving also ends the page's script, so
//! one press saves one file. The app's own pages get the flag (`sandbox`), because the app checks
//! the press itself.
//! SEE-ALSO: saves.js (the page's side), `press_allows_download` in
//! apps/desktop/src/cef/shell/hidden_page_dialogs.rs (the app's check).

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode, Uri},
    response::IntoResponse,
};
use bytes::Bytes;
use serde_json::json;

use crate::server::{AppState, RoutedResponse};

use super::{answers::reply, serve::VISUAL_PAGE_ROUTE_PREFIX, store::is_page_id};

/// The app sends it with every page it opens (cef/shell/site_requests.rs). A page that navigates
/// can't add a header, so a page in a browser never has it.
pub(crate) const APP_PAGE_HEADER: &str = "x-ghostex-app-page";

const ROUTE: &str = "/save";
const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
/// What all kept files may hold together; the oldest go first.
const MAX_KEPT_BYTES: usize = 128 * 1024 * 1024;
const KEPT_FOR: Duration = Duration::from_secs(60);
/// Files are read one at a time, so many sent at once can't take more memory than one more file.
static READING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
const MAX_NAME_CHARS: usize = 120;

struct Kept {
    ticket: String,
    /// The page's path, which its save addresses start with.
    page: String,
    name: String,
    content: Content,
    at: Instant,
}

#[derive(Clone)]
enum Content {
    Bytes(Bytes),
    /// A web address, or one of this page's recordings.
    Address(String),
}

impl Kept {
    fn len(&self) -> usize {
        match &self.content {
            Content::Bytes(bytes) => bytes.len(),
            Content::Address(_) => 0,
        }
    }
}

static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

fn kept() -> std::sync::MutexGuard<'static, Vec<Kept>> {
    let mut kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    kept.retain(|file| file.at.elapsed() < KEPT_FOR);
    kept
}

pub(crate) fn opened_in_app(headers: &HeaderMap) -> bool {
    headers.contains_key(APP_PAGE_HEADER)
}

/// The sandbox of a page an agent made, for its content policy.
pub(crate) fn sandbox(in_app: bool) -> &'static str {
    if in_app {
        "sandbox allow-scripts allow-forms allow-popups allow-downloads"
    } else {
        "sandbox allow-scripts allow-forms allow-popups"
    }
}

/// `path` as the page it belongs to and what comes after `/save`, for `/visual/<id>/save…` and
/// `/linked/<computer>/visual/<id>/save…`.
fn route(path: &str) -> Option<(&str, &str)> {
    let at = path.find(VISUAL_PAGE_ROUTE_PREFIX)? + VISUAL_PAGE_ROUTE_PREFIX.len();
    let id = path.get(at..at + 32).filter(|id| is_page_id(id))?;
    let (page, rest) = path.split_at(at + id.len());
    let rest = rest.strip_prefix(ROUTE)?;
    (rest.is_empty() || rest.starts_with('/')).then_some((page, rest))
}

pub(crate) fn is_save_route(path: &str) -> bool {
    route(path).is_some()
}

/// A save address of a page this computer keeps.
pub(crate) async fn save_from_page(
    state: Arc<AppState>,
    method: Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: Body,
) -> RoutedResponse {
    let id = route(uri.path()).and_then(|(page, _)| page.strip_prefix(VISUAL_PAGE_ROUTE_PREFIX));
    if !id.is_some_and(|id| super::page_is_stored(&state.paths.root_dir, id)) {
        return status(StatusCode::NOT_FOUND);
    }
    handle(method, uri.path(), uri.query(), headers, body).await
}

/// Answers a page's save addresses. The caller has checked that the page exists.
pub(crate) async fn handle(
    method: Method,
    path: &str,
    query: Option<&str>,
    headers: &HeaderMap,
    body: Body,
) -> RoutedResponse {
    let Some((page, rest)) = route(path) else {
        return status(StatusCode::NOT_FOUND);
    };
    if method == Method::POST && rest.is_empty() {
        return keep(page, query, body).await;
    }
    if method != Method::GET {
        return status(StatusCode::METHOD_NOT_ALLOWED);
    }
    match rest.trim_start_matches('/').split_once('/') {
        None => save_page(page, rest.trim_start_matches('/'), headers),
        Some((ticket, "file")) => file(page, ticket),
        Some(_) => status(StatusCode::NOT_FOUND),
    }
}

async fn keep(page: &str, query: Option<&str>, body: Body) -> RoutedResponse {
    let mut name = String::new();
    let mut address = None;
    for (key, value) in url::form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        match &*key {
            "name" => name = safe_name(&value),
            "address" => address = Some(value.into_owned()),
            _ => {}
        }
    }
    let content = match address {
        Some(address) => match savable_address(page, &address) {
            Some(address) => Content::Address(address),
            None => {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({"ok": false, "error": "That can't be downloaded from this page."}),
                )
            }
        },
        None => match read_file(body).await {
            Ok(bytes) => Content::Bytes(bytes),
            Err((status, error)) => return reply(status, json!({"ok": false, "error": error})),
        },
    };
    let ticket = uuid::Uuid::new_v4().simple().to_string();
    let file = Kept {
        ticket: ticket.clone(),
        page: page.to_string(),
        name,
        content,
        at: Instant::now(),
    };
    let mut kept = kept();
    // One press saves one file, so a page never has two waiting.
    kept.retain(|other| other.page != page);
    let mut total = file.len() + kept.iter().map(Kept::len).sum::<usize>();
    while total > MAX_KEPT_BYTES && !kept.is_empty() {
        total -= kept.remove(0).len();
    }
    kept.push(file);
    reply(StatusCode::OK, json!({"ok": true, "ticket": ticket}))
}

/// The file a page sent, when it is small enough and arrives in time.
async fn read_file(body: Body) -> Result<Bytes, (StatusCode, &'static str)> {
    let late = (
        StatusCode::REQUEST_TIMEOUT,
        "The download took too long. Try it again.",
    );
    let Ok(Ok(_turn)) = tokio::time::timeout(KEPT_FOR, READING.acquire()).await else {
        return Err(late);
    };
    tokio::time::timeout(KEPT_FOR, axum::body::to_bytes(body, MAX_FILE_BYTES))
        .await
        .map_err(|_| late)?
        .map_err(|_| {
            (
                StatusCode::PAYLOAD_TOO_LARGE,
                "Files over 64 MB can't be downloaded from a page.",
            )
        })
}

/// `address` when the page may send its reader there for a file: a web address over https, or a
/// recording the page plays, by its own address (videos/files.rs).
fn savable_address(page: &str, address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    if url.scheme() == "https" {
        return Some(url.to_string());
    }
    // `/linked/<computer>` for a page read through its computer, else nothing.
    let prefix = &page[..page.find(VISUAL_PAGE_ROUTE_PREFIX)?];
    let recording = url.path().strip_prefix(prefix)?;
    super::is_video_route(recording).then(|| url.path().to_string())
}

fn save_page(page: &str, ticket: &str, headers: &HeaderMap) -> RoutedResponse {
    let kept = kept();
    let Some(file) = kept
        .iter()
        .find(|file| file.page == page && file.ticket == ticket)
    else {
        drop(kept);
        return html(StatusCode::NOT_FOUND, save_page_html("", None, false));
    };
    let link = match &file.content {
        Content::Bytes(_) => format!("{page}{ROUTE}/{ticket}/file"),
        Content::Address(address) if address.starts_with('/') => format!(
            "{address}?download={}",
            percent_encoding::utf8_percent_encode(&file.name, percent_encoding::NON_ALPHANUMERIC)
        ),
        Content::Address(address) => address.clone(),
    };
    html(
        StatusCode::OK,
        save_page_html(&file.name, Some(&link), pressed(headers)),
    )
}

/// Whether the reader's own press led here, as the browser says it.
fn pressed(headers: &HeaderMap) -> bool {
    let is = |name: &str, value: &str| headers.get(name).is_some_and(|given| given == value);
    is("sec-fetch-user", "?1") && is("sec-fetch-dest", "document")
}

fn file(page: &str, ticket: &str) -> RoutedResponse {
    let mut kept = kept();
    let at = kept.iter().position(|file| {
        file.page == page && file.ticket == ticket && matches!(file.content, Content::Bytes(_))
    });
    let Some(at) = at else {
        return status(StatusCode::NOT_FOUND);
    };
    let file = kept.remove(at);
    drop(kept);
    let Content::Bytes(bytes) = file.content else {
        return status(StatusCode::NOT_FOUND);
    };
    let mut answer = Response::new(Body::from(bytes));
    for (name, value) in [
        (header::CONTENT_TYPE, "application/octet-stream"),
        (
            header::CONTENT_SECURITY_POLICY,
            "sandbox; default-src 'none'",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        answer
            .headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
    as_download(&mut answer, &file.name);
    RoutedResponse {
        endpoint_path: None,
        response: answer,
    }
}

/// Makes a browser save `answer` as `name` instead of showing it.
pub(super) fn as_download(answer: &mut Response<Body>, name: &str) {
    let name = safe_name(name);
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_ascii() && c != '"' && c != '%' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded = percent_encoding::utf8_percent_encode(&name, percent_encoding::NON_ALPHANUMERIC);
    if let Ok(value) = HeaderValue::from_str(&format!(
        "attachment; filename=\"{plain}\"; filename*=UTF-8''{encoded}"
    )) {
        answer
            .headers_mut()
            .insert(header::CONTENT_DISPOSITION, value);
    }
}

/// The name a recording is asked for as a download with (`?download=<name>`).
pub(crate) fn download_name(query: Option<&str>) -> Option<String> {
    url::form_urlencoded::parse(query?.as_bytes())
        .find(|(key, _)| key == "download")
        .map(|(_, name)| safe_name(&name))
}

/// The page names the file, so nothing in the name may lead to another folder, and no unseen
/// character may make its ending read as another.
/// SEE-ALSO: `safe_file_name` in apps/desktop/src/app/helpers/download_names.rs.
pub(super) fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| {
            !matches!(c, '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{61c}')
        })
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.');
    let length = cleaned.chars().count();
    if length == 0 {
        return "download".to_string();
    }
    if length <= MAX_NAME_CHARS {
        return cleaned.to_string();
    }
    // A long name loses its middle, never its ending.
    let ending = cleaned
        .rfind('.')
        .map(|at| &cleaned[at..])
        .filter(|ending| ending.chars().count() <= 12)
        .unwrap_or_default();
    let stem: String = cleaned
        .chars()
        .take(MAX_NAME_CHARS - ending.chars().count())
        .collect();
    format!("{stem}{ending}")
}

/// The page a shared page's visitor saves one file from. The file waits in the visitor's own
/// browser, where saves.js left it.
pub(crate) fn shared_page(headers: &HeaderMap) -> Response<Body> {
    let script = format!(
        "const pressed={};{}",
        pressed(headers),
        r#"const failed=()=>{document.getElementById('title').textContent='Nothing to download';};
const open=indexedDB.open('gx-save',1);
open.onupgradeneeded=()=>open.result.createObjectStore('save');
open.onerror=failed;
open.onsuccess=()=>{const change=open.result.transaction('save','readwrite'),kept=change.objectStore('save'),next=kept.get('next');kept.delete('next');
change.oncomplete=()=>{const item=next.result,link=document.getElementById('link');
if(!item||!(item.blob instanceof Blob||/^https:|^\/__gx_share\/video\//.test(at(item.address))))return failed();
link.href=item.blob instanceof Blob?URL.createObjectURL(new Blob([item.blob],{type:'application/octet-stream'})):item.address;
link.download=String(item.name||'download').replace(/[\u200b\u200e\u200f\u202a-\u202e\u2060-\u2069\ufeff\u061c]/g,'').replace(/[\u0000-\u001f\u007f-\u009f\/\\:*?"<>|]/g,'_').slice(-120);
document.getElementById('name').textContent=link.download;ready();};};
function at(address){try{const url=new URL(address,location.href);return url.origin===location.origin?url.pathname:url.href}catch{return ''}}"#
    );
    html(StatusCode::OK, page_html("", "", &script)).response
}

fn save_page_html(name: &str, link: Option<&str>, pressed: bool) -> String {
    match link {
        Some(link) => page_html(
            &escape(name),
            &escape(link),
            &format!("const pressed={pressed};ready();"),
        ),
        None => page_html(
            "",
            "",
            "const pressed=false;document.getElementById('title').textContent='This download has expired';",
        ),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `name` and `link` are escaped already; `script` runs after `ready` is defined and holds nothing
/// a page wrote.
fn page_html(name: &str, link: &str, script: &str) -> String {
    format!(
        r##"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Download</title><style>
:root{{color-scheme:light dark}}body{{margin:0;min-height:100vh;display:grid;place-content:center;justify-items:center;gap:14px;padding:24px;box-sizing:border-box;text-align:center;font:15px/1.5 system-ui,sans-serif;background:light-dark(#f6f6f6,#121212);color:light-dark(#1b1b1b,#ececec)}}
h1{{font-size:19px;margin:0}}#name{{margin:0;overflow-wrap:anywhere}}a{{color:inherit}}#link{{padding:9px 18px;border-radius:9px;background:light-dark(#1b1b1b,#ececec);color:light-dark(#fff,#121212);text-decoration:none;font-weight:600}}[hidden]{{display:none}}
</style></head><body><h1 id="title">Download this file?</h1><p id="name">{name}</p><a id="link" href="{link}" download="{name}" hidden>Download</a><a id="back" href="#">Back to the page</a><script>
function back(){{history.length>1?history.back():close()}}
document.getElementById('back').onclick=(event)=>{{event.preventDefault();back()}};
function ready(){{const link=document.getElementById('link');if(/^blob:/.test(link.href)||link.origin===location.origin)link.addEventListener('click',()=>setTimeout(back,900));
if(pressed){{document.getElementById('title').textContent='Downloading…';link.click()}}else link.hidden=false}}
{script}
</script></body></html>"##
    )
}

fn html(status: StatusCode, page: String) -> RoutedResponse {
    let mut answer = Response::new(Body::from(page));
    *answer.status_mut() = status;
    for (name, value) in [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        answer
            .headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
    RoutedResponse {
        endpoint_path: None,
        response: answer,
    }
}

fn status(code: StatusCode) -> RoutedResponse {
    RoutedResponse {
        endpoint_path: None,
        response: code.into_response(),
    }
}

/// `html` with each sound and video named by its file (`data-gx-name`), so a download gets a
/// sensible name.
pub(super) fn with_media_names(html: &str) -> String {
    let mut out = html.to_string();
    for element in super::videos::scan::media_elements(html).into_iter().rev() {
        let Some(source) = element.sources.first() else {
            continue;
        };
        if element.attribute("data-gx-name").is_some() || source.src.starts_with("data:") {
            continue;
        }
        let path = source.src.split(['?', '#']).next().unwrap_or_default();
        let last = path.rsplit(['/', '\\']).next().unwrap_or_default();
        let name = percent_encoding::percent_decode_str(last).decode_utf8_lossy();
        if !name.contains('.') {
            continue;
        }
        // `<audio` and `<video` are as long as each other.
        let at = element.range.start + "<audio".len();
        out.insert_str(
            at,
            &format!(" data-gx-name=\"{}\"", escape(&safe_name(&name))),
        );
    }
    out
}

/// `html` with only the ending of those names: a page that goes to other people doesn't tell what
/// the files are called on this computer.
pub(super) fn without_media_names(html: String) -> String {
    let mut out = html;
    for element in super::videos::scan::media_elements(&out.clone())
        .into_iter()
        .rev()
    {
        let tag = &out[element.range.clone()];
        let Some(start) = tag.find(" data-gx-name=\"") else {
            continue;
        };
        let value = start + " data-gx-name=\"".len();
        let Some(end) = tag[value..].find('"') else {
            continue;
        };
        let from = element.range.start;
        let name = &tag[value..value + end];
        let dot = name.rfind('.').unwrap_or(name.len());
        out.replace_range(from + value..from + value + dot, "");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "/visual/0123456789abcdef0123456789abcdef";

    fn asked_by_a_press() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("sec-fetch-user", HeaderValue::from_static("?1"));
        headers.insert("sec-fetch-dest", HeaderValue::from_static("document"));
        headers
    }

    async fn text(answer: RoutedResponse) -> String {
        let bytes = axum::body::to_bytes(answer.response.into_body(), usize::MAX)
            .await
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn a_file_saves_by_itself_only_after_a_press_and_only_once() {
        let kept = handle(
            Method::POST,
            &format!("{PAGE}/save"),
            Some("name=..%2F..%2Fsong%E2%80%AE.mp3"),
            &HeaderMap::new(),
            Body::from("sound"),
        )
        .await;
        let kept: serde_json::Value = serde_json::from_str(&text(kept).await).unwrap();
        let at = format!("{PAGE}/save/{}", kept["ticket"].as_str().unwrap());
        let get = |path: String, headers: HeaderMap| async move {
            handle(Method::GET, &path, None, &headers, Body::empty()).await
        };
        assert!(text(get(at.clone(), HeaderMap::new()).await)
            .await
            .contains("const pressed=false"));
        assert!(text(get(at.clone(), asked_by_a_press()).await)
            .await
            .contains("const pressed=true"));
        let other = at.replace("0123456789abcdef0123456789abcdef", &"f".repeat(32));
        assert_eq!(
            get(format!("{other}/file"), asked_by_a_press())
                .await
                .response
                .status(),
            StatusCode::NOT_FOUND
        );
        let file = get(format!("{at}/file"), HeaderMap::new()).await;
        assert_eq!(
            file.response.headers()[header::CONTENT_DISPOSITION],
            "attachment; filename=\"_.._song.mp3\"; filename*=UTF-8''%5F%2E%2E%5Fsong%2Emp3"
        );
        assert_eq!(text(file).await, "sound");
        assert_eq!(
            get(format!("{at}/file"), HeaderMap::new())
                .await
                .response
                .status(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn a_page_sends_its_reader_only_to_the_web_or_its_own_recordings() {
        let video = format!("/visual/video/{}/stream", "a".repeat(32));
        let here = |path: &str| format!("http://127.0.0.1:58744{path}");
        assert_eq!(savable_address(PAGE, &here(&video)), Some(video.clone()));
        assert!(savable_address(PAGE, "https://example.com/a.zip").is_some());
        for refused in [
            here("/api/listSessions"),
            here("/open-file/token/notes.txt"),
            "http://192.168.1.1/a".to_string(),
            "javascript:alert(1)".to_string(),
            "file:///etc/passwd".to_string(),
        ] {
            assert_eq!(savable_address(PAGE, &refused), None, "{refused}");
        }
        let linked = format!("/linked/server{PAGE}");
        assert_eq!(savable_address(&linked, &here(&video)), None);
        assert!(savable_address(&linked, &here(&format!("/linked/server{video}"))).is_some());
    }

    #[test]
    fn media_names_come_from_the_file_and_leave_with_a_shared_copy() {
        let page =
            "<audio controls src=\"a/Rain%20song.mp3\"></audio><video><source src='x.mp4'></video>";
        let named = with_media_names(page);
        assert_eq!(
            named,
            "<audio data-gx-name=\"Rain song.mp3\" controls src=\"a/Rain%20song.mp3\"></audio><video data-gx-name=\"x.mp4\"><source src='x.mp4'></video>"
        );
        assert_eq!(
            without_media_names(named),
            "<audio data-gx-name=\".mp3\" controls src=\"a/Rain%20song.mp3\"></audio><video data-gx-name=\".mp4\"><source src='x.mp4'></video>"
        );
    }
}
