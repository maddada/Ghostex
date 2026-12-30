//! A coordinator's thread's Live pages, shown in the coordinator's own chat: the page a thread
//! published (with `ghostex show`, on this computer or on a connected one) or the HTML file it
//! names on another computer (`ghostex show --computer`) is published again here as the
//! coordinator's page, so the user answers it in the coordinator's Inbox and the answers reach the
//! coordinator, which passes them on.
//!
//! CDXC:Coordinators 2026-11-29 DECISION:
//! User, of a coordinator's Inbox row "Input needed in Community themes library mockup" with an Open thread button for a thread on another computer that ran `ghostex show`: "I should never need to open the thread that's under coordinator, ever, unless it's blocked or something crazy like that ... You need to surface for me what I need to comment on. Here, instead of showing me 'input needed in community themes library mockup,' you should have actually shown me the actual live page itself ... we should never have this happen again." A thread's page reaches the coordinator's report as the coordinator's own page block (`forward_thread_pages`), which it puts in its reply like any page it publishes, and a coordinator publishes a file on another computer with `ghostex show --computer <name> <path>` (`/api/readVisualPage`). Open thread stays for what only the thread can answer (an approval, a blocked thread).
//! SEE-ALSO: server/src/server/coordinator_runtime/ and coordinator_remote_runtime.rs (the reports), server/src/coordinators/panel.rs `build_remote_row` (a remote thread waiting on a page is not "Input needed"), server/src/ghostex_cli/show.rs (`--computer`), server/src/coordinators/brief.rs and server/src/ghostex_cli/coordinator/ (threads report the path; the coordinator publishes).

use std::{fs, ops::Range, path::Path, sync::Arc};

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::{
    domain::{read_domain_rpc_params, DomainStateError},
    protocol::rpc_success,
    server::{domain_error_response, routed_json, AppState, RoutedResponse},
};

use super::{
    autofix::autofix_page,
    guards::{generic_title_refusal, question_placement_refusal},
    prepare::{page_too_large, prepare_page},
    publish::{publish_page, PublishError},
    serve::VISUAL_PAGE_ROUTE_PREFIX,
    store::{is_page_id, read_page, read_record, VISUAL_PAGE_MAX_BYTES},
    version::is_modern_page,
};

/// `/api/readVisualPage` `{pageId}` or `{file}`: a page stored here, or an HTML file on this
/// computer prepared as `ghostex show` would, for another computer to publish in its own chat.
/// `{video, offset}` reads part of a recording such a page names (videos/carry.rs).
pub(crate) const READ_VISUAL_PAGE_ENDPOINT: &str = "/api/readVisualPage";

/// A page read to be published again in another chat.
pub(crate) struct ForwardPage {
    pub(crate) title: String,
    pub(crate) html: String,
    /// It asks nothing and waits only to be marked seen.
    pub(crate) awaits_seen: bool,
    /// Recordings that stayed on the page's computer, one line each.
    pub(crate) missing_videos: Vec<String>,
}

impl ForwardPage {
    /// Copies the page's recordings here too, asking the page's computer through `ask`.
    pub(crate) fn with_videos(mut self, ask: impl FnMut(Value) -> Option<Value>) -> Self {
        (self.html, self.missing_videos) = super::videos::carry_videos(self.html, ask);
        self
    }

    pub(crate) fn from_answer(answer: &Value) -> Option<Self> {
        let html = answer.get("html").and_then(Value::as_str)?;
        if html.trim().is_empty() {
            return None;
        }
        Some(Self {
            title: answer
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or("Live page")
                .to_string(),
            html: html.to_string(),
            awaits_seen: answer.get("awaitsSeen").and_then(Value::as_bool) == Some(true),
            missing_videos: Vec::new(),
        })
    }
    /// From a `/api/readVisualPage` answer for an unpasted thread page: skips pages already
    /// answered or retired on the remote computer (Q676). Older peers omit those booleans.
    pub(crate) fn from_unpasted_answer(answer: &Value) -> Option<Self> {
        if answer.get("answered") == Some(&Value::Bool(true))
            || answer.get("retired") == Some(&Value::Bool(true))
        {
            return None;
        }
        Self::from_answer(answer)
    }
}

/// The page stored here under `id`.
pub(crate) fn stored_page(gxserver_state_dir: &Path, id: &str) -> Option<ForwardPage> {
    let record = read_record(gxserver_state_dir, id)?;
    let html = String::from_utf8(read_page(gxserver_state_dir, id)?).ok()?;
    Some(ForwardPage {
        title: record
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Live page")
            .to_string(),
        html,
        awaits_seen: record.get("awaitsSeen").and_then(Value::as_bool) == Some(true),
        missing_videos: Vec::new(),
    })
}

/// The global session ref a page stored here answers to.
pub(crate) fn stored_page_session_ref(gxserver_state_dir: &Path, id: &str) -> Option<String> {
    read_record(gxserver_state_dir, id)?
        .get("sessionRef")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// CDXC:Coordinators 2026-11-29 WHY:
/// Another computer's coordinator reads its threads' pages and the page files they name here (it is on the peer list, connected_computers/scope.rs). A peer can already start agents and type into terminals on this computer, so reading an HTML file it names gives it nothing new; the file must still be an absolute `.html` or `.htm` path, and the images it embeds are only those `prepare_page` embeds for `ghostex show`.
pub(crate) fn handle_read_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let state_dir = &state.paths.root_dir;
    let answer = if let Some(id) = params.get("pageId").and_then(Value::as_str) {
        let id = id.trim().to_ascii_lowercase();
        if !is_page_id(&id) {
            Err(DomainStateError::bad_request("pageId is not a page id."))
        } else {
            stored_page(state_dir, &id)
                .map(|page| {
                    let record = read_record(state_dir, &id);
                    let answered = record
                        .as_ref()
                        .and_then(|r| r.get("answeredAt"))
                        .is_some_and(|at| !at.is_null());
                    let retired = record
                        .as_ref()
                        .and_then(|r| r.get("retiredAt"))
                        .is_some_and(|at| !at.is_null());
                    json!({
                        "pageId": id,
                        "title": page.title,
                        "html": page.html,
                        "awaitsSeen": page.awaits_seen,
                        "answered": answered,
                        "retired": retired,
                    })
                })
                .ok_or_else(|| DomainStateError::not_found("No such page."))
        }
    } else if let Some(file) = params.get("file").and_then(Value::as_str) {
        read_file(&local_file_path(file.trim())).map_err(DomainStateError::bad_request)
    } else if let Some(link) = params.get("video").and_then(Value::as_str) {
        let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0);
        super::videos::read_chunk(link, offset)
            .ok_or_else(|| DomainStateError::not_found("No such recording."))
    } else {
        Err(DomainStateError::bad_request(
            "This call requires pageId, file or video.",
        ))
    };
    match answer {
        Ok(answer) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, answer),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// Whether `file` names a full path on some computer: this one's own rules, or a Windows drive
/// path (`C:\…`, `C:/…`) or share (`\\host\…`) for a Windows computer read from elsewhere.
///
/// CDXC:Coordinators 2026-12-16 WHY:
/// `ghostex show --computer <windows computer> C:\…` was refused on Linux and macOS because the path was checked by this computer's rules; the computer that holds the file decides (`local_file_path`).
pub(crate) fn is_full_path_on_some_computer(file: &str) -> bool {
    // `/…` is a full path on Linux and macOS, and the Git Bash spelling of one on Windows.
    Path::new(file).is_absolute() || file.starts_with('/') || is_windows_full_path(file)
}

/// `C:\…`, `C:/…` or `\\host\share\…`.
fn is_windows_full_path(file: &str) -> bool {
    let bytes = file.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/'))
        || file.starts_with("\\\\")
}

/// A Windows path with `/` for `\`, so its file name splits on any computer and `C:\a\p.html` and
/// `C:/a/p.html` name the same page; other paths come back unchanged.
pub(crate) fn with_forward_slashes_if_windows_path(path: &Path) -> std::path::PathBuf {
    let text = path.to_string_lossy();
    if is_windows_full_path(&text) {
        std::path::PathBuf::from(text.replace('\\', "/"))
    } else {
        path.to_path_buf()
    }
}

/// The path on this computer for a file named by another one: on Windows, the Git Bash and MSYS
/// spellings `/C:/…` and `/c/…` become `C:/…`, so every way an agent writes a Windows path reads.
fn local_file_path(file: &str) -> std::path::PathBuf {
    if cfg!(windows) {
        let bytes = file.as_bytes();
        if bytes.len() >= 4
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
            && bytes[3] == b'/'
        {
            return Path::new(&file[1..]).to_path_buf();
        }
        if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b'/'
        {
            return Path::new(&format!("{}:/{}", &file[1..2], &file[3..])).to_path_buf();
        }
    }
    Path::new(file).to_path_buf()
}

/// `{title, html, questions, awaitsSeen, currentLayout}` for an HTML file here, or for a list of
/// ready-made parts (parts/page.rs), which is drawn on the computer that has its pictures.
fn read_file(file: &Path) -> Result<Value, String> {
    if !file.is_absolute() {
        return Err("Give the file's full path on that computer.".to_string());
    }
    let ending = file
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(ending.as_str(), "html" | "htm" | "json") {
        return Err(format!(
            "{} is neither a list of parts (.json) nor an HTML file.",
            file.display()
        ));
    }
    let metadata = fs::metadata(file)
        .map_err(|_| format!("Could not find {} on that computer.", file.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a file.", file.display()));
    }
    if metadata.len() > VISUAL_PAGE_MAX_BYTES as u64 {
        return Err(page_too_large(
            usize::try_from(metadata.len()).unwrap_or(usize::MAX),
        ));
    }
    let source = fs::read_to_string(file).map_err(|_| {
        "The page is not UTF-8 text. Save it as UTF-8 and run ghostex show again.".to_string()
    })?;
    let source = if ending == "json" {
        let spec = serde_json::from_str::<Value>(&source)
            .ok()
            .filter(super::parts::page::is_spec)
            .ok_or_else(|| format!("{} is not a list of parts.", file.display()))?;
        super::parts::page::build(&spec, file.parent().unwrap_or(Path::new("/")))?
    } else {
        source
    };
    if let Some(refusal) = super::doubled_page_refusal(&source) {
        return Err(refusal);
    }
    let fixed = autofix_page(&source);
    let prepared = prepare_page(&fixed.html, file.parent().unwrap_or(Path::new("/")))?;
    let questions = page_question_tags(&fixed.html);
    let title = prepared.title.unwrap_or_else(|| {
        file.file_stem()
            .map(|stem| stem.to_string_lossy().trim().to_string())
            .filter(|stem| !stem.is_empty())
            .unwrap_or_else(|| "Live page".to_string())
    });
    Ok(json!({
        "title": title,
        "html": prepared.html,
        "awaitsSeen": questions.is_none(),
        "questions": questions,
        "currentLayout": is_modern_page(&fixed.html),
        "repairs": fixed.repairs,
    }))
}

/// The tags of the questions a page asks (`<gx-question tag="Q1">`), or `None` when it asks none:
/// the page holds the question kit (`<gx-questions>`) or sends answers of its own
/// (`ghostex.submit`).
///
/// CDXC:SessionChat 2026-10-14 WHY:
/// The chat counts a question page as unanswered until its answers come back, and links its tags, but the card only knows what the block says; the page's HTML is not in the transcript. So the block names the tags it asks (`"questions": [...]`), read here from the file being published.
pub(crate) fn page_question_tags(source: &str) -> Option<Vec<String>> {
    // Only markup the browser parses asks: a script, style or comment that spells a tag does not,
    // and only the questions of the form the kit reads (questions.rs `written_questions`).
    if !super::markup::has_element(source, "gx-questions") && !source.contains("ghostex.submit(") {
        return None;
    }
    let mut tags: Vec<String> = Vec::new();
    for question in super::questions::written_questions(source) {
        let tag = question.tag;
        if !tag.is_empty() && !tags.iter().any(|known| known.eq_ignore_ascii_case(&tag)) {
            tags.push(tag);
        }
    }
    Some(tags)
}

/// One Live page block (`{"page": {...}}` in a ```visual fence) in an agent's reply.
pub(crate) struct PageBlock {
    /// The whole fence, from its opening backticks to the end of its closing ones.
    range: Range<usize>,
    /// The page's id, from the end of its address.
    pub(crate) id: String,
    /// The block's `page` object.
    page: Value,
}

impl PageBlock {
    /// Question tags listed in this page block (`"questions": ["Q1", ...]`), if any.
    pub(crate) fn questions(&self) -> Vec<String> {
        self.page
            .get("questions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_string)
            .collect()
    }
}

/// Whether `text` shows a Live page.
pub(crate) fn has_page_blocks(text: &str) -> bool {
    text.contains("```visual") && !page_blocks(text).is_empty()
}

/// Every Live page block in `text`, in order.
pub(crate) fn page_blocks(text: &str) -> Vec<PageBlock> {
    let mut blocks = Vec::new();
    let mut from = 0;
    while let Some(start) = text[from..].find("```visual").map(|at| from + at) {
        let body_start = start + "```visual".len();
        let Some(close) = text[body_start..].find("```").map(|at| body_start + at) else {
            break;
        };
        let end = close + "```".len();
        from = end;
        let Ok(block) = serde_json::from_str::<Value>(text[body_start..close].trim()) else {
            continue;
        };
        let Some(page) = block.get("page").filter(|page| page.is_object()) else {
            continue;
        };
        let Some(id) = page
            .get("url")
            .and_then(Value::as_str)
            .and_then(|url| url.rsplit_once(VISUAL_PAGE_ROUTE_PREFIX))
            .map(|(_, id)| {
                id.split(['/', '?', '#'])
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
            })
            .filter(|id| is_page_id(id))
        else {
            continue;
        };
        blocks.push(PageBlock {
            range: start..end,
            id,
            page: page.clone(),
        });
    }
    blocks
}

/// The coordinator's own block for a page published here: the thread's block with this
/// computer's address, and the questions and seen mark the page itself says when the block did
/// not.
fn local_block(state: &AppState, original: &Value, id: &str, page: &ForwardPage) -> String {
    let mut block = original.clone();
    block["url"] = json!(format!(
        "http://127.0.0.1:{}{VISUAL_PAGE_ROUTE_PREFIX}{id}",
        state.config.listeners.local.port
    ));
    if block.get("title").and_then(Value::as_str).is_none() {
        block["title"] = json!(page.title);
    }
    if block.get("open").is_none() {
        block["open"] = json!("popup");
    }
    if page.awaits_seen {
        block["awaitsSeen"] = json!(true);
    }
    format!("```visual\n{}\n```", json!({ "page": block }))
}

/// Publishes `page` here as the page of `coordinator_ref` (a global session ref) and returns the
/// block that shows it, built from the thread's block `original` (the block's `page` object; a
/// page published from a file passes the block `ghostex show` would print).
fn publish_for_coordinator(
    state: &Arc<AppState>,
    coordinator_ref: &str,
    page: &ForwardPage,
    original: &Value,
) -> Result<String, String> {
    if let Some(refusal) = generic_title_refusal(&page.title) {
        return Err(refusal);
    }
    if let Some(refusal) = question_placement_refusal(&page.html) {
        return Err(refusal);
    }
    if crate::ghostex_cli::visual_page_check::has_chrome() {
        if let Ok(report) = crate::ghostex_cli::visual_page_check::check_for_show(&page.html) {
            if !report.blocking.is_empty() {
                return Err(format!(
                    "failed layout/pick check ({} issue{}): {}",
                    report.blocking.len(),
                    if report.blocking.len() == 1 { "" } else { "s" },
                    report.blocking[0]
                ));
            }
        }
    }
    match publish_page(
        state,
        &page.title,
        &page.html,
        Some(coordinator_ref),
        None,
        page.awaits_seen,
    ) {
        Ok(id) => Ok(local_block(state, original, &id, page)),
        Err(PublishError::Refused(refusal)) => Err(refusal),
        Err(PublishError::Io(error)) => Err(format!("Could not save the page: {error}")),
    }
}

/// A thread's reply with its pages moved to its coordinator.
pub(crate) struct ForwardedPages {
    pub(crate) message: String,
    /// How many of its pages are now the coordinator's.
    pub(crate) moved: usize,
    /// Why a page could not be moved, one line each.
    pub(crate) failures: Vec<String>,
    /// Recordings of moved pages that stayed on their computer, one line each.
    pub(crate) missing_videos: Vec<String>,
}

/// Every page block in a thread's `message` that is not already its coordinator's, published again
/// as the coordinator's page (read through `read`, by page id) and its block swapped for the
/// coordinator's. A block whose page cannot be read or published stays as it was, with the reason.
pub(crate) fn forward_thread_pages(
    state: &Arc<AppState>,
    coordinator_ref: &str,
    message: &str,
    mut read: impl FnMut(&str) -> Option<ForwardPage>,
) -> ForwardedPages {
    let blocks = page_blocks(message);
    let mut out = String::with_capacity(message.len());
    let mut at = 0;
    let mut moved = 0;
    let mut failures = Vec::new();
    let mut missing_videos = Vec::new();
    for block in blocks {
        out.push_str(&message[at..block.range.start]);
        at = block.range.end;
        let original = &message[block.range.clone()];
        let already_coordinators = stored_page_session_ref(&state.paths.root_dir, &block.id)
            .is_some_and(|owner| owner == coordinator_ref);
        if already_coordinators {
            out.push_str(original);
            continue;
        }
        let title = block
            .page
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Live page")
            .to_string();
        let Some(page) = read(&block.id) else {
            failures.push(format!("\"{title}\" could not be read from its computer."));
            out.push_str(original);
            continue;
        };
        match publish_for_coordinator(state, coordinator_ref, &page, &block.page) {
            Ok(local) => {
                moved += 1;
                missing_videos.extend(page.missing_videos);
                out.push_str(&local);
            }
            Err(reason) => {
                failures.push(format!("\"{title}\": {reason}"));
                out.push_str(original);
            }
        }
    }
    out.push_str(&message[at..]);
    ForwardedPages {
        message: out,
        moved,
        failures,
        missing_videos,
    }
}

/// Metadata key recording thread-published page IDs already forwarded to their coordinator (Q676).
pub(crate) fn forwarded_thread_pages_key(thread_key: &str) -> String {
    format!("threadForwardedPages:{thread_key}")
}

/// Page IDs already forwarded from `thread_key` to its coordinator, lowercased.
pub(crate) fn read_forwarded_thread_pages(
    db: &rusqlite::Connection,
    thread_key: &str,
) -> std::collections::HashSet<String> {
    use rusqlite::OptionalExtension;
    let stored: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [forwarded_thread_pages_key(thread_key)],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    stored
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|id| id.to_ascii_lowercase())
        .collect()
}

/// Records `ids` as forwarded from `thread_key` so later turns of that thread do not re-forward them.
pub(crate) fn note_forwarded_thread_pages(
    db: &rusqlite::Connection,
    thread_key: &str,
    ids: &[String],
) {
    if ids.is_empty() {
        return;
    }
    use rusqlite::OptionalExtension;
    let mut known: Vec<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [forwarded_thread_pages_key(thread_key)],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .unwrap_or_default();
    let mut changed = false;
    for id in ids {
        let lower = id.to_ascii_lowercase();
        if !known.iter().any(|k| k.eq_ignore_ascii_case(&lower)) {
            known.push(lower);
            changed = true;
        }
    }
    if !changed {
        return;
    }
    if known.len() > 80 {
        known.drain(..known.len() - 80);
    }
    if let Ok(text) = serde_json::to_string(&known) {
        let _ = db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            rusqlite::params![
                forwarded_thread_pages_key(thread_key),
                text,
                chrono::Utc::now().to_rfc3339()
            ],
        );
        // The coordinator's index leaves forwarded pages out (session_chat_resources.rs
        // `is_forwarded_unpasted`), so its composed copy is stale now.
        if let Some((project_id, session_id)) = thread_key
            .split_once(':')
            .filter(|(_, id)| !id.contains(':'))
        {
            crate::session_chat_resources::invalidate_session(project_id, session_id);
        } else {
            crate::session_chat_resources::mark_changed();
        }
    }
}

/// Forwards every pasted page block in `message` AND any unpasted `ghostex show` pages in
/// `extra_page_ids` (republishing each for `coordinator_ref` and appending its block) (Q676).
pub(crate) fn forward_unpasted_thread_pages(
    state: &Arc<AppState>,
    coordinator_ref: &str,
    message: &str,
    extra_page_ids: &[String],
    mut read_pasted: impl FnMut(&str) -> Option<ForwardPage>,
    mut read_unpasted: impl FnMut(&str) -> Option<ForwardPage>,
) -> (ForwardedPages, Vec<String>) {
    let mut seen: std::collections::HashSet<String> = page_blocks(message)
        .into_iter()
        .map(|block| block.id.to_ascii_lowercase())
        .collect();
    let mut forwarded = forward_thread_pages(state, coordinator_ref, message, &mut read_pasted);
    let mut handled: Vec<String> = seen.iter().cloned().collect();
    for id in extra_page_ids {
        let lower = id.to_ascii_lowercase();
        if !seen.insert(lower.clone()) {
            continue;
        }
        let already_coordinators = stored_page_session_ref(&state.paths.root_dir, &lower)
            .is_some_and(|owner| owner == coordinator_ref);
        if already_coordinators {
            handled.push(lower);
            continue;
        }
        let Some(page) = read_unpasted(&lower) else {
            continue;
        };
        let mut original = json!({
            "title": page.title,
            "open": "popup",
        });
        if let Some(tags) = page_question_tags(&page.html) {
            original["questions"] = json!(tags);
        } else if page.awaits_seen {
            original["awaitsSeen"] = json!(true);
        }
        match publish_for_coordinator(state, coordinator_ref, &page, &original) {
            Ok(block) => {
                forwarded.moved += 1;
                forwarded.missing_videos.extend(page.missing_videos);
                if !forwarded.message.trim().is_empty() {
                    forwarded.message.push_str("\n\n");
                }
                forwarded.message.push_str(&block);
                handled.push(lower);
            }
            Err(reason) => {
                forwarded
                    .failures
                    .push(format!("\"{}\": {reason}", page.title));
            }
        }
    }
    (forwarded, handled)
}

/// The lines a thread report ends with when its pages were moved here, or could not be.
pub(crate) fn forwarded_note(forwarded: &ForwardedPages) -> Option<String> {
    let mut note = String::new();
    if forwarded.moved > 0 {
        note.push_str(&format!(
            "Ghostex published {} here as your own page{}: put {} from its message in your reply exactly as printed, so the user sees {} in your Inbox, and pass their answers on to the thread.",
            if forwarded.moved == 1 { "its Live page" } else { "its Live pages" },
            if forwarded.moved == 1 { "" } else { "s" },
            if forwarded.moved == 1 { "the ```visual block" } else { "the ```visual blocks" },
            if forwarded.moved == 1 { "it" } else { "them" },
        ));
    }
    if !forwarded.failures.is_empty() {
        if !note.is_empty() {
            note.push(' ');
        }
        note.push_str("Ghostex could not publish a page of it here: ");
        note.push_str(&forwarded.failures.join(" "));
        note.push_str(" Ask the thread for the page's file path and run `ghostex show --computer <its computer> <path>` (leave out --computer for this computer).");
    }
    for missing in &forwarded.missing_videos {
        if !note.is_empty() {
            note.push(' ');
        }
        note.push_str(missing);
    }
    (!note.is_empty()).then_some(note)
}
