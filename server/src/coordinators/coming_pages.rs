//! "Being built": the Live pages a coordinator's user asked for that are not shown yet, kept here
//! so the Inbox lists them in the user's own words until each one is ready.
//!
//! CDXC:Coordinators 2026-12-06 DECISION:
//! User: "When you give a thread the task to give a live page, then you should show me here in my inbox something called "Being built". I can click on it to see which live pages are coming ... because sometimes I forget what live pages I asked for and what I didn't ask for". On the mockup they picked a row inside the Inbox next to Snoozed and Recent that opens the list (Q609 A, not a tab), the coordinator's own pages on it too (Q610 A), on desktop, web and phone (Q611). A page is added when a coordinator starts a thread whose brief asks for a Live page (`brief_asks_for_page`) or names it (`start-thread --page`), or adds its own (`ghostex coordinator page add`). It leaves the list when the page is shown (`note_page_shown`, from every `ghostex show`) or the user drops it; a thread that ended before it was done reads Stopped, with Restart and Drop.
//! SEE-ALSO: server/src/coordinators/panel.rs (rides as `work.beingBuilt`), server/src/visual_pages/publish.rs (`note_page_shown`), packages/gx-chat-core/src/extras/being_built.rs (the Inbox row and list), apps/desktop/src/app/native_chat/being_built.rs and apps/mobile/app/src/chat/native/cards/BeingBuilt.tsx (drawn).

use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use super::records::{now_iso, sql_error, SessionKey, ThreadRecord};
use super::remote_threads::RemoteThreadRecord;
use crate::domain::DomainStateError;

/// The longest a page's title and the user's words are kept.
const TITLE_MAX_CHARS: usize = 120;
const ASK_MAX_CHARS: usize = 280;

/// One page on a coordinator's Being built list.
#[derive(Clone, Debug, PartialEq)]
pub struct ComingPage {
    pub id: i64,
    pub coordinator: SessionKey,
    /// The computer its thread runs on, `None` for this one.
    pub builder_server_id: Option<String>,
    /// Who makes it: a thread, or the coordinator itself (`builder == coordinator`).
    pub builder: SessionKey,
    pub title: String,
    pub ask: String,
    /// `brief` (its thread's brief asked for a page), `flag` (`start-thread --page`), `own`.
    pub source: String,
    pub asked_at: String,
}

impl ComingPage {
    fn by_coordinator(&self) -> bool {
        self.builder_server_id.is_none() && self.builder == self.coordinator
    }
}

fn clip(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    let mut clipped: String = text.chars().take(max.saturating_sub(1)).collect();
    clipped = clipped.trim_end().to_string();
    clipped.push('\u{2026}');
    clipped
}

/// A title as compared: lower case, letters and digits only, single spaces.
fn normalized(title: &str) -> String {
    title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a brief asks its thread for a Live page: a sentence where "live page" follows, within a
/// few words, a verb that asks for one ("Build one Ghostex Live page", "give me a live page").
/// Mentions that ask for nothing ("the user's OK on a Live page before you build it", "Live pages:
/// put each question ...", "never publish a live page") do not count.
pub fn brief_asks_for_page(brief: &str) -> bool {
    const VERBS: &[&str] = &[
        "build", "make", "write", "draw", "create", "prepare", "give", "send", "mock",
    ];
    const NEGATIONS: &[&str] = &["not", "never", "don't", "dont", "no", "without"];
    let lower = brief.to_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find("live page") {
        let at = from + found;
        from = at + "live page".len();
        let sentence_start = lower[..at]
            .rfind(['.', '\n', '!', '?', ';', ':'])
            .map_or(0, |end| end + 1);
        let words: Vec<String> = lower[sentence_start..at]
            .split_whitespace()
            .map(|word| {
                word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
                    .to_string()
            })
            .filter(|word| !word.is_empty())
            .collect();
        let near = &words[words.len().saturating_sub(5)..];
        if near.iter().any(|word| NEGATIONS.contains(&word.as_str())) {
            continue;
        }
        if near.iter().any(|word| VERBS.contains(&word.as_str())) {
            return true;
        }
    }
    false
}

/// The user's own words in a brief: its first quoted passage long enough to be an ask.
pub fn users_words(brief: &str) -> String {
    let pairs = [('\u{201c}', '\u{201d}'), ('"', '"')];
    let mut best: Option<(usize, String)> = None;
    for (open, close) in pairs {
        let mut rest = brief;
        let mut offset = 0;
        while let Some(start) = rest.find(open) {
            let after = &rest[start + open.len_utf8()..];
            let Some(end) = after.find(close) else {
                break;
            };
            let quoted = after[..end].trim();
            if quoted.chars().count() >= 15 && !quoted.contains('\n') {
                let position = offset + start;
                if best.as_ref().is_none_or(|(at, _)| position < *at) {
                    best = Some((position, quoted.to_string()));
                }
                break;
            }
            let consumed = start + open.len_utf8() + end + close.len_utf8();
            offset += consumed;
            rest = &rest[consumed..];
        }
    }
    best.map(|(_, words)| clip(&words, ASK_MAX_CHARS))
        .unwrap_or_default()
}

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ComingPage> {
    Ok(ComingPage {
        id: row.get("id")?,
        coordinator: (
            row.get("coordinatorProjectId")?,
            row.get("coordinatorSessionId")?,
        ),
        builder_server_id: row.get("builderServerId")?,
        builder: (row.get("builderProjectId")?, row.get("builderSessionId")?),
        title: row.get("title")?,
        ask: row.get("ask")?,
        source: row.get("source")?,
        asked_at: row.get("askedAt")?,
    })
}

const OPEN_PAGES: &str = "SELECT * FROM coordinator_coming_pages WHERE shownAt IS NULL AND droppedAt IS NULL ORDER BY id";

/// Every page still being built, by coordinator, oldest first. One small read per panel refresh.
pub fn list_open_coming_pages(db: &Connection) -> HashMap<SessionKey, Vec<ComingPage>> {
    let mut by_coordinator: HashMap<SessionKey, Vec<ComingPage>> = HashMap::new();
    let pages = db.prepare_cached(OPEN_PAGES).and_then(|mut statement| {
        statement
            .query_map([], read_row)?
            .collect::<rusqlite::Result<Vec<_>>>()
    });
    for page in pages.unwrap_or_default() {
        by_coordinator
            .entry(page.coordinator.clone())
            .or_default()
            .push(page);
    }
    by_coordinator
}

fn open_pages_of(db: &Connection, coordinator: &SessionKey) -> Vec<ComingPage> {
    list_open_coming_pages(db)
        .remove(coordinator)
        .unwrap_or_default()
}

/// Adds a page to a coordinator's list and gives its id. A page of the same title still on the
/// list is the same page (a thread started again on it, Restart): it moves to its new maker.
pub fn add_coming_page(
    db: &Connection,
    coordinator: &SessionKey,
    builder_server_id: Option<&str>,
    builder: &SessionKey,
    title: &str,
    ask: &str,
    source: &str,
) -> Result<i64, DomainStateError> {
    let title = clip(title, TITLE_MAX_CHARS);
    if title.is_empty() {
        return Err(DomainStateError::bad_request(
            "A page on Being built needs a title.",
        ));
    }
    let ask = clip(ask, ASK_MAX_CHARS);
    let same = open_pages_of(db, coordinator)
        .into_iter()
        .find(|page| normalized(&page.title) == normalized(&title));
    if let Some(page) = same {
        db.execute(
            "UPDATE coordinator_coming_pages SET builderServerId = ?2, builderProjectId = ?3, builderSessionId = ?4, ask = CASE WHEN ?5 = '' THEN ask ELSE ?5 END WHERE id = ?1",
            params![page.id, builder_server_id, builder.0, builder.1, ask],
        )
        .map_err(sql_error)?;
        return Ok(page.id);
    }
    db.execute(
        "INSERT INTO coordinator_coming_pages (coordinatorProjectId, coordinatorSessionId, builderServerId, builderProjectId, builderSessionId, title, ask, source, askedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            coordinator.0,
            coordinator.1,
            builder_server_id,
            builder.0,
            builder.1,
            title,
            ask,
            source,
            now_iso()
        ],
    )
    .map_err(sql_error)?;
    Ok(db.last_insert_rowid())
}

/// A thread just linked to its coordinator: its page goes on the list when `page` names it
/// (`start-thread --page`) or its brief asks for one, titled `page`, else the thread's title.
/// Gives the page's id, `None` when the brief asks for no page.
#[allow(clippy::too_many_arguments)]
pub fn note_thread_page(
    db: &Connection,
    coordinator: &SessionKey,
    builder_server_id: Option<&str>,
    thread: &SessionKey,
    brief: &str,
    page: Option<&str>,
    ask: Option<&str>,
    thread_title: &str,
) -> Option<i64> {
    let named = page.map(str::trim).filter(|page| !page.is_empty());
    let (title, source) = match named {
        Some(page) => (page.to_string(), "flag"),
        None if brief_asks_for_page(brief) => (thread_title.trim().to_string(), "brief"),
        None => return None,
    };
    let ask = ask
        .map(str::trim)
        .filter(|ask| !ask.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| users_words(brief));
    add_coming_page(
        db,
        coordinator,
        builder_server_id,
        thread,
        &title,
        &ask,
        source,
    )
    .ok()
}

/// Takes a page off its coordinator's list (Drop, `ghostex coordinator page drop`). False when it
/// is not on that coordinator's list.
pub fn drop_coming_page(
    db: &Connection,
    coordinator: &SessionKey,
    id: i64,
) -> Result<bool, DomainStateError> {
    let changed = db
        .execute(
            "UPDATE coordinator_coming_pages SET droppedAt = ?4 WHERE id = ?1 AND coordinatorProjectId = ?2 AND coordinatorSessionId = ?3 AND shownAt IS NULL AND droppedAt IS NULL",
            params![id, coordinator.0, coordinator.1, now_iso()],
        )
        .map_err(sql_error)?;
    Ok(changed > 0)
}

/// The latest report of a page's thread (here or on another computer), where it names the page
/// file it made.
fn thread_report(db: &Connection, page: &ComingPage) -> Option<String> {
    let report: Option<Option<String>> = match &page.builder_server_id {
        Some(server_id) => db
            .query_row(
                "SELECT lastReport FROM coordinator_remote_threads WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
                params![server_id, page.builder.0, page.builder.1],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten(),
        None => db
            .query_row(
                "SELECT lastReport FROM coordinator_threads WHERE projectId = ?1 AND sessionId = ?2",
                params![page.builder.0, page.builder.1],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten(),
    };
    report.flatten()
}

/// `path` as a report may write it: whole, or under `~`.
fn path_spellings(path: &std::path::Path) -> Vec<String> {
    let whole = path.to_string_lossy().to_string();
    let mut spellings = vec![whole.clone()];
    let home = crate::resume_lookup::home_dir();
    if let Ok(rest) = path.strip_prefix(&home) {
        spellings.push(format!("~/{}", rest.to_string_lossy()));
    }
    spellings
}

/// Which page on the list a page just shown by `publisher` is: one its own thread makes (a thread
/// showing its page), or, shown by the coordinator, the one of the same title, else the one whose
/// thread's report names the file it was shown from.
fn shown_page(
    db: &Connection,
    publisher: &SessionKey,
    title: &str,
    source: Option<&std::path::Path>,
) -> Option<i64> {
    let title = normalized(title);
    let all = list_open_coming_pages(db);
    let pages: Vec<&ComingPage> = all.values().flatten().collect();
    // A thread showing a page shows its own page (the one of that title first).
    let own: Vec<&&ComingPage> = pages
        .iter()
        .filter(|page| {
            !page.by_coordinator() && page.builder_server_id.is_none() && page.builder == *publisher
        })
        .collect();
    if let Some(page) = own
        .iter()
        .find(|page| normalized(&page.title) == title)
        .or(own.first())
    {
        return Some(page.id);
    }
    let of_coordinator: Vec<&&ComingPage> = pages
        .iter()
        .filter(|page| page.coordinator == *publisher)
        .collect();
    if let Some(page) = of_coordinator
        .iter()
        .find(|page| normalized(&page.title) == title)
    {
        return Some(page.id);
    }
    let source = source?;
    let spellings = path_spellings(source);
    of_coordinator
        .iter()
        .filter(|page| !page.by_coordinator())
        .find(|page| {
            thread_report(db, page).is_some_and(|report| {
                spellings
                    .iter()
                    .any(|spelling| report.contains(spelling.as_str()))
            })
        })
        .map(|page| page.id)
}

/// A page was just shown (`ghostex show`, a thread's page shown again in its coordinator's chat):
/// it leaves Being built, and the coordinator's next panel refresh shows that. `publisher` is the
/// session that showed it.
pub fn note_page_shown(
    db: &Connection,
    publisher: &SessionKey,
    title: &str,
    source: Option<&std::path::Path>,
    page_id: &str,
) {
    if let Some(id) = shown_page(db, publisher, title, source) {
        let _ = db.execute(
            "UPDATE coordinator_coming_pages SET shownAt = ?2, shownPageId = ?3 WHERE id = ?1 AND shownAt IS NULL",
            params![id, now_iso(), page_id],
        );
    }
}

/// What a panel compares to learn its Being built list is unchanged: the pages, and when each
/// one's thread last reported (which moves it to Almost ready).
pub fn coming_pages_input(
    pages: &[ComingPage],
    threads: &HashMap<SessionKey, &ThreadRecord>,
    remote: &HashMap<(String, SessionKey), &RemoteThreadRecord>,
) -> Vec<(i64, Option<String>)> {
    pages
        .iter()
        .map(|page| {
            let reported = match &page.builder_server_id {
                Some(server) => remote
                    .get(&(server.clone(), page.builder.clone()))
                    .and_then(|thread| thread.reported_at.clone()),
                None => threads
                    .get(&page.builder)
                    .and_then(|thread| thread.reported_at.clone()),
            };
            (page.id, reported)
        })
        .collect()
}

/// Where a page stands: `building`, `almost` (its thread handed it in after it was asked for, and
/// the coordinator is checking it before it shows it), or `stopped` (its thread ended or was
/// dropped before the page was done), with why for a stopped one.
fn page_state(
    page: &ComingPage,
    row: Option<&Value>,
    reported_at: Option<&str>,
) -> (&'static str, &'static str) {
    if page.by_coordinator() {
        return ("building", "");
    }
    let Some(row) = row else {
        return (
            "stopped",
            "The thread was dropped before the page was done.",
        );
    };
    let state = row["state"].as_str().unwrap_or_default();
    let reported_since = reported_at.is_some_and(|at| at > page.asked_at.as_str());
    match state {
        "working" | "waiting" => ("building", ""),
        "closed" if !reported_since => ("stopped", "The thread ended before the page was done."),
        "done" if !reported_since => ("stopped", "The thread ended before the page was done."),
        _ if reported_since => ("almost", ""),
        _ if row["stuck"] == true => ("stopped", "The thread stopped before the page was done."),
        _ => ("building", ""),
    }
}

/// A coordinator's Being built list as its chat's Inbox reads it (`work.beingBuilt`): Almost
/// ready first, then Being built, then Stopped, each oldest first. `rows` are its panel's thread
/// rows; `reported` is each thread's last report time from [`coming_pages_input`].
pub fn coming_pages_value(
    pages: &[ComingPage],
    rows: &[Value],
    reported: &[(i64, Option<String>)],
) -> Value {
    let mut entries: Vec<(u8, Value)> = pages
        .iter()
        .map(|page| {
            let row = rows.iter().find(|row| {
                row["projectId"] == page.builder.0.as_str()
                    && row["sessionId"] == page.builder.1.as_str()
                    && match &page.builder_server_id {
                        Some(server) => row["serverId"] == server.as_str(),
                        None => row.get("serverId").is_none(),
                    }
            });
            let reported_at = reported
                .iter()
                .find(|(id, _)| *id == page.id)
                .and_then(|(_, at)| at.as_deref());
            let (state, why) = page_state(page, row, reported_at);
            let mut builder = if page.by_coordinator() {
                json!({ "kind": "coordinator" })
            } else {
                json!({
                    "kind": "thread",
                    "projectId": page.builder.0,
                    "sessionId": page.builder.1,
                })
            };
            if let Some(row) = row {
                for field in ["title", "agent", "globalRef", "serverId", "computer"] {
                    if let Some(value) = row.get(field).filter(|value| !value.is_null()) {
                        builder[field] = value.clone();
                    }
                }
            }
            let rank = match state {
                "almost" => 0,
                "building" => 1,
                _ => 2,
            };
            (
                rank,
                json!({
                    "id": page.id.to_string(),
                    "title": page.title,
                    "ask": page.ask,
                    "askedAt": page.asked_at,
                    "state": state,
                    "why": why,
                    "builder": builder,
                }),
            )
        })
        .collect();
    entries.sort_by_key(|(rank, _)| *rank);
    Value::Array(entries.into_iter().map(|(_, entry)| entry).collect())
}

/// `ghostex coordinator page list` and the board ops: a coordinator's open pages as plain rows.
pub fn coming_pages_list(db: &Connection, coordinator: &SessionKey) -> Value {
    let rows = super::panel::cached_thread_rows(coordinator);
    let pages = open_pages_of(db, coordinator);
    let reported: Vec<(i64, Option<String>)> = pages
        .iter()
        .map(|page| {
            let at: Option<String> = match &page.builder_server_id {
                Some(server) => db
                    .query_row(
                        "SELECT reportedAt FROM coordinator_remote_threads WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
                        params![server, page.builder.0, page.builder.1],
                        |row| row.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .flatten(),
                None => db
                    .query_row(
                        "SELECT reportedAt FROM coordinator_threads WHERE projectId = ?1 AND sessionId = ?2",
                        params![page.builder.0, page.builder.1],
                        |row| row.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .flatten(),
            };
            (page.id, at)
        })
        .collect();
    coming_pages_value(&pages, &rows, &reported)
}

/// The Being built ops of `/api/coordinatorBoard` (`beingBuiltAdd`, `beingBuiltList`,
/// `beingBuiltDrop`), `None` for any other op.
pub fn handle_coming_pages_op(
    db: &Connection,
    coordinator: &SessionKey,
    params: &serde_json::Map<String, Value>,
) -> Option<Result<Value, DomainStateError>> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
    };
    match text("op") {
        "beingBuiltList" => Some(Ok(json!({ "pages": coming_pages_list(db, coordinator) }))),
        "beingBuiltAdd" => Some(
            add_coming_page(
                db,
                coordinator,
                None,
                coordinator,
                text("title"),
                text("ask"),
                "own",
            )
            .map(
                |id| json!({ "id": id.to_string(), "title": clip(text("title"), TITLE_MAX_CHARS) }),
            ),
        ),
        "beingBuiltDrop" => {
            let id = text("id")
                .trim_start_matches(['P', 'p'])
                .parse::<i64>()
                .ok();
            Some(match id {
                Some(id) => drop_coming_page(db, coordinator, id).and_then(|dropped| {
                    if dropped {
                        Ok(json!({ "dropped": true, "id": id.to_string() }))
                    } else {
                        Err(DomainStateError::not_found(
                            "That page is not on this coordinator's Being built list.",
                        ))
                    }
                }),
                None => Err(DomainStateError::bad_request(
                    "beingBuiltDrop needs the page's id.",
                )),
            })
        }
        _ => None,
    }
}
