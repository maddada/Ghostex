//! "Being built": the Live pages a coordinator's user asked for that are not shown yet, kept here
//! so the Inbox lists them in the user's own words until each one is ready.
//!
//! CDXC:Coordinators 2026-12-06 DECISION:
//! User: "When you give a thread the task to give a live page, then you should show me here in my inbox something called "Being built". I can click on it to see which live pages are coming ... because sometimes I forget what live pages I asked for and what I didn't ask for". On the mockup they picked a row inside the Inbox next to Snoozed and Recent that opens the list (Q609 A, not a tab), the coordinator's own pages on it too (Q610 A), on desktop, web and phone (Q611). A page is added when a coordinator starts a thread whose brief asks for a Live page (`brief_asks_for_page`) or names it (`start-thread --page`), or adds its own (`ghostex coordinator page add`). It leaves the list when the page is shown (`note_page_shown`, from every `ghostex show`) or the user drops it; a thread that ended before it was done reads Stopped, with Restart and Drop.
//! CDXC:Coordinators 2026-12-07 WHY:
//! A thread's page stayed on Being built as "Almost ready" for 5 hours after the coordinator showed it (`ghostex show page.html`) and resolved the thread: its `<title>` differed from the thread title, `coordinator_threads.lastReport` is a 600-char excerpt (`COORDINATOR_THREAD_REPORT_EXCERPT_MAX_CHARS`) that can cut off file paths, `ghostex show` did not clean `.`/`..` or send a remote path, reports often name `page.json` (`ghostex visual build`) or use `file://`/`$HOME`/URL-encoded spellings, and `page_state` mapped a resolved (`done`) thread with a report to `almost` forever. `shown_page` now cleans and canonicalizes `source`, checks the thread's full recent transcript replies, `lastReport`, `lastNote`, brief (`task`) and handed read-grant folders against both the HTML path and its sibling `.json` spec in any path spelling, and falls back to matching the thread's specific job folder (including after `coordinator resolve`); `page_state` now renders any resolved (`done`) thread whose page was never shown as `stopped` (with Drop and Restart) rather than `almost` forever.
//! CDXC:Coordinators 2026-12-28 WHY:
//! Two `source = "updating"` rows ("Gx Air prototype: round 1", "Capy against Agent 37, Instabox and Boat") stayed in Inbox > In progress for two days as `[building] by you` after both were replaced or answered under another title: pages without question tags had no `replyToSessionRef`, so Ask for changes targeted the coordinator (`builder == coordinator`); replacing under a new title (`--replaces`), clearing stale `changeRequest` on turn end, answering, withdrawing, or retiring cleared `changeRequest` without settling the `coming_pages` row; and `by_coordinator()` rows were skipped by `shown_page` and `prune_finished_coming_pages` while `page_state` returned `"building"` forever. `note_page_shown_with_replaced` now also matches replaced page titles and disambiguates multi-page threads by path/keyword overlap; every `changeRequest` exit path drops its `updating` row; `prune_finished_coming_pages` self-heals orphaned `updating` rows and already-shown thread pages (preserving 2026-12-10: pages without a source file never settle by position); `page_state` renders closed, crashed, or sleeping-without-report threads as `stopped` while sleeping threads that already reported stay `almost`; and coordinator-held `own` rows idle for 24h leave the user's Inbox and surface in `work_problems_note` for the coordinator instead.
//! SEE-ALSO: server/src/coordinators/panel.rs (rides as `work.beingBuilt`), server/src/visual_pages/publish.rs (`note_page_shown`), server/src/visual_pages/user_actions.rs (`active_change_request_titles_for_coordinator`), packages/gx-chat-core/src/extras/being_built.rs (the Inbox row and list), apps/desktop/src/app/native_chat/being_built.rs and apps/mobile/app/src/chat/native/cards/BeingBuilt.tsx (drawn).

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use super::records::{now_iso, sql_error, SessionKey, ThreadRecord};
use super::remote_threads::RemoteThreadRecord;
use crate::domain::{DomainRepository, DomainStateError};
use crate::session_chat::{SessionChatBlock, SessionChatRole};

/// The longest a page's title and the user's words are kept.
const TITLE_MAX_CHARS: usize = 120;
const ASK_MAX_CHARS: usize = 280;
/// How long a coordinator-owned coming page (`by_coordinator()`) may sit with nothing happening
/// before it leaves the user's Inbox and notifies the coordinator instead.
pub const COORDINATOR_OWN_PAGE_STALE_HOURS: i64 = 24;
/// Short grace window before an open `source = "updating"` row without an active `changeRequest`
/// on disk is pruned as orphaned, so an in-flight `prepare_change_request` cannot race with a
/// panel refresh.
const UPDATING_ORPHAN_GRACE_SECS: i64 = 15;
/// How far back the coordinator's transcript is read for the message a page was asked in, and the
/// longest text kept of it.
const REQUEST_SCAN_MESSAGES: usize = 400;
const REQUEST_MAX_CHARS: usize = 40_000;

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
    /// The user's whole message the page was asked in (`find_request`), as JSON; `None` before it
    /// was looked for, `Some("")` when it was not found.
    pub request: Option<String>,
}

impl ComingPage {
    pub(crate) fn by_coordinator(&self) -> bool {
        self.builder_server_id.is_none() && self.builder == self.coordinator
    }
}

fn parse_asked_at(asked_at: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(asked_at)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

/// When a coordinator-held coming page crosses the 24-hour stale threshold (`None` for thread-owned
/// pages, active `source = "updating"` Ask-for-changes pages, or unparseable timestamps).
pub fn coordinator_page_stale_at(page: &ComingPage) -> Option<DateTime<Utc>> {
    if !page.by_coordinator() || page.source == "updating" {
        return None;
    }
    Some(parse_asked_at(&page.asked_at)? + Duration::hours(COORDINATOR_OWN_PAGE_STALE_HOURS))
}

/// Whether `page` is held by the coordinator itself and has had nothing happen for at least
/// [`COORDINATOR_OWN_PAGE_STALE_HOURS`]. Such rows leave the user's Inbox and are reported to the
/// coordinator instead.
pub fn is_stale_coordinator_page(page: &ComingPage, now: DateTime<Utc>) -> bool {
    coordinator_page_stale_at(page).is_some_and(|at| now >= at)
}

/// Open coordinator-held coming pages for `coordinator` that have been idle for a day or more,
/// after pruning any orphaned `updating` rows. Reported to the coordinator in `work_problems_note`
/// and `item list --check`, never to the user.
pub fn stale_coordinator_pages(
    db: &Connection,
    coordinator: &SessionKey,
    now: DateTime<Utc>,
) -> Vec<ComingPage> {
    let items = super::work::list_work_items(db, coordinator).unwrap_or_default();
    let state_dir = state_dir_from_db(db);
    prune_settled_coming_pages(
        db,
        coordinator,
        open_pages_of(db, coordinator),
        &items,
        state_dir.as_deref(),
        now,
    )
    .into_iter()
    .filter(|page| is_stale_coordinator_page(page, now))
    .collect()
}

/// Resolves the gxserver state directory from a file-backed `state.db` connection (`None` for
/// in-memory databases).
pub(crate) fn state_dir_from_db(db: &Connection) -> Option<PathBuf> {
    let path = db.path().filter(|path| !path.is_empty())?;
    Path::new(path).parent().map(Path::to_path_buf)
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

/// A title clipped to [`TITLE_MAX_CHARS`] and normalized the same way stored coming-page rows are
/// compared (`add_coming_page` clips before storing, so disk page titles over 120 chars must be
/// clipped identically before comparison).
pub(crate) fn normalized_clipped_title(title: &str) -> String {
    normalized(&clip(title, TITLE_MAX_CHARS))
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

/// Whether `prefix` (the text in a brief before an opening quote) explicitly attributes the quote
/// to the user (e.g. `The user: "..."`, `User asked: "..."`, `The user (7 Dec): "..."`, or a list
/// item under `The user:\n1. "..."`). Returns false for unrelated UI labels, page titles, or
/// example snippets like `(e.g. the 'Message to "Fix cargo kache shim"' block)`.
fn quote_attributed_to_user(prefix: &str) -> bool {
    let line_start = prefix.rfind('\n').map_or(0, |nl| nl + 1);
    let same_line = &prefix[line_start..];
    // Ignore quotes nested inside inline code (`...`) or single quotes ('Message to "..."').
    if same_line.bytes().filter(|&b| b == b'`').count() % 2 == 1 {
        return false;
    }
    let before = same_line.trim_end();
    if before.ends_with('\'') {
        return false;
    }
    let lower_before = before.to_lowercase();
    let ends_with_cue = |text: &str| {
        const CUES: &[&str] = &[
            "user:",
            "user said:",
            "user said",
            "user says:",
            "user says",
            "user asked:",
            "user asked",
            "user wrote:",
            "user wrote",
            "user noted:",
            "user requested:",
            "user replied:",
            "user answered:",
            "user wants:",
            "user message:",
            "user quote:",
            "their words:",
            "they said:",
            "they asked:",
            "they wrote:",
            "verbatim:",
        ];
        CUES.iter().any(|cue| {
            text.strip_suffix(cue).is_some_and(|head| {
                head.chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric() && c != '_')
            })
        })
    };
    let sentence_starts_with_user_colon = |text: &str| {
        if !text.ends_with(':') {
            return false;
        }
        let sent_start = text.rfind(['.', '!', '?', '\n']).map_or(0, |at| at + 1);
        let sent = text[sent_start..].trim_start();
        let after = sent
            .strip_prefix("the user")
            .or_else(|| sent.strip_prefix("user"));
        after.is_some_and(|rest| rest.is_empty() || rest.starts_with([':', ',', '(', ' ']))
    };
    if ends_with_cue(&lower_before) || sentence_starts_with_user_colon(&lower_before) {
        return true;
    }
    // List item quote under a `The user:` / `User asked:` heading line (`The user:\n1. "..."`).
    let stripped_list = lower_before.trim_start();
    let is_list_lead = stripped_list == "-"
        || stripped_list == "*"
        || stripped_list
            .strip_suffix(['.', ')'])
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
    if is_list_lead && line_start > 0 {
        for prev in prefix[..line_start.saturating_sub(1)].lines().rev() {
            let trimmed = prev.trim();
            if trimmed.is_empty() {
                break;
            }
            let lower_prev = trimmed.to_lowercase();
            if ends_with_cue(&lower_prev) || sentence_starts_with_user_colon(&lower_prev) {
                return true;
            }
            let looks_like_item = trimmed.starts_with("- ")
                || trimmed.starts_with("* ")
                || trimmed.split_once(['.', ')']).is_some_and(|(num, rest)| {
                    !num.is_empty()
                        && num.bytes().all(|b| b.is_ascii_digit())
                        && rest.starts_with(' ')
                });
            if !looks_like_item {
                break;
            }
        }
    }
    false
}

/// The user's own words in a brief: its first user-attributed quoted passage long enough to be an
/// ask, or empty when the brief has no explicit user quote (avoiding grabbing unrelated UI labels,
/// page titles, or example strings).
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
            let position = offset + start;
            let looks_like_placeholder = quoted.contains('<') && quoted.contains('>');
            if quoted.chars().count() >= 15
                && !quoted.contains('\n')
                && !looks_like_placeholder
                && quote_attributed_to_user(&brief[..position])
            {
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
        request: row.get("request")?,
    })
}

/// What the user's message must contain to be the one `ask` quotes: the longest stretch of the
/// quote between ellipses, as compared (`normalized`), cut to its first 16 words. `None` when the
/// quote is too short to tell one message from another.
fn request_needle(ask: &str) -> Option<String> {
    let longest = ask
        .split(['\u{2026}'])
        .flat_map(|part| part.split("..."))
        .map(normalized)
        .max_by_key(|part| part.len())?;
    let needle = longest.split(' ').take(16).collect::<Vec<_>>().join(" ");
    (needle.chars().count() >= 15).then_some(needle)
}

/// The user's whole message in the coordinator's chat that `ask` quotes, newest first, as
/// `{id, timestamp, blocks}` with only its text and picture blocks (a picture sent as bytes keeps
/// its name only). `None` when no message in the transcript's tail holds the quote.
///
/// CDXC:Coordinators 2026-12-07 DECISION:
/// User, on a Being built row: "let me click on a button to read the full text that i sent here if possible (show it with images i sent pls like we show it in the chat message". The row only had the coordinator's quote of the message (`ask`, often cut short), so the message itself is kept here when the page is added, found by that quote in the coordinator's own transcript, and every client draws it as the chat draws a sent message (gx-chat-core `extras::being_built`).
fn find_request(db: &Connection, coordinator: &SessionKey, ask: &str) -> Option<Value> {
    let needle = request_needle(ask)?;
    let session = DomainRepository::new(db, "")
        .get_session(&coordinator.0, &coordinator.1)
        .ok()??;
    let messages = crate::notification_feed::body::tail_messages_within_local(
        &session,
        REQUEST_SCAN_MESSAGES,
    )?;
    messages
        .iter()
        .rev()
        .filter(|message| message.role == SessionChatRole::User && !message.queued)
        .find_map(|message| {
            let mut left = REQUEST_MAX_CHARS;
            let blocks: Vec<Value> = message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    SessionChatBlock::Text { text } => {
                        let kept: String = text.chars().take(left).collect();
                        left = left.saturating_sub(kept.chars().count());
                        Some(json!({ "type": "text", "text": kept }))
                    }
                    SessionChatBlock::ImageRef { path, url, alt } => {
                        let url = url
                            .as_deref()
                            .filter(|url| !url.trim_start().to_lowercase().starts_with("data:"));
                        Some(json!({ "type": "image-ref", "path": path, "url": url, "alt": alt }))
                    }
                    _ => None,
                })
                .collect();
            let words: String = blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join(" ");
            normalized(&words).contains(&needle).then(|| {
                json!({
                    "id": message.id,
                    "timestamp": message.timestamp,
                    "blocks": blocks,
                })
            })
        })
}

/// True the first time page `id` is asked about in this gxserver's life.
fn request_looked_up_now(id: i64) -> bool {
    static LOOKED: std::sync::Mutex<std::collections::BTreeSet<i64>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    LOOKED
        .lock()
        .map(|mut looked| looked.insert(id))
        .unwrap_or(false)
}

/// Keeps page `id`'s request (`find_request`), or '' when there is none, so it is looked for once.
fn store_request(db: &Connection, id: i64, coordinator: &SessionKey, ask: &str) -> Option<String> {
    let request = find_request(db, coordinator, ask)
        .map(|request| request.to_string())
        .unwrap_or_default();
    db.execute(
        "UPDATE coordinator_coming_pages SET request = ?2 WHERE id = ?1",
        params![id, request],
    )
    .ok()?;
    Some(request)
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
    for mut page in pages.unwrap_or_default() {
        // A page added before requests were kept is looked up once, even when the row cannot be
        // written.
        if page.request.is_none() && request_looked_up_now(page.id) {
            page.request = store_request(db, page.id, &page.coordinator, &page.ask);
        }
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

/// Moves every open (`shownAt IS NULL AND droppedAt IS NULL`) coming Live page from `source` to
/// `dest` (updating builder ownership when the old coordinator itself was the builder). Call this
/// before `transfer_items` drops source's work items so `prune_finished_coming_pages` does not
/// delete pending pages along the way.
pub fn transfer_open_coming_pages(
    db: &Connection,
    source: &SessionKey,
    dest: &SessionKey,
    dry_run: bool,
) -> Result<Vec<Value>, DomainStateError> {
    let mut by_coord = list_open_coming_pages(db);
    let source_pages = by_coord.remove(source).unwrap_or_default();
    if source_pages.is_empty() {
        return Ok(Vec::new());
    }
    let dest_pages = by_coord.remove(dest).unwrap_or_default();
    let mut moved = Vec::new();
    for page in source_pages {
        let dup = dest_pages.iter().any(|existing| {
            existing
                .title
                .trim()
                .eq_ignore_ascii_case(page.title.trim())
                && existing.builder_server_id == page.builder_server_id
                && existing.builder == page.builder
        });
        if dup {
            continue;
        }
        let own_builder = page.builder_server_id.is_none() && page.builder == *source;
        if !dry_run {
            if own_builder {
                db.execute(
                    "UPDATE coordinator_coming_pages \
                     SET coordinatorProjectId = ?1, coordinatorSessionId = ?2, \
                         builderProjectId = ?1, builderSessionId = ?2 \
                     WHERE id = ?3",
                    params![dest.0, dest.1, page.id],
                )
                .map_err(sql_error)?;
            } else {
                db.execute(
                    "UPDATE coordinator_coming_pages \
                     SET coordinatorProjectId = ?1, coordinatorSessionId = ?2 \
                     WHERE id = ?3",
                    params![dest.0, dest.1, page.id],
                )
                .map_err(sql_error)?;
            }
        }
        moved.push(json!({
            "id": page.id,
            "title": page.title,
            "ask": page.ask,
            "source": page.source,
            "builderSessionId": if own_builder { dest.1.clone() } else { page.builder.1.clone() },
            "askedAt": page.asked_at,
        }));
    }
    Ok(moved)
}

/// First unshown `Being built` Live page title owned by local `thread`, when one is still pending.
pub fn unshown_page_title_for_thread(
    db: &Connection,
    coordinator: &SessionKey,
    thread: &SessionKey,
) -> Option<String> {
    open_pages_of(db, coordinator)
        .into_iter()
        .find(|p| p.builder_server_id.is_none() && p.builder == *thread)
        .map(|p| p.title)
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
            "A page on In progress needs a title.",
        ));
    }
    let ask = clip(ask, ASK_MAX_CHARS);
    let same = open_pages_of(db, coordinator)
        .into_iter()
        .find(|page| normalized(&page.title) == normalized(&title));
    if let Some(page) = same {
        db.execute(
            "UPDATE coordinator_coming_pages SET builderServerId = ?2, builderProjectId = ?3, builderSessionId = ?4, ask = CASE WHEN ?5 = '' THEN ask ELSE ?5 END, source = ?6, askedAt = ?7 WHERE id = ?1",
            params![page.id, builder_server_id, builder.0, builder.1, ask, source, now_iso()],
        )
        .map_err(sql_error)?;
        if !ask.is_empty() {
            store_request(db, page.id, coordinator, &ask);
        }
        super::panel::mark_coordinator_panels_dirty();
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
    let id = db.last_insert_rowid();
    store_request(db, id, coordinator, &ask);
    super::panel::mark_coordinator_panels_dirty();
    Ok(id)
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
    if changed > 0 {
        super::panel::mark_coordinator_panels_dirty();
    }
    Ok(changed > 0)
}

/// A change asked for on a Live page never reached its agent: the page is not being updated.
pub fn drop_page_update(db: &Connection, coordinator: &SessionKey, title: &str) {
    let title = normalized(&clip(title, TITLE_MAX_CHARS));
    for page in open_pages_of(db, coordinator) {
        if page.source == "updating" && normalized(&page.title) == title {
            let _ = drop_coming_page(db, coordinator, page.id);
        }
    }
}

/// Lexically cleans `.` and `..` components from `path` without touching the filesystem.
pub(crate) fn clean_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => out.push(component),
            },
            other => out.push(other),
        }
    }
    out
}

/// Percent-decodes `%XX` sequences in `text` (UTF-8 safe; malformed escapes are kept verbatim).
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let mut decoded = Vec::new();
            let start = i;
            while i + 2 < bytes.len() && bytes[i] == b'%' {
                let Some(hi) = (bytes[i + 1] as char).to_digit(16) else {
                    break;
                };
                let Some(lo) = (bytes[i + 2] as char).to_digit(16) else {
                    break;
                };
                decoded.push(((hi << 4) | lo) as u8);
                i += 3;
            }
            if !decoded.is_empty() {
                match std::str::from_utf8(&decoded) {
                    Ok(valid) => out.push_str(valid),
                    Err(_) => out.push_str(&text[start..i]),
                }
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap_or_default();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Strips a leading `file://` (or `file://localhost`) prefix from a path string.
fn strip_file_url_prefix(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("file://localhost/") {
        let tail = &raw[raw.len() - rest.len()..];
        return format!("/{tail}");
    }
    if lower.starts_with("file://") {
        let tail = &raw[7..];
        // `file:///C:/...` -> `C:/...`
        let trimmed = tail.trim_start_matches('/');
        if trimmed.len() >= 2
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
        {
            return trimmed.to_string();
        }
        if tail.starts_with("~/") {
            return tail.to_string();
        }
        if tail.starts_with('/') {
            return format!("/{}", tail.trim_start_matches('/'));
        }
        return tail.to_string();
    }
    raw.to_string()
}

/// Normalizes a `sourcePath` or `remoteSourcePath` sent to `/api/publishVisualPage`: strips
/// `file://`, percent-decodes, expands `~/` or `$HOME/`, and lexically cleans `.`/`..`.
pub(crate) fn normalize_source_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let decoded = percent_decode(&strip_file_url_prefix(trimmed));
    let expanded = if let Some(rest) = decoded
        .strip_prefix("$HOME/")
        .or_else(|| decoded.strip_prefix("${HOME}/"))
    {
        crate::resume_lookup::home_dir().join(rest)
    } else {
        crate::resume_lookup::expand_home(&decoded)
    };
    clean_path(&expanded)
}

/// Forward-slash path with repeated slashes collapsed, for consistent text comparison.
fn slash_string(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    collapse_slashes(&raw)
}

fn collapse_slashes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_slash = false;
    for ch in text.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push('/');
            }
            prev_slash = true;
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    out
}

/// Prepares report/brief/note text so paths written with `file://`, `///`, `\\`, `%20`, `$HOME`,
/// `./`, or `..` match canonical forward-slash spellings.
fn normalize_text_for_path_search(text: &str) -> String {
    let mut s = percent_decode(&text.replace('\\', "/"));
    // Strip `file://localhost/` and `file://` case-insensitively without changing path casing.
    let mut stripped = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while !rest.is_empty() {
        let lower = rest.to_ascii_lowercase();
        if let Some(pos) = lower.find("file://") {
            stripped.push_str(&rest[..pos]);
            let after = &rest[pos + 7..];
            if after
                .as_bytes()
                .get(..10)
                .is_some_and(|head| head.eq_ignore_ascii_case(b"localhost/"))
            {
                stripped.push('/');
                rest = &after[10..];
            } else {
                rest = after;
            }
        } else {
            stripped.push_str(rest);
            break;
        }
    }
    s = collapse_slashes(&stripped)
        .replace("${HOME}/", "~/")
        .replace("$HOME/", "~/");
    while s.contains("/./") {
        s = s.replace("/./", "/");
    }
    if s.contains("/../") {
        let mut extras = Vec::new();
        for token in s.split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '`' | '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';'
                )
        }) {
            if token.contains("/../") {
                extras.push(slash_string(&clean_path(Path::new(token))));
            }
        }
        if !extras.is_empty() {
            s.push(' ');
            s.push_str(&extras.join(" "));
        }
    }
    s
}

fn push_unique(list: &mut Vec<String>, value: String) {
    if !value.is_empty() && !list.contains(&value) {
        list.push(value);
    }
}

/// `path` as a report or brief may write it: cleaned and canonicalized, whole and under `~`.
fn path_spellings(path: &Path) -> Vec<String> {
    let mut variants = vec![clean_path(path)];
    if let Ok(canon) = std::fs::canonicalize(path) {
        if !variants.contains(&canon) {
            variants.push(canon);
        }
    }
    let home = clean_path(&crate::resume_lookup::home_dir());
    let mut homes = vec![home.clone()];
    if let Ok(canon_home) = std::fs::canonicalize(&home) {
        if !homes.contains(&canon_home) {
            homes.push(canon_home);
        }
    }
    let mut spellings = Vec::new();
    for variant in &variants {
        push_unique(&mut spellings, slash_string(variant));
        for home_variant in &homes {
            if let Ok(rest) = variant.strip_prefix(home_variant) {
                let tail = slash_string(rest);
                let tail = tail.trim_start_matches('/');
                if !tail.is_empty() {
                    push_unique(&mut spellings, format!("~/{tail}"));
                }
            }
        }
    }
    spellings
}

/// Spellings of `source` itself and, for an HTML page, the `page.json` spec it was built from
/// (`ghostex visual build` defaults `<spec>.json` -> `<spec>.html`, or `page.json --out <name>`).
fn file_and_spec_spellings(source: &Path) -> Vec<String> {
    let mut spellings = path_spellings(source);
    let is_html = source
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"));
    if is_html {
        let same_stem_json = source.with_extension("json");
        for spelling in path_spellings(&same_stem_json) {
            push_unique(&mut spellings, spelling);
        }
        if let Some(dir) = source.parent() {
            let page_json = dir.join("page.json");
            if page_json != same_stem_json && page_json.is_file() {
                for spelling in path_spellings(&page_json) {
                    push_unique(&mut spellings, spelling);
                }
            }
        }
    }
    spellings
}

fn is_path_start_boundary(prefix: &str, needle: &str) -> bool {
    let Some(prev) = prefix.chars().next_back() else {
        return true;
    };
    if needle.starts_with("~/") {
        !(prev.is_alphanumeric() || matches!(prev, '_' | '-' | '/'))
    } else if needle.starts_with('/') {
        !(prev.is_alphanumeric() || matches!(prev, '_' | '-' | '.' | '~'))
    } else {
        !(prev.is_alphanumeric() || matches!(prev, '_' | '-'))
    }
}

fn is_path_end_boundary(rest: &str, is_dir: bool) -> bool {
    let mut chars = rest.chars();
    match chars.next() {
        None => true,
        Some('/') if is_dir => true,
        Some('.') => !chars
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_'),
        Some(c) => !(c.is_alphanumeric() || matches!(c, '_' | '-')),
    }
}

fn is_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
}

/// Whether `normalized_haystack` (from [`normalize_text_for_path_search`]) names `needle` at
/// path boundaries (so `page.html` does not match `page.html.bak`, and `/a/foo` does not match
/// `/a/foobar`).
fn contains_path(normalized_haystack: &str, needle: &str, is_dir: bool) -> bool {
    if needle.is_empty() {
        return false;
    }
    let case_insensitive = is_windows_drive_path(needle);
    let hay_cmp;
    let needle_cmp;
    let (hay, pat) = if case_insensitive {
        hay_cmp = normalized_haystack.to_ascii_lowercase();
        needle_cmp = needle.to_ascii_lowercase();
        (hay_cmp.as_str(), needle_cmp.as_str())
    } else {
        (normalized_haystack, needle)
    };
    let mut from = 0;
    while let Some(found) = hay[from..].find(pat) {
        let start = from + found;
        let end = start + pat.len();
        if is_path_start_boundary(&hay[..start], pat) && is_path_end_boundary(&hay[end..], is_dir) {
            return true;
        }
        let step = hay[start..].chars().next().map_or(1, char::len_utf8);
        from = start + step;
    }
    false
}

/// Whether `dir` is a job-specific folder rather than a broad shared root (`/`, `$HOME`, `/tmp`,
/// `agent-work`, `agent-work/<project>`, or the thread's whole project root).
fn is_specific_folder(dir: &Path, project_root: Option<&Path>) -> bool {
    let cleaned = clean_path(dir);
    let normal_count = cleaned
        .components()
        .filter(|component| matches!(component, Component::Normal(_)))
        .count();
    if normal_count < 2 {
        return false;
    }
    let mut dir_variants = vec![cleaned.clone()];
    if let Ok(canon) = std::fs::canonicalize(&cleaned) {
        if !dir_variants.contains(&canon) {
            dir_variants.push(canon);
        }
    }
    let same_as = |other: &Path| {
        let other_clean = clean_path(other);
        let other_canon = std::fs::canonicalize(&other_clean).ok();
        dir_variants.iter().any(|candidate| {
            *candidate == other_clean
                || other_canon.as_ref().is_some_and(|canon| candidate == canon)
        })
    };
    let home = crate::resume_lookup::home_dir();
    if same_as(&home) {
        return false;
    }
    for tmp in [
        std::env::temp_dir(),
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
    ] {
        if same_as(&tmp) {
            return false;
        }
    }
    let mut agent_work_roots = Vec::new();
    if home.is_absolute() {
        agent_work_roots.push(home.join(".local/share/agent-work"));
    }
    if let Some(data) = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|data| data.is_absolute())
    {
        agent_work_roots.push(data.join("agent-work"));
    }
    for root in &agent_work_roots {
        if same_as(root) {
            return false;
        }
        if dir_variants.iter().any(|candidate| {
            candidate.parent().is_some_and(|parent| {
                parent == clean_path(root)
                    || std::fs::canonicalize(root)
                        .ok()
                        .is_some_and(|canon| parent == canon)
            })
        }) {
            return false;
        }
    }
    if let Some(project) = project_root {
        if same_as(project) {
            return false;
        }
    }
    true
}

/// Everything known about a thread that helps match a shown page to its Being built entry.
struct ThreadMatchContext {
    /// Normalized texts from the thread's full recent transcript replies, `lastReport`, and
    /// `lastNote`.
    reports: Vec<String>,
    /// Normalized text from the thread's brief (`task`).
    task: Option<String>,
    /// Folder read grants handed to this thread (e.g. from `--body-file <folder>/brief.md`).
    grant_folders: Vec<PathBuf>,
    project_root: Option<PathBuf>,
    resolved: bool,
    reported_since: bool,
}

impl ThreadMatchContext {
    fn load(db: &Connection, page: &ComingPage) -> Self {
        let mut reports = Vec::new();
        let mut task = None;
        let mut grant_folders = Vec::new();
        let mut project_root = None;
        let mut resolved = false;
        let mut reported_at: Option<String> = None;
        match &page.builder_server_id {
            Some(server_id) => {
                if let Ok(Some((last_report, brief, res, rep))) = db
                    .query_row(
                        "SELECT lastReport, task, resolvedAt, reportedAt FROM coordinator_remote_threads WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
                        params![server_id, page.builder.0, page.builder.1],
                        |row| {
                            Ok((
                                row.get::<_, Option<String>>(0)?,
                                row.get::<_, Option<String>>(1)?,
                                row.get::<_, Option<String>>(2)?,
                                row.get::<_, Option<String>>(3)?,
                            ))
                        },
                    )
                    .optional()
                {
                    if let Some(report) = last_report.filter(|s| !s.trim().is_empty()) {
                        reports.push(normalize_text_for_path_search(&report));
                    }
                    task = brief
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| normalize_text_for_path_search(&s));
                    resolved = res.is_some();
                    reported_at = rep;
                }
            }
            None => {
                if let Ok(Some((last_report, last_note, brief, res, rep))) = db
                    .query_row(
                        "SELECT lastReport, lastNote, task, resolvedAt, reportedAt FROM coordinator_threads WHERE projectId = ?1 AND sessionId = ?2",
                        params![page.builder.0, page.builder.1],
                        |row| {
                            Ok((
                                row.get::<_, Option<String>>(0)?,
                                row.get::<_, Option<String>>(1)?,
                                row.get::<_, Option<String>>(2)?,
                                row.get::<_, Option<String>>(3)?,
                                row.get::<_, Option<String>>(4)?,
                            ))
                        },
                    )
                    .optional()
                {
                    if let Some(report) = last_report.filter(|s| !s.trim().is_empty()) {
                        reports.push(normalize_text_for_path_search(&report));
                    }
                    if let Some(note) = last_note.filter(|s| !s.trim().is_empty()) {
                        reports.push(normalize_text_for_path_search(&note));
                    }
                    task = brief
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| normalize_text_for_path_search(&s));
                    resolved = res.is_some();
                    reported_at = rep;
                }
                // `lastReport` is truncated to 600 chars (`COORDINATOR_THREAD_REPORT_EXCERPT_MAX_CHARS`),
                // so also read the thread's full recent assistant replies from its transcript.
                let repository = DomainRepository::new(db, "");
                if let Ok(Some(session)) = repository.get_session(&page.builder.0, &page.builder.1)
                {
                    if let Some(full) =
                        crate::notification_feed::body::recent_assistant_messages_text_local(
                            &session, 5,
                        )
                    {
                        reports.push(normalize_text_for_path_search(&full));
                    }
                }
                if let Ok(Some(project)) = repository.get_project(&page.builder.0) {
                    project_root = project
                        .get("path")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|path| !path.is_empty())
                        .map(PathBuf::from);
                }
                grant_folders = super::read_grants(db, &page.builder.0, &page.builder.1)
                    .into_iter()
                    .filter(|grant| grant.folder)
                    .map(|grant| grant.path)
                    .collect();
            }
        }
        let reported_since = reported_at
            .as_deref()
            .is_some_and(|at| at > page.asked_at.as_str());
        Self {
            reports,
            task,
            grant_folders,
            project_root,
            resolved,
            reported_since,
        }
    }

    fn reports_mention_any(&self, needles: &[String], is_dir: bool) -> bool {
        self.reports.iter().any(|text| {
            needles
                .iter()
                .any(|needle| contains_path(text, needle, is_dir))
        })
    }

    fn task_mentions_any(&self, needles: &[String], is_dir: bool) -> bool {
        self.task.as_deref().is_some_and(|text| {
            needles
                .iter()
                .any(|needle| contains_path(text, needle, is_dir))
        })
    }

    fn owns_folder(&self, source_dir: &Path, dir_needles: &[String]) -> bool {
        if !is_specific_folder(source_dir, self.project_root.as_deref()) {
            return false;
        }
        let mut source_dirs = vec![clean_path(source_dir)];
        if let Ok(canon) = std::fs::canonicalize(source_dir) {
            if !source_dirs.contains(&canon) {
                source_dirs.push(canon);
            }
        }
        let grant_matches = self.grant_folders.iter().any(|grant| {
            if !is_specific_folder(grant, self.project_root.as_deref()) {
                return false;
            }
            let grant_clean = clean_path(grant);
            let grant_canon = std::fs::canonicalize(&grant_clean).ok();
            source_dirs.iter().any(|dir| {
                dir.starts_with(&grant_clean)
                    || grant_canon
                        .as_ref()
                        .is_some_and(|canon| dir.starts_with(canon))
            })
        });
        grant_matches
            || self.reports_mention_any(dir_needles, true)
            || self.task_mentions_any(dir_needles, true)
    }
}

/// Distinguishing keywords in a page title, ask, or source path (>= 3 chars, ignoring common
/// filler words), used to pick the right page when one thread promised several.
fn match_keywords(text: &str) -> HashSet<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "with", "from", "that", "this", "into", "your", "our", "all", "are",
        "was", "were", "have", "has", "will", "about", "more", "most", "how", "what", "when",
        "where", "why", "which", "who", "live", "page", "pages", "html", "htm", "json", "index",
        "round", "draft", "new", "update", "updated", "updating", "report", "preview", "final",
        "tmp", "var", "data", "home", "local", "share", "agent", "work",
    ];
    normalized(text)
        .split_whitespace()
        .filter(|word| word.chars().count() >= 3 && !STOP.contains(word))
        .map(str::to_string)
        .collect()
}

/// Meaningful path words from `source`: file stem and immediate parent folder name.
fn source_hint_text(source: Option<&Path>) -> String {
    let Some(source) = source else {
        return String::new();
    };
    let mut parts = Vec::new();
    if let Some(stem) = source.file_stem().and_then(|s| s.to_str()) {
        parts.push(stem.to_string());
    }
    if let Some(parent) = source
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
    {
        parts.push(parent.to_string());
    }
    parts.join(" ")
}

/// Picks the best matching coming page among `candidates` for a page published with `title` and
/// optional `source` file:
/// 1. Exact path/spec spelling mentioned in a unique candidate's `ask` or `request`.
/// 2. Highest keyword overlap between `(title + source stem/folder)` and `(page.title + page.ask)`
///    when one candidate beats the rest (title matches weighted 2x over ask matches).
/// 3. Falls back to `candidates.first()` when `allow_oldest_fallback` is true.
fn pick_best_matching_page<'a>(
    candidates: &[&'a ComingPage],
    title: &str,
    source: Option<&Path>,
    allow_oldest_fallback: bool,
) -> Option<&'a ComingPage> {
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        return Some(candidates[0]);
    }
    if let Some(source) = source {
        let needles = file_and_spec_spellings(source);
        let path_hits: Vec<&ComingPage> = candidates
            .iter()
            .copied()
            .filter(|page| {
                let mut hay = normalize_text_for_path_search(&page.ask);
                if let Some(req) = page.request.as_deref().filter(|s| !s.is_empty()) {
                    hay.push(' ');
                    hay.push_str(&normalize_text_for_path_search(req));
                }
                needles
                    .iter()
                    .any(|needle| contains_path(&hay, needle, false))
            })
            .collect();
        if path_hits.len() == 1 {
            return Some(path_hits[0]);
        }
    }
    let query_words = match_keywords(&format!("{title} {}", source_hint_text(source)));
    if !query_words.is_empty() {
        let mut best_score = 0usize;
        let mut best: Option<&ComingPage> = None;
        let mut tied = false;
        for &page in candidates {
            let title_words = match_keywords(&page.title);
            let ask_words = match_keywords(&page.ask);
            let score = query_words.intersection(&title_words).count() * 2
                + query_words.intersection(&ask_words).count();
            if score > best_score {
                best_score = score;
                best = Some(page);
                tied = false;
            } else if score > 0 && score == best_score {
                tied = true;
            }
        }
        if best_score > 0 && !tied {
            return best;
        }
    }
    if allow_oldest_fallback {
        candidates.first().copied()
    } else {
        None
    }
}

/// Which page on the list a page just shown by `publisher` is: one its own thread makes (a thread
/// showing its page), or, shown by the coordinator, the one of the same title (or a replaced
/// page's title), else the one whose thread's report, transcript, brief or handed folder names the
/// file, its `page.json` spec, or its job folder.
fn shown_page(
    db: &Connection,
    publisher: &SessionKey,
    title: &str,
    source: Option<&Path>,
    replaced_titles: &[String],
) -> Option<i64> {
    let norm_title = normalized_clipped_title(title);
    let norm_replaced: Vec<String> = replaced_titles
        .iter()
        .map(|t| normalized_clipped_title(t))
        .filter(|t| !t.is_empty())
        .collect();
    let all = list_open_coming_pages(db);
    let pages: Vec<&ComingPage> = all.values().flatten().collect();
    // A thread showing a page shows its own page: the one of that title, or of a replaced page's
    // title, else (only when the thread published a file itself) the best-matching one of its own
    // promised pages.
    //
    // CDXC:Coordinators 2026-12-10 DECISION:
    // User (W261 Q1219 "Only the real page clears coming"): a page counts as the one the user asked
    // for only when its title matches or the thread names it. A page Ghostex built by itself from a
    // thread's mid-work reply ("Machine") settled the requested "Fresh install on the 2nd MacBook:
    // every step" page, so a page with no source file never takes a thread's page by position.
    let own: Vec<&ComingPage> = pages
        .iter()
        .copied()
        .filter(|page| {
            !page.by_coordinator() && page.builder_server_id.is_none() && page.builder == *publisher
        })
        .collect();
    if let Some(page) = own
        .iter()
        .copied()
        .find(|page| normalized(&page.title) == norm_title)
        .or_else(|| {
            own.iter()
                .copied()
                .find(|page| norm_replaced.iter().any(|r| normalized(&page.title) == *r))
        })
        .or_else(|| source.and_then(|_| pick_best_matching_page(&own, title, source, true)))
    {
        return Some(page.id);
    }
    let of_coordinator: Vec<&ComingPage> = pages
        .iter()
        .copied()
        .filter(|page| page.coordinator == *publisher)
        .collect();
    if let Some(page) = of_coordinator
        .iter()
        .copied()
        .find(|page| normalized(&page.title) == norm_title)
    {
        return Some(page.id);
    }
    if !norm_replaced.is_empty() {
        // Prefer an open `source == "updating"` row matching a replaced page's title, then any
        // open row of this coordinator matching a replaced title (e.g. a replacement published
        // under a different title via `--replaces`).
        if let Some(page) = of_coordinator
            .iter()
            .copied()
            .find(|page| {
                page.source == "updating"
                    && norm_replaced.iter().any(|r| normalized(&page.title) == *r)
            })
            .or_else(|| {
                of_coordinator
                    .iter()
                    .copied()
                    .find(|page| norm_replaced.iter().any(|r| normalized(&page.title) == *r))
            })
        {
            return Some(page.id);
        }
    }
    let source = source?;
    let file_needles = file_and_spec_spellings(source);
    let candidates: Vec<(&ComingPage, ThreadMatchContext)> = of_coordinator
        .iter()
        .copied()
        .filter(|page| !page.by_coordinator())
        .map(|page| (page, ThreadMatchContext::load(db, page)))
        .collect();
    // 1. Exact file or sibling `page.json` named in the thread's report, transcript or note.
    let report_hits: Vec<&ComingPage> = candidates
        .iter()
        .filter(|(_, ctx)| ctx.reports_mention_any(&file_needles, false))
        .map(|(page, _)| *page)
        .collect();
    if let Some(page) = pick_best_matching_page(&report_hits, title, Some(source), true) {
        return Some(page.id);
    }
    // 2. Exact file or sibling `page.json` named in the thread's brief.
    let task_hits: Vec<&ComingPage> = candidates
        .iter()
        .filter(|(_, ctx)| ctx.task_mentions_any(&file_needles, false))
        .map(|(page, _)| *page)
        .collect();
    if let Some(page) = pick_best_matching_page(&task_hits, title, Some(source), true) {
        return Some(page.id);
    }
    // 3. Safety net: any page shown from the thread's specific job folder (disambiguated by
    // keyword/path overlap when one thread promised several pages, else preferring a thread that
    // already reported and one the coordinator resolved after its report).
    let source_dir = source.parent()?;
    let dir_needles = path_spellings(source_dir);
    let folder_matches: Vec<(&ComingPage, &ThreadMatchContext)> = candidates
        .iter()
        .filter(|(_, ctx)| ctx.owns_folder(source_dir, &dir_needles))
        .map(|(page, ctx)| (*page, ctx))
        .collect();
    if folder_matches.len() > 1 {
        let folder_pages: Vec<&ComingPage> = folder_matches.iter().map(|(p, _)| *p).collect();
        if let Some(best) = pick_best_matching_page(&folder_pages, title, Some(source), false) {
            return Some(best.id);
        }
    }
    folder_matches
        .iter()
        .find(|(_, ctx)| ctx.resolved && ctx.reported_since)
        .or_else(|| folder_matches.iter().find(|(_, ctx)| ctx.reported_since))
        .or_else(|| folder_matches.first())
        .map(|(page, _)| page.id)
}

/// A page was just shown (`ghostex show`, a thread's page shown again in its coordinator's chat):
/// it leaves In progress, and the coordinator's next panel refresh shows that. `publisher` is the
/// session that showed it. Returns `true` when an open coming page was marked shown.
pub fn note_page_shown(
    db: &Connection,
    publisher: &SessionKey,
    title: &str,
    source: Option<&std::path::Path>,
    page_id: &str,
) -> bool {
    note_page_shown_with_replaced(db, publisher, title, source, page_id, &[])
}

/// Like [`note_page_shown`], also matching open coming pages whose title matches one of the
/// pages replaced (`--replaces` or same-file republish) by `page_id`.
pub fn note_page_shown_with_replaced(
    db: &Connection,
    publisher: &SessionKey,
    title: &str,
    source: Option<&std::path::Path>,
    page_id: &str,
    replaced_titles: &[String],
) -> bool {
    if let Some(id) = shown_page(db, publisher, title, source, replaced_titles) {
        let changed = db
            .execute(
                "UPDATE coordinator_coming_pages SET shownAt = ?2, shownPageId = ?3 WHERE id = ?1 AND shownAt IS NULL",
                params![id, now_iso(), page_id],
            )
            .is_ok_and(|changed| changed > 0);
        if changed {
            super::panel::mark_coordinator_panels_dirty();
        }
        return changed;
    }
    false
}

/// Marks any open `source = "updating"` coming page on `coordinator` whose title matches one of
/// `replaced_titles` as shown by `page_id`, even when `note_page_shown` already settled a
/// separate worker-owned row.
pub fn settle_replaced_coming_pages(
    db: &Connection,
    coordinator: &SessionKey,
    replaced_titles: &[String],
    page_id: &str,
) -> bool {
    let norm_replaced: Vec<String> = replaced_titles
        .iter()
        .map(|t| normalized_clipped_title(t))
        .filter(|t| !t.is_empty())
        .collect();
    if norm_replaced.is_empty() {
        return false;
    }
    let now = now_iso();
    let mut settled = false;
    for page in open_pages_of(db, coordinator) {
        if page.source == "updating"
            && norm_replaced
                .iter()
                .any(|title| normalized_clipped_title(&page.title) == *title)
            && db
                .execute(
                    "UPDATE coordinator_coming_pages SET shownAt = ?2, shownPageId = ?3 WHERE id = ?1 AND shownAt IS NULL AND droppedAt IS NULL",
                    params![page.id, now, page_id],
                )
                .is_ok_and(|changed| changed > 0)
        {
            settled = true;
        }
    }
    if settled {
        super::panel::mark_coordinator_panels_dirty();
    }
    settled
}

/// Settles open coming pages owned by any thread in `threads` when their work item finishes or is
/// dropped, so a completed item never lingers as `Stopped` with Restart / Drop buttons.
pub fn settle_coming_pages_for_threads(
    db: &Connection,
    coordinator: &SessionKey,
    threads: &[super::work::WorkThread],
) {
    if threads.is_empty() {
        return;
    }
    let now = now_iso();
    let mut changed_any = false;
    for thread in threads {
        if thread.project_id.is_empty() || thread.session_id.is_empty() {
            continue;
        }
        let server_id = (!thread.server_id.trim().is_empty()).then_some(thread.server_id.as_str());
        if db
            .execute(
                "UPDATE coordinator_coming_pages SET droppedAt = ?6
                 WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2
                   AND builderServerId IS ?3 AND builderProjectId = ?4 AND builderSessionId = ?5
                   AND shownAt IS NULL AND droppedAt IS NULL",
                params![
                    coordinator.0,
                    coordinator.1,
                    server_id,
                    thread.project_id,
                    thread.session_id,
                    now,
                ],
            )
            .is_ok_and(|changed| changed > 0)
        {
            changed_any = true;
        }
    }
    if changed_any {
        super::panel::mark_coordinator_panels_dirty();
    }
}

/// Page IDs already credited to a coming page on `coordinator`, so one published page can never
/// close two distinct coming pages promised by the same thread.
fn consumed_shown_page_ids(db: &Connection, coordinator: &SessionKey) -> HashSet<String> {
    db.prepare_cached(
        "SELECT shownPageId FROM coordinator_coming_pages \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
           AND shownPageId IS NOT NULL AND shownPageId != ''",
    )
    .and_then(|mut stmt| {
        stmt.query_map(params![coordinator.0, coordinator.1], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<HashSet<_>>>()
    })
    .unwrap_or_default()
}

/// Drops and filters out any open coming page that is already over:
/// 1. An orphaned `source = "updating"` row whose page no longer has an active `changeRequest`
///    (self-heals rows stuck before the update and any missed exit path).
/// 2. A thread-owned row whose builder thread belongs to a work item that finished or was dropped
///    since the page was asked for (and has no open active work item).
/// 3. A thread-owned row whose builder thread already published a non-withdrawn page to this
///    coordinator after `askedAt` (each published page settles at most one matching row so a
///    thread with two promised pages keeps the second until its own page arrives).
pub fn prune_finished_coming_pages(
    db: &Connection,
    coordinator: &SessionKey,
    pages: Vec<ComingPage>,
    items: &[super::work::WorkItem],
) -> Vec<ComingPage> {
    let state_dir = state_dir_from_db(db);
    prune_settled_coming_pages(
        db,
        coordinator,
        pages,
        items,
        state_dir.as_deref(),
        Utc::now(),
    )
}

pub(crate) fn prune_settled_coming_pages(
    db: &Connection,
    coordinator: &SessionKey,
    pages: Vec<ComingPage>,
    items: &[super::work::WorkItem],
    state_dir: Option<&Path>,
    now: DateTime<Utc>,
) -> Vec<ComingPage> {
    if pages.is_empty() {
        return pages;
    }
    let matches_page = |thread: &super::work::WorkThread, page: &ComingPage| {
        let server_matches = match page.builder_server_id.as_deref() {
            Some(server) => thread.server_id == server,
            None => thread.server_id.is_empty(),
        };
        server_matches && thread.project_id == page.builder.0 && thread.session_id == page.builder.1
    };
    let active_updating_titles: Option<HashSet<String>> = if pages
        .iter()
        .any(|page| page.source == "updating")
    {
        state_dir.and_then(|dir| {
            crate::visual_pages::active_change_request_titles_for_coordinator(dir, db, coordinator)
        })
    } else {
        None
    };
    let mut kept = Vec::with_capacity(pages.len());
    let now_str = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut changed_any = false;
    for page in pages {
        if page.source == "updating" {
            if let Some(active_titles) = &active_updating_titles {
                let past_grace = parse_asked_at(&page.asked_at).is_some_and(|at| {
                    now.signed_duration_since(at) >= Duration::seconds(UPDATING_ORPHAN_GRACE_SECS)
                });
                if past_grace && !active_titles.contains(&normalized_clipped_title(&page.title)) {
                    let _ = db.execute(
                        "UPDATE coordinator_coming_pages SET droppedAt = ?4
                         WHERE id = ?1 AND coordinatorProjectId = ?2 AND coordinatorSessionId = ?3
                           AND shownAt IS NULL AND droppedAt IS NULL",
                        params![page.id, coordinator.0, coordinator.1, now_str],
                    );
                    changed_any = true;
                    continue;
                }
            }
        }
        if page.by_coordinator() {
            kept.push(page);
            continue;
        }
        let mut has_open_item = false;
        let mut ended_since = false;
        for item in items {
            if !item.threads.iter().any(|t| matches_page(t, &page)) {
                continue;
            }
            let ended_at = item.finished_at.as_deref().or(item.dropped_at.as_deref());
            match ended_at {
                None => has_open_item = true,
                Some(at) if at >= page.asked_at.as_str() => ended_since = true,
                Some(_) => {}
            }
        }
        if ended_since && !has_open_item {
            let _ = db.execute(
                "UPDATE coordinator_coming_pages SET droppedAt = ?4
                 WHERE id = ?1 AND coordinatorProjectId = ?2 AND coordinatorSessionId = ?3
                   AND shownAt IS NULL AND droppedAt IS NULL",
                params![page.id, coordinator.0, coordinator.1, now_str],
            );
            changed_any = true;
            continue;
        }
        kept.push(page);
    }

    // Reconcile any remaining thread-owned coming pages against Live pages that the builder
    // thread already published to this coordinator after `askedAt` (e.g. published under a
    // different title before this update). Each published page settles at most one coming page.
    let has_local_thread_pages = kept
        .iter()
        .any(|page| !page.by_coordinator() && page.builder_server_id.is_none());
    if has_local_thread_pages {
        let entries =
            crate::session_chat_resources::read_entries(db, &coordinator.0, &coordinator.1);
        if !entries.is_empty() {
            let mut consumed = consumed_shown_page_ids(db, coordinator);
            let mut settled_ids: HashSet<i64> = HashSet::new();
            // Dedup entries by id (newest at_ms) and process oldest first so chronological pages
            // match in order.
            let mut by_id: HashMap<
                String,
                &ghostex_gx_chat_core::questions::resource_index::ResourceEntry,
            > = HashMap::new();
            for entry in &entries {
                if entry.kind != "page"
                    || entry.status == "withdrawn"
                    || entry.linked_from.is_some()
                    || entry.id.trim().is_empty()
                {
                    continue;
                }
                if state_dir.is_some_and(|dir| crate::visual_pages::is_page_retired(dir, &entry.id))
                {
                    // A retired page may still have been replaced by a newer page (which is also
                    // in `entries`), or retired by user withdrawal; skip withdrawn ones, keep
                    // replaced ones only if their replacement isn't present.
                    if entry.withdrawn_by_user {
                        continue;
                    }
                }
                let lower = entry.id.to_ascii_lowercase();
                if by_id
                    .get(&lower)
                    .is_none_or(|prev| entry.at_ms.unwrap_or(0) >= prev.at_ms.unwrap_or(0))
                {
                    by_id.insert(lower, entry);
                }
            }
            let mut published: Vec<_> = by_id.into_values().collect();
            published.sort_by_key(|entry| entry.at_ms.unwrap_or(0));
            for entry in published {
                let lower_id = entry.id.to_ascii_lowercase();
                if consumed.contains(&entry.id) || consumed.contains(&lower_id) {
                    continue;
                }
                let Some(origin) = entry.from_thread.as_ref().or(entry.thread.as_ref()) else {
                    continue;
                };
                if origin.project_id.is_empty() || origin.session_id.is_empty() {
                    continue;
                }
                let Some(published_ms) = entry.at_ms else {
                    continue;
                };
                let matching_candidates: Vec<&ComingPage> = kept
                    .iter()
                    .filter(|page| {
                        !settled_ids.contains(&page.id)
                            && !page.by_coordinator()
                            && page.builder_server_id.is_none()
                            && page.builder.0 == origin.project_id
                            && page.builder.1 == origin.session_id
                            && parse_asked_at(&page.asked_at)
                                .is_some_and(|asked| published_ms > asked.timestamp_millis())
                    })
                    .collect();
                if matching_candidates.is_empty() {
                    continue;
                }
                let norm_entry_title = normalized_clipped_title(&entry.title);
                let source_path = entry
                    .source
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(Path::new);
                // CDXC:Coordinators 2026-12-10 DECISION: a page with no source file never settles
                // a thread's coming page by position or guesswork — only by exact title match.
                let picked = matching_candidates
                    .iter()
                    .copied()
                    .find(|page| normalized_clipped_title(&page.title) == norm_entry_title)
                    .or_else(|| {
                        source_path.and_then(|src| {
                            pick_best_matching_page(
                                &matching_candidates,
                                &entry.title,
                                Some(src),
                                true,
                            )
                        })
                    });
                if let Some(page) = picked {
                    let _ = db.execute(
                        "UPDATE coordinator_coming_pages SET shownAt = ?2, shownPageId = ?3
                         WHERE id = ?1 AND shownAt IS NULL AND droppedAt IS NULL",
                        params![page.id, now_str, entry.id],
                    );
                    settled_ids.insert(page.id);
                    consumed.insert(entry.id.clone());
                    consumed.insert(lower_id);
                    changed_any = true;
                }
            }
            if !settled_ids.is_empty() {
                kept.retain(|page| !settled_ids.contains(&page.id));
            }
        }
    }
    if changed_any {
        super::panel::mark_coordinator_panels_dirty();
    }
    kept
}

/// What a panel compares to learn its Being built list is unchanged: the pages, when each one's
/// thread last reported (which moves it to Almost ready), and whether a coordinator-owned page has
/// crossed the 24-hour stale threshold.
pub fn coming_pages_input(
    pages: &[ComingPage],
    threads: &HashMap<SessionKey, &ThreadRecord>,
    remote: &HashMap<(String, SessionKey), &RemoteThreadRecord>,
    now: DateTime<Utc>,
) -> Vec<(i64, Option<String>, bool)> {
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
            (page.id, reported, is_stale_coordinator_page(page, now))
        })
        .collect()
}

/// Where a page stands: `building`, `almost` (its thread handed it in after it was asked for, and
/// the coordinator is checking it before it shows it), `stale` (held by the coordinator itself for
/// over a day with nothing shown), or `stopped` (its thread ended, crashed, went to sleep, or
/// finished without a page being shown), with why for a stopped/stale one.
fn page_state(
    page: &ComingPage,
    row: Option<&Value>,
    reported_at: Option<&str>,
    now: DateTime<Utc>,
) -> (&'static str, &'static str) {
    if page.by_coordinator() {
        if is_stale_coordinator_page(page, now) {
            return (
                "stale",
                "Held by the coordinator for over a day with nothing shown.",
            );
        }
        return ("building", "");
    }
    let Some(row) = row else {
        return (
            "stopped",
            "The thread was dropped before the page was done.",
        );
    };
    let state = row["state"].as_str().unwrap_or_default();
    let wait_kind = row["waitKind"].as_str().unwrap_or_default();
    let unfinished = !row["unfinished"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .is_empty();
    let remote_offline = row.get("serverId").is_some()
        && row["detail"].as_str() == Some("Its computer isn't connected");
    let reported_since = reported_at.is_some_and(|at| at > page.asked_at.as_str());
    match state {
        "working" => ("building", ""),
        "waiting" if wait_kind == "agentExited" => {
            ("stopped", "The thread stopped before the page was done.")
        }
        "waiting" => ("building", ""),
        "closed" if !reported_since => ("stopped", "The thread ended before the page was done."),
        "closed" => ("stopped", "The thread ended, and no page was shown."),
        "done" if !reported_since => ("stopped", "The thread ended before the page was done."),
        "done" => ("stopped", "The thread finished, and no page was shown."),
        "sleeping" if reported_since => ("almost", ""),
        "sleeping" if remote_offline => ("building", ""),
        "sleeping" if unfinished => ("building", ""),
        "sleeping" => (
            "stopped",
            "The thread went to sleep before the page was done.",
        ),
        _ if reported_since => ("almost", ""),
        _ if unfinished => ("building", ""),
        _ if row["stuck"] == true => ("stopped", "The thread stopped before the page was done."),
        _ => ("building", ""),
    }
}

/// A coordinator's Being built list as its chat's Inbox reads it (`work.beingBuilt`): Almost
/// ready first, then Being built, then Stopped, each oldest first. `rows` are its panel's thread
/// rows; `reported` is each thread's last report time from [`coming_pages_input`].
/// When `exclude_stale_own` is true (for the user's Inbox), coordinator-held rows older than
/// [`COORDINATOR_OWN_PAGE_STALE_HOURS`] are omitted so they notify the coordinator instead.
pub fn coming_pages_value(
    pages: &[ComingPage],
    rows: &[Value],
    reported: &[(i64, Option<String>, bool)],
    now: DateTime<Utc>,
    exclude_stale_own: bool,
) -> Value {
    let mut entries: Vec<(u8, Value)> = pages
        .iter()
        .filter(|page| !(exclude_stale_own && is_stale_coordinator_page(page, now)))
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
                .find(|(id, _, _)| *id == page.id)
                .and_then(|(_, at, _)| at.as_deref());
            let (state, why) = page_state(page, row, reported_at, now);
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
                    "source": page.source,
                    "askedAt": page.asked_at,
                    // The user's whole message, for "Read message"; left out when not found.
                    "request": page
                        .request
                        .as_deref()
                        .filter(|request| !request.is_empty())
                        .and_then(|request| serde_json::from_str::<Value>(request).ok())
                        .unwrap_or(Value::Null),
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

/// Whether a thread row is held on something only the user can answer: an approval or sign-in in
/// its terminal, or a question it sent the user. A usage-limit pause or an exited agent is not.
fn row_waits_on_user(row: &Value) -> bool {
    row["state"] == "waiting"
        && !matches!(row["waitKind"].as_str(), Some("usageLimit" | "agentExited"))
        && (super::work::thread_wait_needs_user(row) || row["waitKind"] == "question")
}

/// Adds two optional fields to each Being built entry: `now`, the worker's latest progress line
/// (its work item's `item now`, else what its thread row says it is doing, or "Asked you: ..."
/// while one of its questions is open, or why a stopped one stopped), and `waitsOnYou`, set while it waits on the user's answer
/// (a prompt in its thread's terminal, an open question on its work item or on another item of the
/// same thread, or such an item in Needs you or Blocked). Phones from before these fields keep
/// drawing `ask` and `state`.
///
/// CDXC:Coordinators 2026-12-08 SEE-ALSO: packages/gx-chat-core/src/extras/being_built.rs turns
/// these into each row's state dot and second line.
pub fn decorate_being_built(entries: &mut [Value], rows: &[Value], items: &[Value]) {
    type Key = (String, String);
    let key_of = |value: &Value| -> Key {
        (
            value["projectId"].as_str().unwrap_or_default().to_string(),
            value["sessionId"].as_str().unwrap_or_default().to_string(),
        )
    };
    // What an item waits on the user for: its open question's text, or "" when it only sits in
    // Needs you or Blocked.
    let waiting_for = |item: &Value| -> Option<String> {
        let open_ask = item["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|ask| ask["open"] == true)
            .map(|ask| ask["text"].as_str().unwrap_or_default().trim().to_string());
        open_ask.or_else(|| {
            matches!(item["status"].as_str(), Some("needs" | "blocked")).then(String::new)
        })
    };
    let mut item_now: HashMap<Key, String> = HashMap::new();
    let mut thread_waits: HashMap<Key, String> = HashMap::new();
    let mut item_waits: HashMap<String, String> = HashMap::new();
    for item in items {
        let waits = waiting_for(item);
        if let (Some(reference), Some(waits)) = (item["ref"].as_str(), &waits) {
            item_waits.insert(reference.to_string(), waits.clone());
        }
        for thread in item["threads"].as_array().into_iter().flatten() {
            let key = key_of(thread);
            if key.0.is_empty() || key.1.is_empty() {
                continue;
            }
            if let Some(waits) = &waits {
                let known = thread_waits.entry(key.clone()).or_default();
                if known.is_empty() {
                    *known = waits.clone();
                }
            }
            let now = item["now"].as_str().unwrap_or_default().trim();
            // A moving item's line beats any other item of the same thread.
            if !now.is_empty() && (item["status"] == "moving" || !item_now.contains_key(&key)) {
                item_now.insert(key, now.to_string());
            }
        }
    }
    for entry in entries {
        // A stopped one says why it stopped, in place of the brief's words.
        if entry["state"] == "stopped" {
            entry["now"] = entry["why"].clone();
            continue;
        }
        let builder = entry["builder"].clone();
        let by_thread = builder["kind"] == "thread";
        let key = key_of(&builder);
        let row = rows.iter().find(|row| {
            by_thread
                && key_of(row) == key
                && match builder["serverId"].as_str() {
                    Some(server) => row["serverId"] == server,
                    None => row.get("serverId").is_none(),
                }
        });
        let live =
            row.is_some_and(|row| matches!(row["state"].as_str(), Some("working" | "waiting")));
        let asked = entry["itemRef"]
            .as_str()
            .and_then(|reference| item_waits.get(reference))
            .or_else(|| by_thread.then(|| thread_waits.get(&key)).flatten())
            .cloned();
        let terminal_wait = row.is_some_and(row_waits_on_user);
        let now = asked
            .as_deref()
            .filter(|question| !question.is_empty())
            .map(|question| format!("Asked you: {question}"))
            .or_else(|| {
                entry["now"]
                    .as_str()
                    .filter(|now| !now.trim().is_empty())
                    .map(str::to_string)
            })
            .or_else(|| by_thread.then(|| item_now.get(&key).cloned()).flatten())
            .or_else(|| {
                row.filter(|_| live)
                    .and_then(|row| row["detail"].as_str())
                    .map(str::trim)
                    .filter(|detail| !detail.is_empty())
                    .map(str::to_string)
            });
        if let Some(now) = now {
            entry["now"] = json!(now);
        }
        if asked.is_some() || terminal_wait {
            entry["waitsOnYou"] = json!(true);
        }
    }
}

/// `ghostex coordinator page list` and the board ops: a coordinator's open pages as plain rows.
pub fn coming_pages_list(db: &Connection, coordinator: &SessionKey) -> Value {
    let rows = super::panel::cached_thread_rows(coordinator);
    let items = super::work::list_work_items(db, coordinator).unwrap_or_default();
    let now = Utc::now();
    let pages =
        prune_finished_coming_pages(db, coordinator, open_pages_of(db, coordinator), &items);
    let reported: Vec<(i64, Option<String>, bool)> = pages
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
            (page.id, at, is_stale_coordinator_page(page, now))
        })
        .collect();
    coming_pages_value(&pages, &rows, &reported, now, false)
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
                            "That page is not on this coordinator's In progress list.",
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

#[cfg(test)]
#[path = "coming_pages_tests.rs"]
mod tests;
