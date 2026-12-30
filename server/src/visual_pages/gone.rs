//! What is left of a Live page once its files are deleted: a small note (`visual-pages/gone/<id>.json`)
//! with its title, whose it was, why it went, and what replaced it.
//!
//! CDXC:LivePages 2026-12-27 WHY:
//! A page's record was the only place that said it was answered or replaced for every chat showing its card. Deleting the record 7 days after the page was replaced made the card "waiting" again in any chat whose own lists no longer named it (the removed list keeps 500, and a chat brought in from elsewhere has none), so the user found cards in the Inbox that opened as "This page is gone". The note outlives the page, so its card stays settled, its address opens the newer version, and a page that is really gone says why.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use axum::{
    http::{header, HeaderValue, StatusCode},
    response::IntoResponse,
};
use serde_json::{json, Value};

use super::store::{
    is_page_gone, is_page_id, page_exists, read_record_shared, visual_pages_dir, with_moved_owner,
    RECORD_WRITE_LOCK,
};
use crate::server::{AppState, RoutedResponse};

/// Notes are a few hundred bytes; by then no chat a client still loads shows the card.
const NOTE_MAX_AGE: Duration = Duration::from_secs(365 * crate::storage_cleanup::DAY.as_secs());
/// The record's fields a note keeps.
const KEPT_FIELDS: [&str; 9] = [
    "title",
    "createdAt",
    "sessionRef",
    "replyToSessionRef",
    "fromThread",
    "answeredAt",
    "retiredAt",
    "replacedBy",
    "withdrawn",
];

/// Why a page's files were deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// 90 days after it was sent.
    Age,
    /// 7 days after its agent replaced or withdrew it.
    Retired,
    /// The user deleted it on the Storage page.
    Space,
}

impl Why {
    fn name(self) -> &'static str {
        match self {
            Self::Age => "age",
            Self::Retired => "retired",
            Self::Space => "space",
        }
    }
}

fn notes_dir(gxserver_state_dir: &Path) -> PathBuf {
    visual_pages_dir(gxserver_state_dir).join("gone")
}

fn note_path(gxserver_state_dir: &Path, id: &str) -> PathBuf {
    notes_dir(gxserver_state_dir).join(format!("{id}.json"))
}

/// Whether page `id` was deleted here and left its note. One stored again since (its chat moved
/// back while an older Ghostex ran, which knows no notes) is not gone.
pub(crate) fn has_note(gxserver_state_dir: &Path, id: &str) -> bool {
    is_page_id(id)
        && note_path(gxserver_state_dir, id).is_file()
        && !page_exists(gxserver_state_dir, id)
}

pub(super) fn read(gxserver_state_dir: &Path, id: &str) -> Option<Value> {
    if !is_page_id(id) {
        return None;
    }
    let note = serde_json::from_slice(&fs::read(note_path(gxserver_state_dir, id)).ok()?).ok()?;
    Some((*with_moved_owner(Arc::new(note))).clone())
}

/// Changes the note of page `id` when it has one; `change` answers whether to write it.
pub(super) fn edit(gxserver_state_dir: &Path, id: &str, change: impl FnOnce(&mut Value) -> bool) {
    let _guard = RECORD_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !has_note(gxserver_state_dir, id) {
        return;
    }
    if let Some(mut note) = read(gxserver_state_dir, id) {
        if change(&mut note) {
            let _ = write(gxserver_state_dir, id, &note);
        }
    }
}

fn write(gxserver_state_dir: &Path, id: &str, note: &Value) -> std::io::Result<()> {
    fs::create_dir_all(notes_dir(gxserver_state_dir))?;
    let path = note_path(gxserver_state_dir, id);
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_vec(note).unwrap_or_default())?;
    fs::rename(&temporary, &path)
}

/// Leaves the note of page `id`, whose files are about to be deleted.
pub(super) fn leave(gxserver_state_dir: &Path, id: &str, why: Why) {
    let mut note = json!({
        "why": why.name(),
        "goneAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    });
    if let Some(record) = read_record_shared(gxserver_state_dir, id) {
        for field in KEPT_FIELDS {
            if let Some(value) = record.get(field).filter(|value| !value.is_null()) {
                note[field] = value.clone();
            }
        }
    }
    let _ = write(gxserver_state_dir, id, &note);
}

/// Page `id` is stored again, or could not be deleted.
pub(super) fn forget(gxserver_state_dir: &Path, id: &str) {
    let _ = fs::remove_file(note_path(gxserver_state_dir, id));
}

/// The record of page `id`, or its note once it is deleted.
pub(super) fn record_or_note(gxserver_state_dir: &Path, id: &str) -> Option<Arc<Value>> {
    read_record_shared(gxserver_state_dir, id)
        .or_else(|| read(gxserver_state_dir, id).map(Arc::new))
}

/// The newest stored version of the deleted page `id`, following each replacement in turn.
pub(super) fn newest_version(gxserver_state_dir: &Path, id: &str) -> Option<String> {
    let mut seen = HashSet::from([id.to_string()]);
    let mut at = id.to_string();
    let mut newest = None;
    while let Some(next) = record_or_note(gxserver_state_dir, &at).and_then(|record| {
        record["replacedBy"]["id"]
            .as_str()
            .filter(|next| is_page_id(next))
            .map(str::to_string)
    }) {
        if !seen.insert(next.clone()) {
            break;
        }
        if page_exists(gxserver_state_dir, &next) {
            newest = Some(next.clone());
        }
        at = next;
    }
    newest
}

fn day(raw: &Value) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(raw.as_str()?).ok()?;
    Some(
        at.with_timezone(&chrono::Local)
            .format("%-d %B %Y")
            .to_string(),
    )
}

/// Why page `id` is gone, in one or two plain sentences.
fn reason(gxserver_state_dir: &Path, id: &str) -> String {
    let Some(note) = read(gxserver_state_dir, id) else {
        return "Ghostex has no copy of it on this computer. If you still need it, ask for it in the chat it came from.".to_string();
    };
    let on = |field: &str| day(&note[field]).map_or(String::new(), |day| format!(" on {day}"));
    match note["why"].as_str() {
        Some("space") => {
            "It was deleted to free up space, under Live pages and recordings on the Storage page."
                .to_string()
        }
        Some("age") => format!(
            "It was sent{}. Pages are deleted 90 days after they are sent.",
            on("createdAt")
        ),
        _ if !note["answeredAt"].is_null() => format!(
            "You answered it{}, so nothing is left to do. A finished page is deleted 7 days after its agent puts it away.",
            on("answeredAt")
        ),
        _ if note["withdrawn"]["by"] == "user" => format!(
            "You withdrew it{}, so it needs no answer. Withdrawn pages are deleted after 7 days.",
            on("retiredAt")
        ),
        _ if note["replacedBy"].is_object() => {
            "A newer version replaced it, and that one is gone too. Replaced pages are deleted after 7 days."
                .to_string()
        }
        _ => format!(
            "Its agent replaced or withdrew it{}, so it needs no answer. Such pages are deleted after 7 days.",
            on("retiredAt")
        ),
    }
}

/// What the quote of a deleted page an agent is pointed at says: its title, why it is gone, and the
/// newer version to read instead.
pub(crate) fn lines(gxserver_state_dir: &Path, id: &str) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(title) = read(gxserver_state_dir, id)
        .as_ref()
        .and_then(|note| note["title"].as_str())
    {
        lines.push(format!("It was called \"{title}\"."));
    }
    match newest_version(gxserver_state_dir, id) {
        Some(newest) => {
            let title = record_or_note(gxserver_state_dir, &newest)
                .and_then(|record| record["title"].as_str().map(str::to_string))
                .unwrap_or_else(|| "Live page".to_string());
            lines.push(format!(
                "This page is deleted. Its newer version is \"{title}\" (page:{newest})."
            ));
        }
        None => lines.push(format!(
            "This page is gone. {}",
            reason(gxserver_state_dir, id)
        )),
    }
    lines
}

/// What the address of the missing page `id` answers: the newer version when there is one, else
/// why it is gone and, while its agent can still be reached, a button that asks for it again.
/// Blocking.
pub(super) fn respond(
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    id: &str,
    policy: &str,
) -> RoutedResponse {
    let dir = &paths.root_dir;
    let (status, body) = match newest_version(dir, id) {
        // A step inside the page rather than an HTTP redirect: a page of another computer comes
        // through its link, which passes no redirects on (computer.rs), and each viewer keeps its
        // own query and fragment.
        Some(newest) => (
            StatusCode::OK,
            shell(
                "Opening the newer version",
                &format!(
                    "<p>Opening the newer version of this page.</p><script>location.replace(location.pathname.replace(/[0-9a-f]{{32}}\\/?$/,\"{newest}\")+location.search+location.hash+(/gx-theme=/.test(location.hash)?\"&gx-moved=1\":\"\"))</script>"
                ),
            ),
        ),
        None => {
            let page = gone_page(paths, server_id, id);
            let masked = crate::session_chat_notice::screenshot_mode_on_at(paths);
            let page = if masked {
                super::broadcast_mask::masked_page(&page)
            } else {
                page
            };
            (StatusCode::NOT_FOUND, page)
        }
    };
    let mut response = (status, body).into_response();
    let policy = format!("sandbox allow-scripts; {policy}");
    for (name, value) in [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CONTENT_SECURITY_POLICY, policy.as_str()),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        if let Ok(value) = HeaderValue::from_str(value) {
            response.headers_mut().insert(name, value);
        }
    }
    RoutedResponse {
        endpoint_path: None,
        response,
    }
}

fn shell(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
        <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
        <title>{title}</title><style>:root{{color-scheme:light dark}}\
        body{{display:grid;place-content:center;justify-items:center;min-height:90vh;margin:0;padding:0 24px;\
        font:16px/1.5 system-ui,sans-serif;text-align:center}}h1{{font-size:20px;margin:0 0 8px}}\
        p{{margin:0 0 6px;max-width:52ch;opacity:.7}}p.name{{opacity:1}}\
        button{{font:inherit;margin-top:14px;padding:7px 16px;border-radius:8px;cursor:pointer;color:inherit;\
        background:transparent;border:1px solid color-mix(in srgb,currentColor 35%,transparent)}}\
        button:disabled{{cursor:default;opacity:.6}}</style></head><body>{body}</body></html>"
    )
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const ASK_SCRIPT: &str = "<script>(function(){var b=document.getElementById(\"ask\"),s=document.getElementById(\"said\");\
b.addEventListener(\"click\",function(){b.disabled=true;s.textContent=\"Asking…\";\
fetch(location.pathname.replace(/\\/+$/,\"\")+\"/request-changes\",{method:\"POST\",body:JSON.stringify({showAgain:true})})\
.then(function(r){return r.json();}).then(function(j){if(j.ok){b.remove();s.textContent=\"Asked. The new page will show in your Inbox.\";}\
else{b.disabled=false;s.textContent=j.error||\"That didn’t work. Try again.\";}})\
.catch(function(){b.disabled=false;s.textContent=\"Ghostex can’t be reached. Try again.\";});});})()</script>";

fn gone_page(paths: &crate::paths::GxserverPaths, server_id: &str, id: &str) -> String {
    let dir = &paths.root_dir;
    let note = read(dir, id).unwrap_or(Value::Null);
    let name = note["title"]
        .as_str()
        .filter(|title| !title.trim().is_empty())
        .map(|title| format!("<p class=\"name\">{}</p>", escaped(title)))
        .unwrap_or_default();
    let ask = if note["askedAgainAt"].is_string() {
        "<p>You asked for it again. The new page will show in your Inbox.</p>".to_string()
    } else if can_ask(paths, server_id, &note) {
        format!("<button id=\"ask\" type=\"button\">Ask for it again</button><p id=\"said\" role=\"status\"></p>{ASK_SCRIPT}")
    } else {
        String::new()
    };
    shell(
        "This page is gone",
        &format!(
            "<h1>This page is gone</h1>{name}<p>{}</p>{ask}",
            escaped(&reason(dir, id))
        ),
    )
}

fn can_ask(paths: &crate::paths::GxserverPaths, server_id: &str, note: &Value) -> bool {
    crate::storage::open_gxserver_database(paths)
        .ok()
        .and_then(|db| super::user_actions::resolve_page_target(&db, server_id, note))
        .is_some_and(|target| target.can_ask_for_changes)
}

/// "Ask for it again" on a deleted page: its agent is told to make the page anew.
pub(super) async fn ask_again(state: &Arc<AppState>, id: &str) -> Result<(), String> {
    const NO_AGENT: &str = "The agent that made this page can’t be reached any more.";
    let (worker, page) = (state.clone(), id.to_string());
    let found = tokio::task::spawn_blocking(move || {
        let note = read(&worker.paths.root_dir, &page)?;
        let db = crate::storage::open_gxserver_database(&worker.paths).ok()?;
        let server_id = worker.metadata.server_id.as_str();
        let target = super::user_actions::resolve_page_target(&db, server_id, &note)
            .filter(|target| target.can_ask_for_changes)?;
        Some((note, target))
    })
    .await
    .ok()
    .flatten();
    let Some((note, target)) = found else {
        return Err(NO_AGENT.to_string());
    };
    if note["askedAgainAt"].is_string() {
        return Ok(());
    }
    let title = note["title"].as_str().unwrap_or("Live page").to_string();
    // Written as a change request, which every client already shows in the user's own words.
    let change =
        json!({ "change": "Ghostex deleted this page. Make it again with what is true today." });
    let message = format!(
        "<ghostex-page-change page=\"{id}\" title=\"{}\">\n{change}\nPublish the new version with: ghostex show <file.html>\n</ghostex-page-change>",
        escaped(&title)
    );
    // The same for every press, so pressing twice sends one message.
    let gone_at_ms = note["goneAt"]
        .as_str()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map_or(0, |at| at.timestamp_millis());
    super::user_actions::deliver_change_once(state, id, &title, &target, &message, gone_at_ms)
        .await?;
    edit(&state.paths.root_dir, id, |note| {
        note["askedAgainAt"] =
            json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        true
    });
    Ok(())
}

/// Leaves notes for the pages deleted before notes existed, from the chats' own lists of pages
/// their agents retired, and answers their ids. Cheap once they are written.
pub(crate) fn note_earlier(
    db: &rusqlite::Connection,
    gxserver_state_dir: &Path,
) -> rusqlite::Result<Vec<String>> {
    let mut retired: HashSet<String> = HashSet::new();
    let mut lists = db.prepare(
        "SELECT json_extract(runtimeSettingsJson, '$.sessionChatPagesRetired') FROM sessions
        WHERE instr(runtimeSettingsJson, 'sessionChatPagesRetired') > 0",
    )?;
    for list in lists.query_map([], |row| row.get::<_, Option<String>>(0))? {
        let ids = list?.and_then(|list| serde_json::from_str::<Vec<String>>(&list).ok());
        retired.extend(ids.unwrap_or_default());
    }
    retired.retain(|id| {
        is_page_gone(gxserver_state_dir, id)
            && !page_exists(gxserver_state_dir, id)
            && !has_note(gxserver_state_dir, id)
    });
    if retired.is_empty() {
        return Ok(Vec::new());
    }
    let mut cards: std::collections::HashMap<String, Value> = Default::default();
    let mut indexes = db.prepare("SELECT pagesJson FROM session_chat_resources")?;
    for pages in indexes.query_map([], |row| row.get::<_, Option<String>>(0))? {
        let Some(Value::Array(pages)) =
            pages?.and_then(|pages| serde_json::from_str::<Value>(&pages).ok())
        else {
            continue;
        };
        for page in pages {
            let Some(id) = page["id"].as_str().filter(|id| retired.contains(*id)) else {
                continue;
            };
            // Another chat may have kept the card without its answer.
            if page["status"] == "answered" || !cards.contains_key(id) {
                cards.insert(id.to_string(), page.clone());
            }
        }
    }
    let mut noted = Vec::new();
    for id in retired {
        let card = cards.remove(&id).unwrap_or(Value::Null);
        let millis = |field: &str| {
            card[field]
                .as_i64()
                .and_then(chrono::DateTime::from_timestamp_millis)
                .map(|at| json!(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)))
        };
        let mut note = json!({
            "why": Why::Retired.name(),
            "goneAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        });
        if let Some(title) = card["title"].as_str() {
            note["title"] = json!(title);
        }
        if let Some(sent) = millis("atMs") {
            note["createdAt"] = sent;
        }
        if card["status"] == "answered" {
            if let Some(answered) = millis("settledAtMs").or_else(|| millis("atMs")) {
                note["answeredAt"] = answered;
            }
        }
        if write(gxserver_state_dir, &id, &note).is_ok() {
            noted.push(id);
        }
    }
    Ok(noted)
}

pub(super) fn prune_notes(gxserver_state_dir: &Path, now: SystemTime) {
    use crate::storage_cleanup::{is_older, Since};
    for entry in fs::read_dir(notes_dir(gxserver_state_dir))
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry
            .metadata()
            .is_ok_and(|metadata| is_older(&metadata, Since::Modified, NOTE_MAX_AGE, now))
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}
