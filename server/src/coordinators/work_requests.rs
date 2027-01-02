//! Recorded user requests (`R<n>`), earlier-ask matching, multi-link helpers, finished-item
//! one-line archive (`coordinator_work_archive`), and real-item handover transfer between
//! coordinators (work-items review Card 1).

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Datelike, Local, Utc};
use ghostex_gx_protocol::answer_note::NOTE_LEAD;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::records::{now_iso, read_coordinator, sql_error, SessionKey};
use super::work::{
    after_work_items_committed, chat_replies, insert_work_item_strict, is_unique_constraint_error,
    item_number_of, list_work_items, next_item_number, withdraw_open_asks, write_work_item_row,
    WorkEvent, WorkItem, HISTORY_KEEP,
};
use crate::domain::DomainStateError;

/// Maximum characters of the user's words stored for one recorded request line; picture links
/// (`[Image #N](path)`, `![alt](path)`) do not count toward it (`clip_request_words`).
const MAX_REQUEST_CHARS: usize = 300;
/// Hard ceiling on a stored request line, words and picture links together, so a message with a
/// pile of pasted pictures still stores a bounded row.
const MAX_REQUEST_STORED_CHARS: usize = 2_000;
/// Requests older than this stop nagging in `item list --check`.
///
/// CDXC:Coordinators 2026-12-23 WHY:
/// This is the age items are archived at. Coordinators whose items were removed before requests were marked (`mark_requests_tracked`) have no link left to tell a handled request from a forgotten one, but a request is older than the day its item finished, so past the archive age it cannot be judged. With 30 days here the check walked back through that whole history, ten requests at a time.
const UNLINKED_WINDOW_DAYS: i64 = super::work_prune::PRUNE_FINISHED_DAYS;
/// Maximum unlinked requests embedded on the live `work` payload.
const MAX_UNLINKED_IN_WORK: usize = 10;

/// One row of `coordinator_user_requests`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UserRequest {
    pub number: i64,
    pub text: String,
    pub created_at: String,
    pub skipped_reason: String,
    pub skipped_at: Option<String>,
}

impl UserRequest {
    pub fn reference(&self) -> String {
        format!("R{}", self.number)
    }
}

/// One user request attached as a checklist row on a `WorkItem` (`requestsJson`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkRequestLink {
    /// `R12` when linked from `coordinator_user_requests`, or `""` for inline request rows.
    pub id: String,
    /// The user's own words (trimmed single line).
    pub text: String,
    /// When the user sent the request (RFC 3339).
    pub at: String,
    /// Ticked via `item step W<n> --request R<m> --done`.
    pub done: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done_at: Option<String>,
}

/// One compact row in `coordinator_work_archive` (created when finished items age past `PRUNE_FINISHED_DAYS`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ArchivedWorkItem {
    pub number: i64,
    pub title: String,
    pub summary: String,
    pub landed: String,
    pub requests_text: String,
    pub created_at: String,
    pub finished_at: String,
}

impl ArchivedWorkItem {
    pub fn reference(&self) -> String {
        format!("W{}", self.number)
    }
}

fn bad(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

/// Parses `R12`, `r12`, or `12` as a positive request number.
pub fn request_number_of(reference: &str) -> Option<i64> {
    reference
        .trim()
        .trim_start_matches(['R', 'r'])
        .parse()
        .ok()
        .filter(|number: &i64| *number > 0)
}

/// Formats an RFC 3339 timestamp as `"14 Nov"` (or `"14 Nov 2025"` when in a different year).
pub fn short_day_label(iso: &str) -> String {
    let Ok(parsed) = DateTime::parse_from_rfc3339(iso) else {
        return iso.chars().take(10).collect();
    };
    let local = parsed.with_timezone(&Local);
    let now_year = Local::now().year();
    let day = local.format("%-d %b").to_string();
    if local.year() == now_year {
        day
    } else {
        format!("{day} {}", local.year())
    }
}

fn is_pure_work_answer_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if let Some((head, rest)) = trimmed.split_once(':') {
        let head = head.trim();
        let rest_lower = rest.trim().to_ascii_lowercase();
        // `W7 Q12: ...`
        if let Some((first, second)) = head.split_once(' ') {
            let is_item = first
                .strip_prefix(['W', 'w'])
                .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()));
            let is_q = second
                .trim()
                .strip_prefix(['Q', 'q'])
                .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()));
            if is_item && is_q {
                return true;
            }
        }
        // `W7: Done`
        if head
            .strip_prefix(['W', 'w'])
            .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
            && matches!(rest_lower.as_str(), "done" | "ok" | "all good")
        {
            return true;
        }
        // `Q12: ...`
        if head
            .strip_prefix(['Q', 'q'])
            .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
        {
            return true;
        }
    }
    // Single-line answer pill `[Title](answering:W7.Q12) ...`
    if trimmed.starts_with('[') && trimmed.contains("](answering:") {
        let answers = ghostex_gx_chat_core::questions::answer_pills::answers_in(trimmed);
        if !answers.is_empty() {
            return true;
        }
    }
    false
}

/// Returns `true` when `collapsed` is clearly short conversational chatter, an acknowledgement,
/// thanks, greeting, or emoji-only reaction rather than an actionable user request.
///
/// CDXC:Coordinators 2026-12-10 DECISION:
/// GitHub #1536 (@cagatay-io, user pick `filter-only` on Q1082): recording every short
/// acknowledgement or chatty reaction as `R<n>` caused coordinators to burn turns on `item skip`.
/// Keep this filter conservative: anything with a URL, ticket/work ref, picture link, code
/// backtick, file path, action verb/explicit "go"/"yes", or more than five words is always kept.
fn is_non_request_chatter(collapsed: &str) -> bool {
    if !collapsed.chars().any(char::is_alphanumeric) {
        return true;
    }
    let lower = collapsed.to_ascii_lowercase();
    if lower.contains("http://")
        || lower.contains("https://")
        || lower.contains('`')
        || lower.contains('/')
        || lower.contains('#')
        || lower.contains("[image #")
        || lower.contains("![")
    {
        return false;
    }
    let tokens: Vec<String> = collapsed
        .split_whitespace()
        .map(|raw| {
            raw.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|tok| !tok.is_empty())
        .collect();
    if tokens.is_empty() {
        return true;
    }
    if tokens.len() > 5 {
        return false;
    }
    let joined = tokens.join(" ");
    const EXACT_PHRASES: &[&str] = &[
        "ok",
        "okay",
        "k",
        "kk",
        "thx",
        "thanks",
        "thank you",
        "thanks a lot",
        "thank you so much",
        "thanks so much",
        "ty",
        "tyvm",
        "tysm",
        "np",
        "no problem",
        "no worries",
        "got it",
        "sounds good",
        "makes sense",
        "all good",
        "nice",
        "cool",
        "great",
        "awesome",
        "perfect",
        "sweet",
        "good",
        "lgtm",
        "lol",
        "lmao",
        "haha",
        "hahaha",
        "hehe",
        "hmm",
        "hm",
        "hi",
        "hey",
        "hello",
        "yo",
        "gm",
        "good morning",
        "gn",
        "good night",
        "bye",
        "cya",
        "brb",
        "one sec",
        "hold on",
        "wait",
        "wait a sec",
        "nevermind",
        "never mind",
        "nvm",
        "forget it",
        "noted",
        "understood",
        "roger",
        "ack",
        "cheers",
        "appreciated",
        "danke",
        "vielen dank",
        "danke dir",
        "danke sehr",
        "alles klar",
        "passt",
        "super",
        "perfekt",
        "verstanden",
        "kein problem",
        "gerne",
        "bitte",
        "gut",
        "hallo",
        "moin",
        "egal",
        "schon gut",
        "warte",
        "moment",
    ];
    if EXACT_PHRASES.contains(&joined.as_str()) {
        return true;
    }
    // Short multi-word combinations made exclusively of chatter tokens (e.g. "ok thanks fam",
    // "cool, got it", "alles klar danke", "nice work bro").
    const CHATTER_WORDS: &[&str] = &[
        "ok",
        "okay",
        "k",
        "kk",
        "thx",
        "thanks",
        "thank",
        "you",
        "ty",
        "tyvm",
        "tysm",
        "np",
        "nice",
        "cool",
        "great",
        "awesome",
        "perfect",
        "sweet",
        "good",
        "lol",
        "lmao",
        "haha",
        "hahaha",
        "hehe",
        "hmm",
        "hm",
        "hi",
        "hey",
        "hello",
        "yo",
        "fam",
        "bro",
        "man",
        "mate",
        "dude",
        "noted",
        "understood",
        "cheers",
        "appreciated",
        "danke",
        "dank",
        "vielen",
        "sehr",
        "dir",
        "alles",
        "klar",
        "passt",
        "super",
        "perfekt",
        "verstanden",
        "gut",
        "hallo",
        "moin",
        "gerne",
        "bitte",
        "nvm",
        "nevermind",
        "brb",
        "bye",
        "cya",
    ];
    tokens
        .iter()
        .all(|tok| CHATTER_WORDS.contains(&tok.as_str()))
}

/// Extracts the user's real request words from a message sent to a coordinator, or `None` when the
/// message is only a slash/shell command, an agent message, a `<ghostex-page-answers>` envelope,
/// Boost-only links, an approval from the Inbox's Review, pure `W7 Q12:` / `W7: Done` / `Q12:` answers, or short non-request chatter.
pub fn extract_recordable_request_text(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if matches!(trimmed.chars().next(), Some('/' | '!')) {
        return None;
    }
    if trimmed
        .lines()
        .any(|line| line.trim() == super::AGENT_MESSAGE_OPENER)
        || crate::session_needs_you::is_approval_message(trimmed)
    {
        return None;
    }
    let without_sys = ghostex_gx_chat_core::transcript::internal_wake::shown_words(trimmed);
    if let Some(queued) = crate::session_needs_you::queued_request(without_sys.trim()) {
        return Some(queued);
    }
    let without_page_actions = crate::visual_pages::strip_page_action_envelopes(&without_sys);
    let (_, around_envelopes) =
        ghostex_gx_chat_core::transcript::page_answers::split_all_page_answers(
            &without_page_actions,
        );
    let without_boosts =
        ghostex_gx_chat_core::extras::boosts::without_boost_links(&around_envelopes);
    // The note beside an answer (`answer_with_note`) is part of it.
    // It runs on to the next answer or the end, empty lines included. Under a work item's answer or
    // an answer pill only another of these ends it, because `chat_replies` keeps everything up to
    // there as that answer.
    let mut answers = false;
    let mut of_item = false;
    let mut noting = false;
    let kept: Vec<&str> = without_boosts
        .lines()
        .filter(|line| {
            let blank = line.trim().is_empty();
            // An answer line that opens with a bracket is a pill.
            let to_item = line.trim_start().starts_with('[') || !chat_replies(line).is_empty();
            let answer =
                !blank && is_pure_work_answer_line(line) && (to_item || !(noting && of_item));
            // A page's pill starts words of their own.
            let page = line.contains("](regarding:");
            let starts = answers && line.starts_with(NOTE_LEAD.trim_end());
            noting = !answer && !page && (noting || starts);
            answers = answer;
            of_item = if answer { to_item } else { of_item };
            !blank && !answer && !noting
        })
        .collect();
    let collapsed = kept
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() || is_non_request_chatter(&collapsed) {
        return None;
    }
    Some(clip_request_words(&collapsed))
}

/// `text` (one line) with its words cut at `MAX_REQUEST_CHARS`, at a whole word with `…`, while
/// every picture link in it is kept whole and counts nothing toward that limit.
///
/// CDXC:Coordinators 2026-12-06 WHY:
/// The limit counted a pasted picture's `[Image #N](/home/…/i/1796567440936.jpg)` (about 60 characters) as words, so a request with a few pictures kept only half its words, and the last link could be cut in the middle. Pictures now ride along whole and only the words are limited (`MAX_REQUEST_STORED_CHARS` still bounds the row). Rows stored before keep their cut-off text; the finished-items page drops a cut-off picture link (server/src/ghostex_cli/coordinator/request_rows.rs).
fn clip_request_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_REQUEST_STORED_CHARS));
    let mut words_used = 0usize;
    let mut rest = text;
    while !rest.is_empty() {
        let (before, link) = match next_picture_link(rest) {
            Some((start, end)) => (&rest[..start], Some(&rest[start..end])),
            None => (rest, None),
        };
        let room = MAX_REQUEST_CHARS - words_used;
        let before_chars = before.chars().count();
        if before_chars > room {
            // The words run past the limit here: cut at the last whole word that fits.
            let fit: String = before.chars().take(room.saturating_sub(1)).collect();
            let head = match fit.rsplit_once(' ') {
                Some((head, _)) => head,
                None if out.is_empty() => fit.as_str(),
                None => "",
            };
            out.push_str(head.trim_end());
            out.push('…');
            // Pictures pasted after the cut are kept too, after the `…`.
            let mut tail = &rest[before.len()..];
            while let Some((start, end)) = next_picture_link(tail) {
                let link = &tail[start..end];
                if out.chars().count() + 1 + link.chars().count() <= MAX_REQUEST_STORED_CHARS {
                    out.push(' ');
                    out.push_str(link);
                }
                tail = &tail[end..];
            }
            return out;
        }
        out.push_str(before);
        words_used += before_chars;
        let Some(link) = link else {
            break;
        };
        if out.chars().count() + link.chars().count() <= MAX_REQUEST_STORED_CHARS {
            out.push_str(link);
        }
        rest = &rest[before.len() + link.len()..];
    }
    out
}

/// The byte range of the first picture link in `text`: `[Image #N](target)` or a Markdown image
/// `![alt](target)`.
fn next_picture_link(text: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(offset) = text[from..].find('[') {
        let open = from + offset;
        let image_markdown = open > 0 && text.as_bytes()[open - 1] == b'!';
        let found = text[open..].find("](").and_then(|close| {
            let label = &text[open + 1..open + close];
            let target_start = open + close + 2;
            let end = target_start + text[target_start..].find(')')? + 1;
            let image_label = label
                .strip_prefix("Image #")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            (!label.contains('[') && (image_label || image_markdown)).then_some(end)
        });
        if let Some(end) = found {
            let start = if image_markdown { open - 1 } else { open };
            return Some((start, end));
        }
        from = open + 1;
    }
    None
}

fn latest_user_request(
    db: &Connection,
    key: &SessionKey,
) -> Result<Option<UserRequest>, DomainStateError> {
    db.query_row(
        "SELECT requestNumber, text, createdAt, skippedReason, skippedAt \
         FROM coordinator_user_requests \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
         ORDER BY requestNumber DESC LIMIT 1",
        params![key.0, key.1],
        |row| {
            Ok(UserRequest {
                number: row.get(0)?,
                text: row.get(1)?,
                created_at: row.get(2)?,
                skipped_reason: row.get(3)?,
                skipped_at: row.get(4)?,
            })
        },
    )
    .optional()
    .map_err(sql_error)
}

fn is_recent_duplicate_request(latest: &UserRequest, clean: &str, now: &str) -> bool {
    if latest.text != clean {
        return false;
    }
    if let (Ok(prev), Ok(curr)) = (
        DateTime::parse_from_rfc3339(&latest.created_at),
        DateTime::parse_from_rfc3339(now),
    ) {
        return curr.signed_duration_since(prev).num_seconds().abs() <= 10;
    }
    false
}

/// Allocates the next free `R<n>` (at least `min_next`) and inserts one row into
/// `coordinator_user_requests` inside an active write transaction (or starts one), retrying on
/// primary-key conflicts so concurrent requests or imports never fail or overwrite each other.
pub(crate) fn insert_new_user_request(
    db: &Connection,
    key: &SessionKey,
    text: &str,
    created_at: &str,
    min_next: i64,
) -> Result<i64, DomainStateError> {
    super::playbook::in_write_transaction(db, |db| {
        const MAX_ALLOC_ATTEMPTS: usize = 64;
        let mut floor = min_next.max(1);
        for _ in 0..MAX_ALLOC_ATTEMPTS {
            let max_num: i64 = db
                .query_row(
                    "SELECT COALESCE(MAX(requestNumber), 0) FROM coordinator_user_requests \
                     WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2",
                    params![key.0, key.1],
                    |row| row.get(0),
                )
                .map_err(sql_error)?;
            let candidate = (max_num + 1).max(floor);
            match db.execute(
                "INSERT INTO coordinator_user_requests \
                 (coordinatorProjectId, coordinatorSessionId, requestNumber, text, createdAt, skippedReason, skippedAt) \
                 VALUES (?1, ?2, ?3, ?4, ?5, '', NULL)",
                params![key.0, key.1, candidate, text, created_at],
            ) {
                Ok(_) => return Ok(candidate),
                Err(error) if is_unique_constraint_error(&error) => {
                    floor = candidate.saturating_add(1);
                }
                Err(error) => return Err(sql_error(error)),
            }
        }
        Err(DomainStateError::corrupt_state(format!(
            "Could not allocate a unique request number for {}:{} after {MAX_ALLOC_ATTEMPTS} attempts.",
            key.0, key.1
        )))
    })
}

/// Records a real user message sent to a coordinator as `R<n>` (`coordinator_user_requests`).
/// Non-coordinators and pure answers/envelopes/commands return `Ok(None)`. Deduplicates identical
/// text sent within 10 seconds to stay safe across delivery retries.
pub fn record_user_request(
    db: &Connection,
    key: &SessionKey,
    text: &str,
) -> Result<Option<UserRequest>, DomainStateError> {
    if read_coordinator(db, &key.0, &key.1)?.is_none() {
        return Ok(None);
    }
    let Some(clean) = extract_recordable_request_text(text) else {
        return Ok(None);
    };
    let now = now_iso();
    // Fast-path WAL dedup read before taking the SQLite write lock so identical delivery retries
    // never touch `BEGIN IMMEDIATE`.
    if let Ok(Some(latest)) = latest_user_request(db, key) {
        if is_recent_duplicate_request(&latest, &clean, &now) {
            return Ok(Some(latest));
        }
    }
    super::playbook::in_write_transaction(db, |db| {
        if let Some(latest) = latest_user_request(db, key)? {
            if is_recent_duplicate_request(&latest, &clean, &now) {
                return Ok(Some(latest));
            }
        }
        let next = insert_new_user_request(db, key, &clean, &now, 1)?;
        Ok(Some(UserRequest {
            number: next,
            text: clean.clone(),
            created_at: now.clone(),
            skipped_reason: String::new(),
            skipped_at: None,
        }))
    })
}

pub fn list_user_requests(
    db: &Connection,
    key: &SessionKey,
) -> Result<Vec<UserRequest>, DomainStateError> {
    let Ok(mut stmt) = db.prepare_cached(
        "SELECT requestNumber, text, createdAt, skippedReason, skippedAt \
         FROM coordinator_user_requests \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
         ORDER BY requestNumber ASC",
    ) else {
        return Ok(Vec::new());
    };
    let rows = stmt
        .query_map(params![key.0, key.1], |row| {
            Ok(UserRequest {
                number: row.get(0)?,
                text: row.get(1)?,
                created_at: row.get(2)?,
                skipped_reason: row.get(3)?,
                skipped_at: row.get(4)?,
            })
        })
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

fn archived_request_ids(db: &Connection, key: &SessionKey) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Ok(mut stmt) = db.prepare_cached(
        "SELECT requestsText FROM coordinator_work_archive \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND requestsText != ''",
    ) else {
        return ids;
    };
    let Ok(rows) = stmt.query_map(params![key.0, key.1], |row| row.get::<_, String>(0)) else {
        return ids;
    };
    for text in rows.flatten() {
        for token in text.split(|c: char| !c.is_ascii_alphanumeric()) {
            if let Some(digits) = token.strip_prefix('R') {
                if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                    ids.insert(token.to_string());
                }
            }
        }
    }
    ids
}

/// Map of uppercased `R<n>` -> list of `W<m>` references holding it.
pub fn request_links_map(items: &[WorkItem]) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for item in items {
        let wref = item.reference();
        for req in &item.requests {
            if req.id.is_empty() {
                continue;
            }
            let rid = req.id.to_ascii_uppercase();
            let entry = map.entry(rid).or_default();
            if !entry.contains(&wref) {
                entry.push(wref.clone());
            }
        }
    }
    map
}

/// Recent recorded user requests that have neither a linked work item nor a `skippedReason`.
pub fn unlinked_user_requests(
    db: &Connection,
    key: &SessionKey,
    items: &[WorkItem],
) -> Vec<UserRequest> {
    let Ok(all) = list_user_requests(db, key) else {
        return Vec::new();
    };
    let linked = request_links_map(items);
    let archived = archived_request_ids(db, key);
    let cutoff = Utc::now() - chrono::Duration::days(UNLINKED_WINDOW_DAYS);
    all.into_iter()
        .filter(|req| {
            if req.skipped_at.is_some() {
                return false;
            }
            let rid = req.reference();
            if linked.contains_key(&rid) || archived.contains(&rid) {
                return false;
            }
            DateTime::parse_from_rfc3339(&req.created_at)
                .map_or(true, |at| at.with_timezone(&Utc) >= cutoff)
        })
        .collect()
}

/// Attaches optional `unlinkedRequests` (capped) and `unlinkedRequestCount` onto `work`.
pub(super) fn attach_unlinked_requests(
    work: &mut Value,
    db: &Connection,
    key: &SessionKey,
    items: &[WorkItem],
) {
    let unlinked = unlinked_user_requests(db, key, items);
    if unlinked.is_empty() {
        return;
    }
    let total = unlinked.len();
    let rows: Vec<Value> = unlinked
        .into_iter()
        .rev()
        .take(MAX_UNLINKED_IN_WORK)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|req| {
            json!({
                "ref": req.reference(),
                "number": req.number,
                "text": req.text,
                "createdAt": req.created_at,
            })
        })
        .collect();
    work["unlinkedRequests"] = json!(rows);
    work["unlinkedRequestCount"] = json!(total);
}

/// Resolves `--from R<n>` or `--from last` (newest unlinked request, else newest recorded).
pub fn resolve_request_ref(
    db: &Connection,
    key: &SessionKey,
    items: &[WorkItem],
    raw: &str,
) -> Result<UserRequest, DomainStateError> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("last") || trimmed.eq_ignore_ascii_case("latest") {
        let unlinked = unlinked_user_requests(db, key, items);
        if let Some(last) = unlinked.into_iter().last() {
            return Ok(last);
        }
        let all = list_user_requests(db, key)?;
        return all
            .into_iter()
            .last()
            .ok_or_else(|| bad("No user requests have been recorded for this coordinator yet."));
    }
    let number = request_number_of(trimmed).ok_or_else(|| {
        bad(format!(
            "{raw} is not a request reference: use R<n> or last."
        ))
    })?;
    db.query_row(
        "SELECT requestNumber, text, createdAt, skippedReason, skippedAt \
         FROM coordinator_user_requests \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND requestNumber = ?3",
        params![key.0, key.1, number],
        |row| {
            Ok(UserRequest {
                number: row.get(0)?,
                text: row.get(1)?,
                created_at: row.get(2)?,
                skipped_reason: row.get(3)?,
                skipped_at: row.get(4)?,
            })
        },
    )
    .optional()
    .map_err(sql_error)?
    .ok_or_else(|| bad(format!("This coordinator has no request R{number}.")))
}

pub fn skip_user_request(
    db: &Connection,
    key: &SessionKey,
    number: i64,
    reason: &str,
    now: &str,
) -> Result<UserRequest, DomainStateError> {
    let reason = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    if reason.is_empty() {
        return Err(bad(format!(
            "Say why R{number} does not need a work item: `ghostex coordinator item skip R{number} \"<reason>\"`."
        )));
    }
    let updated = db
        .execute(
            "UPDATE coordinator_user_requests \
             SET skippedReason = ?1, skippedAt = ?2 \
             WHERE coordinatorProjectId = ?3 AND coordinatorSessionId = ?4 AND requestNumber = ?5",
            params![reason, now, key.0, key.1, number],
        )
        .map_err(sql_error)?;
    if updated == 0 {
        return Err(bad(format!("This coordinator has no request R{number}.")));
    }
    db.query_row(
        "SELECT requestNumber, text, createdAt, skippedReason, skippedAt \
         FROM coordinator_user_requests \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND requestNumber = ?3",
        params![key.0, key.1, number],
        |row| {
            Ok(UserRequest {
                number: row.get(0)?,
                text: row.get(1)?,
                created_at: row.get(2)?,
                skipped_reason: row.get(3)?,
                skipped_at: row.get(4)?,
            })
        },
    )
    .map_err(sql_error)
}

/// Records on each request linked to `item` that it had an item, before the item leaves the active
/// table: the link goes with the item, and an archive row can be restored away. A skip reason
/// already there stays.
pub(super) fn mark_requests_tracked(
    db: &Connection,
    key: &SessionKey,
    item: &WorkItem,
) -> Result<(), DomainStateError> {
    for number in item
        .requests
        .iter()
        .filter_map(|req| request_number_of(&req.id))
    {
        db.execute(
            "UPDATE coordinator_user_requests SET skippedReason = ?4, skippedAt = ?5 \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND requestNumber = ?3 AND skippedAt IS NULL",
            params![
                key.0,
                key.1,
                number,
                format!("Tracked by {}", item.reference()),
                now_iso()
            ],
        )
        .map_err(sql_error)?;
    }
    Ok(())
}

/// Normalizes multi-link storage (`links` + legacy single `link`), deduplicating while preserving
/// order.
pub fn normalized_links(item: &WorkItem) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    };
    for link in &item.links {
        push(link);
    }
    push(&item.link);
    out
}

/// Checks an item title for bloated/multi-item smells. Returns `Err` for very long titles (>180
/// chars) and `Ok(Some(warning))` for titles that look packed with multiple asks.
pub fn check_title_smell(title: &str) -> Result<Option<String>, DomainStateError> {
    let len = title.chars().count();
    if len > 180 {
        return Err(bad(format!(
            "Item title is too long ({len} chars, max 180). Name one line of work briefly; put extra detail in `--now` or split into separate items."
        )));
    }
    let semicolons = title.chars().filter(|c| *c == ';').count();
    let hash_refs = title
        .split_whitespace()
        .filter(|tok| {
            tok.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';' | ':' | '.'))
                .strip_prefix('#')
                .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
        })
        .count();
    let mut notes = Vec::new();
    if len > 100 {
        notes.push(format!("{len} chars (aim under 80)"));
    }
    if semicolons >= 2 {
        notes.push(format!("{semicolons} semicolons (looks like several asks)"));
    }
    if hash_refs >= 3 {
        notes.push(format!("{hash_refs} #refs packed into one title"));
    }
    if notes.is_empty() {
        Ok(None)
    } else {
        Ok(Some(format!(
            "Long or combined title ({}): consider splitting into separate items or shortening the title.",
            notes.join(", ")
        )))
    }
}

/// Compacts a finished work item into a single searchable row in `coordinator_work_archive`.
pub fn archive_work_item(
    db: &Connection,
    key: &SessionKey,
    item: &WorkItem,
) -> Result<(), DomainStateError> {
    let finished_at = item
        .finished_at
        .as_deref()
        .unwrap_or(item.updated_at.as_str());
    let requests_text = item
        .requests
        .iter()
        .map(|req| {
            if req.id.is_empty() {
                req.text.clone()
            } else {
                format!("[{}] {}", req.id, req.text)
            }
        })
        .collect::<Vec<_>>()
        .join(" | ");
    let summary: String = item
        .now
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect();
    db.execute(
        "INSERT INTO coordinator_work_archive \
         (coordinatorProjectId, coordinatorSessionId, itemNumber, title, summary, landed, requestsText, createdAt, finishedAt) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
         ON CONFLICT(coordinatorProjectId, coordinatorSessionId, itemNumber) DO UPDATE SET \
           title = excluded.title, summary = excluded.summary, landed = excluded.landed, \
           requestsText = excluded.requestsText, finishedAt = excluded.finishedAt",
        params![
            key.0,
            key.1,
            item.number,
            item.title,
            summary,
            item.landed,
            requests_text,
            item.created_at,
            finished_at,
        ],
    )
    .map_err(sql_error)?;
    Ok(())
}

pub fn max_archived_item_number(db: &Connection, key: &SessionKey) -> i64 {
    db.query_row(
        "SELECT COALESCE(MAX(itemNumber), 0) FROM coordinator_work_archive \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2",
        params![key.0, key.1],
        |row| row.get(0),
    )
    .unwrap_or(0)
}

pub fn read_archived_item(
    db: &Connection,
    key: &SessionKey,
    number: i64,
) -> Result<Option<ArchivedWorkItem>, DomainStateError> {
    let Ok(mut stmt) = db.prepare_cached(
        "SELECT itemNumber, title, summary, landed, requestsText, createdAt, finishedAt \
         FROM coordinator_work_archive \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND itemNumber = ?3",
    ) else {
        return Ok(None);
    };
    stmt.query_row(params![key.0, key.1, number], |row| {
        Ok(ArchivedWorkItem {
            number: row.get(0)?,
            title: row.get(1)?,
            summary: row.get(2)?,
            landed: row.get(3)?,
            requests_text: row.get(4)?,
            created_at: row.get(5)?,
            finished_at: row.get(6)?,
        })
    })
    .optional()
    .map_err(sql_error)
}

pub fn delete_archived_item(
    db: &Connection,
    key: &SessionKey,
    number: i64,
) -> Result<(), DomainStateError> {
    let _ = db.execute(
        "DELETE FROM coordinator_work_archive \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND itemNumber = ?3",
        params![key.0, key.1, number],
    );
    Ok(())
}

pub fn list_archived_items(
    db: &Connection,
    key: &SessionKey,
) -> Result<Vec<ArchivedWorkItem>, DomainStateError> {
    let Ok(mut stmt) = db.prepare_cached(
        "SELECT itemNumber, title, summary, landed, requestsText, createdAt, finishedAt \
         FROM coordinator_work_archive \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
         ORDER BY finishedAt DESC, itemNumber DESC",
    ) else {
        return Ok(Vec::new());
    };
    let rows = stmt
        .query_map(params![key.0, key.1], |row| {
            Ok(ArchivedWorkItem {
                number: row.get(0)?,
                title: row.get(1)?,
                summary: row.get(2)?,
                landed: row.get(3)?,
                requests_text: row.get(4)?,
                created_at: row.get(5)?,
                finished_at: row.get(6)?,
            })
        })
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

const STOPWORDS: &[&str] = &[
    "about", "after", "again", "also", "been", "before", "cant", "change", "changes", "check",
    "could", "does", "done", "dont", "file", "files", "fixed", "from", "have", "here", "into",
    "item", "items", "just", "keep", "like", "line", "make", "more", "need", "needs", "only",
    "onto", "please", "same", "should", "show", "some", "still", "than", "that", "their", "them",
    "then", "there", "they", "this", "update", "using", "want", "were", "what", "when", "where",
    "which", "while", "will", "with", "work", "working", "would", "your",
];

fn keyword_tokens(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .map(|tok| tok.to_ascii_lowercase())
        .filter(|tok| {
            tok.len() >= 4
                && !tok.chars().all(|c| c.is_ascii_digit())
                && !STOPWORDS.contains(&tok.as_str())
        })
        .collect()
}

/// Finds up to 3 earlier live or archived items matching keywords in `query` so `item add` can
/// warn `"asked before: 14 Nov"`.
pub fn find_earlier_matches(
    db: &Connection,
    key: &SessionKey,
    items: &[WorkItem],
    exclude_number: Option<i64>,
    query: &str,
) -> Vec<Value> {
    let query_tokens = keyword_tokens(query);
    if query_tokens.is_empty() {
        return Vec::new();
    }
    let min_overlap = if query_tokens.len() == 1 { 1 } else { 2 };
    let single_long =
        query_tokens.len() == 1 && query_tokens.iter().next().is_some_and(|tok| tok.len() >= 6);
    if query_tokens.len() == 1 && !single_long {
        return Vec::new();
    }
    let mut scored: Vec<(usize, String, Value)> = Vec::new();
    for item in items {
        if item.dropped_at.is_some() || exclude_number == Some(item.number) || item.for_thread {
            continue;
        }
        let haystack = format!(
            "{} {} {}",
            item.title,
            item.now,
            item.requests
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let tokens = keyword_tokens(&haystack);
        let overlap = query_tokens.intersection(&tokens).count();
        if overlap < min_overlap {
            continue;
        }
        let is_done = item.finished_at.is_some() || item.status == "finished";
        let at = item
            .finished_at
            .as_deref()
            .unwrap_or(item.created_at.as_str())
            .to_string();
        let date = short_day_label(&at);
        let status_word = if is_done { "done" } else { "open" };
        let label = format!("{} {} ({status_word} {date})", item.reference(), item.title);
        scored.push((
            overlap,
            at.clone(),
            json!({
                "ref": item.reference(),
                "title": item.title,
                "status": if is_done { "finished" } else { item.status.as_str() },
                "date": date,
                "at": at,
                "archived": false,
                "label": label,
            }),
        ));
    }
    for row in list_archived_items(db, key).unwrap_or_default() {
        if exclude_number == Some(row.number) {
            continue;
        }
        let haystack = format!("{} {} {}", row.title, row.summary, row.requests_text);
        let tokens = keyword_tokens(&haystack);
        let overlap = query_tokens.intersection(&tokens).count();
        if overlap < min_overlap {
            continue;
        }
        let date = short_day_label(&row.finished_at);
        let label = format!("{} {} (archived {date})", row.reference(), row.title);
        scored.push((
            overlap,
            row.finished_at.clone(),
            json!({
                "ref": row.reference(),
                "title": row.title,
                "status": "archived",
                "date": date,
                "at": row.finished_at,
                "archived": true,
                "label": label,
            }),
        ));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    scored.into_iter().take(3).map(|(_, _, val)| val).collect()
}

/// Searches both live/recent items (`live_rows`) and `coordinator_work_archive` one-line summaries.
pub fn search_items_and_archive(
    db: &Connection,
    key: &SessionKey,
    live_rows: &[Value],
    query: &str,
) -> Value {
    let needle = query.trim().to_ascii_lowercase();
    let terms: Vec<&str> = needle.split_whitespace().collect();
    let matches_text = |haystack: &str| {
        if needle.is_empty() {
            return true;
        }
        let lower = haystack.to_ascii_lowercase();
        lower.contains(&needle) || terms.iter().all(|term| lower.contains(term))
    };
    let live: Vec<Value> = live_rows
        .iter()
        .filter(|row| {
            let reqs = row["requests"]["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            let links = row["links"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l.get("url").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            let hay = format!(
                "{} {} {} {} {} {}",
                row["ref"].as_str().unwrap_or_default(),
                row["title"].as_str().unwrap_or_default(),
                row["now"].as_str().unwrap_or_default(),
                row["release"].as_str().unwrap_or_default(),
                reqs,
                links
            );
            matches_text(&hay)
        })
        .cloned()
        .collect();
    let archived: Vec<Value> = list_archived_items(db, key)
        .unwrap_or_default()
        .into_iter()
        .filter(|row| {
            let hay = format!(
                "{} {} {} {} {}",
                row.reference(),
                row.title,
                row.summary,
                row.landed,
                row.requests_text
            );
            matches_text(&hay)
        })
        .map(|row| {
            json!({
                "ref": row.reference(),
                "number": row.number,
                "title": row.title,
                "summary": row.summary,
                "landed": row.landed,
                "requestsText": row.requests_text,
                "createdAt": row.created_at,
                "finishedAt": row.finished_at,
                "date": short_day_label(&row.finished_at),
                "archived": true,
            })
        })
        .collect();
    json!({
        "query": query.trim(),
        "items": live,
        "archived": archived,
    })
}

/// Shared Q-tag conflict tracker passed across work-item, to-do, and Live page moves so a tag
/// stays unchanged when free on the destination and remaps consistently everywhere when colliding.
/// Tags already accepted in the same batch (`assigned`) return their accepted name on repeat
/// lookups (for example when a mirrored chat ask and its Live page share `Q10`).
#[derive(Debug, Default)]
pub struct TransferTagState {
    pub taken: HashSet<String>,
    pub floor: u64,
    pub remap: HashMap<String, String>,
    assigned: HashMap<String, String>,
}

impl TransferTagState {
    /// Parses `Q12` / `q12` into `12`.
    pub fn parse_q_number(tag: &str) -> Option<u64> {
        tag.trim()
            .strip_prefix(['Q', 'q'])
            .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|d| d.parse().ok())
    }

    /// Reserves `tag` on the destination: keeps it verbatim when free (or already accepted in this
    /// batch), or assigns a single fresh `Q<n>` above `floor` when it collides with a pre-existing
    /// destination tag.
    pub fn assign(&mut self, raw: &str) -> String {
        let trimmed = raw.trim();
        let Some(num) = Self::parse_q_number(trimmed) else {
            return trimmed.to_string();
        };
        let upper = format!("Q{num}");
        if let Some(existing) = self.assigned.get(&upper) {
            return existing.clone();
        }
        if !self.taken.contains(&upper) {
            self.taken.insert(upper.clone());
            self.assigned.insert(upper.clone(), upper.clone());
            self.floor = self.floor.max(num);
            return upper;
        }
        let fresh = self.fresh();
        self.assigned.insert(upper.clone(), fresh.clone());
        self.remap.insert(upper, fresh.clone());
        fresh
    }

    /// Answers `raw` with `known` from now on: the destination asks that very question already.
    pub fn same_as(&mut self, raw: &str, known: &str) {
        let Some(num) = Self::parse_q_number(raw) else {
            return;
        };
        let upper = format!("Q{num}");
        if upper == known {
            self.remap.remove(&upper);
        } else {
            self.remap.insert(upper.clone(), known.to_string());
        }
        self.assigned.insert(upper, known.to_string());
    }

    /// Reserves the next free `Q<n>`, for a question that has no tag yet.
    pub fn fresh(&mut self) -> String {
        loop {
            self.floor = self.floor.saturating_add(1);
            let candidate = format!("Q{}", self.floor);
            if self.taken.insert(candidate.clone()) {
                return candidate;
            }
        }
    }
}

/// Summary returned by [`transfer_items_with_options`], including number mapping for callers such
/// as `coordinator import` that also remap thread references and status cards.
#[derive(Debug, Default)]
pub struct TransferOutcome {
    pub transferred: Vec<Value>,
    pub num_map: HashMap<i64, i64>,
    pub request_map: HashMap<i64, i64>,
    pub attached_threads: HashSet<(String, String, String)>,
    pub numbers_preserved: bool,
    pub item_outcomes_moved: usize,
    pub item_outcomes_skipped: usize,
}

fn push_bounded_history(history: &mut Vec<WorkEvent>, event: WorkEvent) {
    history.push(event);
    if history.len() > HISTORY_KEEP {
        let drop_count = history.len() - HISTORY_KEEP;
        history.drain(..drop_count);
    }
}

/// Transfers real `WorkItem` rows (with waits, steps, links, requests, asks, and threads) from
/// `source_key` to `dest_key` during a coordinator handover. Source items are marked dropped with
/// waits cleared, open asks withdrawn, threads detached, and a transfer audit event so they never
/// duplicate or resurface as delivered.
pub fn transfer_items(
    db: &Connection,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    refs: &[String],
    all_open: bool,
    now: &str,
) -> Result<Value, DomainStateError> {
    if source_key == dest_key {
        return Err(bad(
            "Source and destination coordinators are the same session.",
        ));
    }
    // Fast-path WAL check: when transferring `--all-open` from a coordinator with nothing
    // transferable, avoid acquiring `session_needs_you::write_lock()` and `BEGIN IMMEDIATE`.
    if all_open {
        let has_eligible = list_work_items(db, source_key)?.iter().any(|item| {
            if item.dropped_at.is_some() {
                return false;
            }
            let has_open_ask = item.asks.iter().any(|ask| ask.is_open());
            if item.for_thread && !has_open_ask {
                return false;
            }
            (item.finished_at.is_none() && item.status != "finished") || has_open_ask
        });
        if !has_eligible {
            return Ok(json!({
                "from": source_key.1,
                "to": dest_key.1,
                "transferred": [],
            }));
        }
    }
    // Canonical lock order: session_needs_you::write_lock() before SQLite BEGIN IMMEDIATE.
    debug_assert!(
        db.is_autocommit(),
        "transfer_items must acquire session_needs_you::write_lock() before BEGIN IMMEDIATE"
    );
    let ny_lock = crate::session_needs_you::write_lock();
    let outcome = super::playbook::in_write_transaction(db, |db| {
        let mut tag_state = TransferTagState::default();
        for item in list_work_items(db, dest_key)? {
            for ask in &item.asks {
                if let Some(num) = TransferTagState::parse_q_number(&ask.tag) {
                    tag_state.taken.insert(format!("Q{num}"));
                    tag_state.floor = tag_state.floor.max(num);
                }
            }
        }
        for todo_tag in crate::session_needs_you::todo_tags(db, dest_key) {
            if let Some(num) = TransferTagState::parse_q_number(&todo_tag) {
                tag_state.taken.insert(format!("Q{num}"));
                tag_state.floor = tag_state.floor.max(num);
            }
        }
        tag_state.floor = tag_state
            .floor
            .max(crate::session_needs_you::highest_tag(db, dest_key));
        let outcome = transfer_items_with_options(
            db,
            source_key,
            dest_key,
            refs,
            all_open,
            false,
            &mut tag_state,
            now,
        )?;
        if !outcome.transferred.is_empty() && tag_state.floor > 0 {
            let _ =
                crate::session_needs_you::hold_tags_locked(db, dest_key, tag_state.floor, &ny_lock);
        }
        Ok(outcome)
    })?;
    drop(ny_lock);
    if !outcome.transferred.is_empty() {
        after_work_items_committed(db, &[source_key, dest_key]);
    }
    Ok(json!({
        "from": source_key.1,
        "to": dest_key.1,
        "transferred": outcome.transferred,
    }))
}

#[allow(clippy::too_many_arguments)]
pub fn transfer_items_with_options(
    db: &Connection,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    refs: &[String],
    all_open: bool,
    dry_run: bool,
    tag_state: &mut TransferTagState,
    now: &str,
) -> Result<TransferOutcome, DomainStateError> {
    transfer_items_with_exclusions(
        db,
        source_key,
        dest_key,
        refs,
        all_open,
        dry_run,
        &HashSet::new(),
        tag_state,
        now,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn transfer_items_with_exclusions(
    db: &Connection,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    refs: &[String],
    all_open: bool,
    dry_run: bool,
    exclude_numbers: &HashSet<i64>,
    tag_state: &mut TransferTagState,
    now: &str,
) -> Result<TransferOutcome, DomainStateError> {
    transfer_items_with_exclusions_and_numbers(
        db,
        source_key,
        dest_key,
        refs,
        all_open,
        dry_run,
        exclude_numbers,
        tag_state,
        now,
        false,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn transfer_items_with_exclusions_and_numbers(
    db: &Connection,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    refs: &[String],
    all_open: bool,
    dry_run: bool,
    exclude_numbers: &HashSet<i64>,
    tag_state: &mut TransferTagState,
    now: &str,
    preserve_numbers: bool,
    carry_outcomes: bool,
) -> Result<TransferOutcome, DomainStateError> {
    if source_key == dest_key {
        return Err(bad(
            "Source and destination coordinators are the same session.",
        ));
    }
    if dry_run {
        return transfer_items_with_exclusions_inner(
            db,
            source_key,
            dest_key,
            refs,
            all_open,
            true,
            exclude_numbers,
            tag_state,
            now,
            preserve_numbers,
            carry_outcomes,
        );
    }
    let outer_autocommit = db.is_autocommit();
    let outcome = super::playbook::in_write_transaction(db, |db| {
        transfer_items_with_exclusions_inner(
            db,
            source_key,
            dest_key,
            refs,
            all_open,
            false,
            exclude_numbers,
            tag_state,
            now,
            preserve_numbers,
            carry_outcomes,
        )
    })?;
    if outer_autocommit && !outcome.transferred.is_empty() {
        after_work_items_committed(db, &[source_key, dest_key]);
    }
    Ok(outcome)
}

#[allow(clippy::too_many_arguments)]
fn transfer_items_with_exclusions_inner(
    db: &Connection,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    refs: &[String],
    all_open: bool,
    dry_run: bool,
    exclude_numbers: &HashSet<i64>,
    tag_state: &mut TransferTagState,
    now: &str,
    preserve_numbers: bool,
    carry_outcomes: bool,
) -> Result<TransferOutcome, DomainStateError> {
    let source_items = list_work_items(db, source_key)?;
    let source_by_num: HashMap<i64, &WorkItem> = source_items
        .iter()
        .map(|item| (item.number, item))
        .collect();
    let selected: Vec<WorkItem> = if all_open {
        source_items
            .iter()
            .filter(|item| {
                if item.dropped_at.is_some() || exclude_numbers.contains(&item.number) {
                    return false;
                }
                let has_open_ask = item.asks.iter().any(|ask| ask.is_open());
                if item.for_thread && !has_open_ask {
                    return false;
                }
                (item.finished_at.is_none() && item.status != "finished") || has_open_ask
            })
            .cloned()
            .collect()
    } else {
        if refs.is_empty() {
            return Err(bad(
                "Name the items to transfer (W1 W2 ...) or pass --all-open.",
            ));
        }
        let mut wanted = Vec::new();
        for raw in refs {
            let num = item_number_of(raw)
                .ok_or_else(|| bad(format!("{raw} is not a work item reference (W<n>).")))?;
            let found = source_by_num.get(&num).copied().cloned().ok_or_else(|| {
                bad(format!(
                    "Source coordinator {} has no item W{num}.",
                    source_key.1
                ))
            })?;
            if found.dropped_at.is_some() {
                return Err(bad(format!("W{num} on {} was dropped.", source_key.1)));
            }
            if !wanted
                .iter()
                .any(|existing: &WorkItem| existing.number == num)
            {
                wanted.push(found);
            }
        }
        wanted
    };
    let source_max_number = if preserve_numbers {
        super::work::max_work_item_number(db, source_key)?
    } else {
        0
    };
    if selected.is_empty() {
        if preserve_numbers && !dry_run && source_max_number > 0 {
            super::work::raise_work_number_floor(db, dest_key, source_max_number)?;
        }
        return Ok(TransferOutcome {
            numbers_preserved: preserve_numbers,
            ..TransferOutcome::default()
        });
    }

    let source_requests: HashMap<i64, UserRequest> = list_user_requests(db, source_key)?
        .into_iter()
        .map(|req| (req.number, req))
        .collect();
    let max_table_req: i64 = db
        .query_row(
            "SELECT COALESCE(MAX(requestNumber), 0) FROM coordinator_user_requests \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2",
            params![dest_key.0, dest_key.1],
            |row| row.get(0),
        )
        .map_err(sql_error)?;
    // CDXC:Coordinators 2026-12-12 DECISION (Q1104 `import-hygiene-and-r-remap`):
    // Reserve past BOTH `coordinator_user_requests` and any `R<n>` already referenced on
    // destination work items so transferred requests never collide with destination R# numbers.
    let dest_existing_items = list_work_items(db, dest_key)?;
    let max_item_req: i64 = dest_existing_items
        .iter()
        .flat_map(|it| it.requests.iter())
        .filter_map(|r| request_number_of(&r.id))
        .max()
        .unwrap_or(0);
    let mut next_req_num: i64 = max_table_req.max(max_item_req) + 1;
    let mut next_num = next_item_number(db, dest_key)?;
    let mut dest_taken: HashSet<i64> = if preserve_numbers {
        let mut taken: HashSet<i64> = dest_existing_items.iter().map(|it| it.number).collect();
        taken.extend(super::active_pipeline::outcome_numbers(db, dest_key)?);
        for arch in list_archived_items(db, dest_key)? {
            taken.insert(arch.number);
        }
        taken
    } else {
        HashSet::new()
    };
    let mut num_map: HashMap<i64, i64> = HashMap::new();
    let mut numbers_preserved = preserve_numbers;
    for item in &selected {
        if preserve_numbers && !dest_taken.contains(&item.number) {
            dest_taken.insert(item.number);
            num_map.insert(item.number, item.number);
            next_num = next_num.max(item.number + 1);
        } else {
            if preserve_numbers {
                numbers_preserved = false;
            }
            while dest_taken.contains(&next_num) {
                next_num += 1;
            }
            dest_taken.insert(next_num);
            num_map.insert(item.number, next_num);
            next_num += 1;
        }
    }

    // Reserve/remap open ask Q-tags up front so `wait --on Q<n>` on sibling items remaps too.
    for item in &selected {
        for ask in &item.asks {
            if ask.is_open() && !ask.tag.trim().is_empty() {
                let _ = tag_state.assign(&ask.tag);
            }
        }
    }

    let mut request_map: HashMap<i64, i64> = HashMap::new();
    let mut unmatched_request_map: HashMap<String, i64> = HashMap::new();
    let mut attached_threads: HashSet<(String, String, String)> = HashSet::new();
    let mut transferred = Vec::new();
    let mut to_write: Vec<(WorkItem, WorkItem)> = Vec::with_capacity(selected.len());
    let mut new_requests: Vec<(i64, String, String)> = Vec::new();

    for mut src in selected {
        let old_ref = src.reference();
        let new_num = num_map[&src.number];
        let new_ref = format!("W{new_num}");
        let mut dest = src.clone();
        dest.number = new_num;
        // Remap parent link within the transferred batch; clear external/dangling parents so they
        // never attach to an unrelated item or create a cycle on the destination coordinator.
        dest.parent_number = dest
            .parent_number
            .and_then(|old_parent| num_map.get(&old_parent).copied())
            .filter(|&parent_new| parent_new != new_num);

        // Copy & remap linked user request ids (`R<old>` -> `R<new>`) so destination's own `R<n>`
        // requests are never falsely marked as linked. On a double transfer (`A -> B -> C`), an
        // item's stale `R<n>` number can collide with an unrelated `R<n>` row on `B`: verify that
        // `source_req` actually matches `linked_req.text` before adopting it, drop unrelated
        // cross-wired orphan links, and key unmatched request allocations by normalized text so
        // distinct texts never overwrite each other.
        //
        // CDXC:Coordinators 2026-12-12 DECISION (Q4 `fix-r41-transfer-bug`):
        // Moving W56 twice (G5a3u -> G6vgz -> G4xh5) matched G6vgz's unrelated R99 ("pinch to zoom
        // on macOS") by raw number alone and copied it into G4xh5 as R41 while keeping G5a3u's old
        // text on W56. Require text/token agreement with `source_req` before inheriting it.
        let item_tokens =
            super::later_hygiene::content_tokens(&format!("{} {}", dest.title, dest.now));
        let mut kept_requests = Vec::with_capacity(dest.requests.len());
        for mut linked_req in dest.requests {
            if let Some(old_r) = request_number_of(&linked_req.id) {
                let raw_source_req = source_requests.get(&old_r);
                let source_req = raw_source_req.filter(|src_row| {
                    let linked_trimmed = linked_req.text.trim();
                    if linked_trimmed.is_empty() {
                        return true;
                    }
                    let src_trimmed = src_row.text.trim();
                    if src_trimmed.eq_ignore_ascii_case(linked_trimmed) {
                        return true;
                    }
                    let linked_prefix: String = linked_trimmed.chars().take(48).collect();
                    let src_prefix: String = src_trimmed.chars().take(48).collect();
                    if linked_prefix.eq_ignore_ascii_case(&src_prefix) {
                        return true;
                    }
                    let linked_toks = super::later_hygiene::content_tokens(linked_trimmed);
                    let src_toks = super::later_hygiene::content_tokens(src_trimmed);
                    !linked_toks.is_empty() && linked_toks.intersection(&src_toks).next().is_some()
                });
                if source_req.is_none()
                    && !linked_req.text.trim().is_empty()
                    && !item_tokens.is_empty()
                {
                    let req_tokens = super::later_hygiene::content_tokens(&linked_req.text);
                    if !req_tokens.is_empty()
                        && item_tokens.intersection(&req_tokens).next().is_none()
                    {
                        continue;
                    }
                }
                let new_r = if let Some(src_row) = source_req {
                    *request_map.entry(old_r).or_insert_with(|| {
                        let assigned = next_req_num;
                        next_req_num += 1;
                        new_requests.push((
                            assigned,
                            src_row.text.clone(),
                            src_row.created_at.clone(),
                        ));
                        assigned
                    })
                } else {
                    let norm_key = linked_req
                        .text
                        .trim()
                        .to_ascii_lowercase()
                        .chars()
                        .take(120)
                        .collect::<String>();
                    let created_at = if linked_req.at.trim().is_empty() {
                        now.to_string()
                    } else {
                        linked_req.at.clone()
                    };
                    *unmatched_request_map.entry(norm_key).or_insert_with(|| {
                        let assigned = next_req_num;
                        next_req_num += 1;
                        new_requests.push((assigned, linked_req.text.clone(), created_at));
                        assigned
                    })
                };
                linked_req.id = format!("R{new_r}");
            }
            kept_requests.push(linked_req);
        }
        dest.requests = kept_requests;

        // Apply Q-tag preservation / collision remap to open asks.
        let mut ask_rows = Vec::new();
        for ask in &mut dest.asks {
            if ask.is_open() && !ask.tag.trim().is_empty() {
                let old_tag = ask.tag.trim().to_ascii_uppercase();
                let new_tag = tag_state
                    .remap
                    .get(&old_tag)
                    .cloned()
                    .unwrap_or_else(|| old_tag.clone());
                let remapped_from = (new_tag != old_tag).then_some(old_tag);
                ask.tag = new_tag.clone();
                ask_rows.push(json!({
                    "tag": new_tag,
                    "fromTag": remapped_from,
                    "text": ask.text,
                    "holds": ask.holds,
                }));
            }
        }

        // Remap W<old> and Q<old> waits; drop cross-batch waits whose source target already ended,
        // and namespace remaining external waits so they cannot match unrelated dest items.
        let mut kept_waits = Vec::with_capacity(dest.waits.len());
        for mut wait in dest.waits {
            let trimmed = wait.on.trim().to_string();
            if trimmed.starts_with(['W', 'w', 'B', 'b']) {
                if let Some(target_old) = item_number_of(&trimmed) {
                    if let Some(target_new) = num_map.get(&target_old) {
                        wait.on = format!("W{target_new}");
                        kept_waits.push(wait);
                    } else if source_by_num.get(&target_old).is_some_and(|t| {
                        t.dropped_at.is_some() || t.finished_at.is_some() || t.status == "finished"
                    }) {
                        continue;
                    } else {
                        wait.on = format!("{} (W{target_old})", source_key.1);
                        kept_waits.push(wait);
                    }
                    continue;
                }
            }
            if let Some(q_num) = TransferTagState::parse_q_number(&trimmed) {
                let upper = format!("Q{q_num}");
                if let Some(mapped) = tag_state.remap.get(&upper) {
                    wait.on = mapped.clone();
                }
            }
            kept_waits.push(wait);
        }
        dest.waits = kept_waits;

        for thread in &dest.threads {
            attached_threads.insert((
                thread.server_id.clone(),
                thread.project_id.clone(),
                thread.session_id.clone(),
            ));
        }

        let links_list = normalized_links(&dest);
        transferred.push(json!({
            "from": old_ref,
            "to": new_ref,
            "title": dest.title,
            "status": dest.status,
            "requests": dest.requests.len(),
            "steps": dest.steps.len(),
            "links": links_list.len(),
            "linkUrls": links_list,
            "asks": ask_rows,
            "threads": dest.threads.iter().map(|t| t.session_id.clone()).collect::<Vec<_>>(),
        }));

        if !dry_run {
            push_bounded_history(
                &mut dest.history,
                WorkEvent {
                    at: now.to_string(),
                    kind: "transfer".to_string(),
                    text: format!("Transferred from {} ({old_ref})", source_key.1),
                    status: dest.status.clone(),
                },
            );
            dest.updated_at = now.to_string();

            withdraw_open_asks(&mut src, now);
            src.dropped_at = Some(now.to_string());
            src.waits.clear();
            src.threads.clear();
            if src.status == "waiting" {
                src.status = "later".to_string();
            }
            push_bounded_history(
                &mut src.history,
                WorkEvent {
                    at: now.to_string(),
                    kind: "transfer".to_string(),
                    text: format!("Transferred to {} as {new_ref}", dest_key.1),
                    status: "dropped".to_string(),
                },
            );
            src.updated_at = now.to_string();
            to_write.push((dest, src));
        }
    }

    if !dry_run {
        db.execute_batch("SAVEPOINT coordinator_transfer_items")
            .map_err(sql_error)?;
        let write_result = (|| -> Result<(), DomainStateError> {
            for (req_num, text, created_at) in &new_requests {
                db.execute(
                    "INSERT INTO coordinator_user_requests \
                     (coordinatorProjectId, coordinatorSessionId, requestNumber, text, createdAt, skippedReason, skippedAt) \
                     VALUES (?1, ?2, ?3, ?4, ?5, '', NULL)",
                    params![dest_key.0, dest_key.1, req_num, text, created_at],
                )
                .map_err(sql_error)?;
            }
            for &old_r in request_map.keys() {
                db.execute(
                    "UPDATE coordinator_user_requests SET skippedReason = ?4, skippedAt = ?5 \
                     WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND requestNumber = ?3 AND skippedAt IS NULL",
                    params![
                        source_key.0,
                        source_key.1,
                        old_r,
                        format!("Transferred to {}", dest_key.1),
                        now
                    ],
                )
                .map_err(sql_error)?;
            }
            for (dest, src) in &to_write {
                insert_work_item_strict(db, dest_key, dest)?;
                write_work_item_row(db, source_key, src)?;
            }
            if preserve_numbers && source_max_number > 0 {
                super::work::raise_work_number_floor(db, dest_key, source_max_number)?;
            }
            Ok(())
        })();
        match write_result {
            Ok(()) => {
                db.execute_batch("RELEASE SAVEPOINT coordinator_transfer_items")
                    .map_err(sql_error)?;
            }
            Err(err) => {
                let _ = db.execute_batch(
                    "ROLLBACK TO SAVEPOINT coordinator_transfer_items; RELEASE SAVEPOINT coordinator_transfer_items",
                );
                return Err(err);
            }
        }
    }

    let (item_outcomes_moved, item_outcomes_skipped) =
        super::active_pipeline::copy_item_outcomes_for_handoff(
            db,
            source_key,
            dest_key,
            &num_map,
            carry_outcomes,
            dry_run,
        );

    Ok(TransferOutcome {
        transferred,
        num_map,
        request_map,
        attached_threads,
        numbers_preserved,
        item_outcomes_moved,
        item_outcomes_skipped,
    })
}

/// Restores open work items moved to `dest_key` back to `source_key` when an uncommitted handoff
/// is cancelled (`op: "cancel"`), inside the caller's write transaction.
/// Uses the persisted `dest_to_src` (`new_num -> old_num`) mapping from the handoff record (falling
/// back to history markers only if the mapping is empty) to restore exact original numbers,
/// `parent_number`, `W<n>` waits, `Q<n>` asks/waits (via `tag_remap`), and `R<n>` request links.
pub(crate) fn restore_transferred_items_on_cancel(
    db: &Connection,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    dest_to_src: &HashMap<i64, i64>,
    tag_remap: &HashMap<String, String>,
    now: &str,
) -> Result<usize, DomainStateError> {
    let dest_items = list_work_items(db, dest_key)?;
    let source_items = list_work_items(db, source_key)?;
    let source_by_num: HashMap<i64, WorkItem> =
        source_items.into_iter().map(|it| (it.number, it)).collect();
    let marker = format!("Transferred from {} (", source_key.1);
    let external_wait_prefix = format!("{} (", source_key.1);

    // Build effective reverse map (`dest_num -> orig_num`) from the persisted handoff map, always
    // filling any missing entries from history markers (e.g. a transfer started on 15.0.0 and
    // resumed on 15.1 where only newly transferred items are in `itemNumberMap`).
    let mut effective_map: HashMap<i64, i64> = dest_to_src.clone();
    for item in &dest_items {
        if item.dropped_at.is_some() {
            continue;
        }
        if let Some(orig_num) = item.history.iter().rev().find_map(|ev| {
            let rest = ev.text.strip_prefix(&marker)?;
            let old_ref = rest.strip_suffix(')')?;
            item_number_of(old_ref)
        }) {
            effective_map.entry(item.number).or_insert(orig_num);
        }
    }

    let mut restored = 0usize;
    for mut item in dest_items {
        if item.dropped_at.is_some() {
            continue;
        }
        let Some(&orig_num) = effective_map.get(&item.number) else {
            continue;
        };
        let dest_num = item.number;
        item.number = orig_num;
        item.dropped_at = None;
        item.updated_at = now.to_string();
        item.parent_number = item
            .parent_number
            .and_then(|parent_dest| effective_map.get(&parent_dest).copied())
            .filter(|&parent_orig| parent_orig != orig_num)
            .or_else(|| {
                source_by_num
                    .get(&orig_num)
                    .and_then(|orig_src| orig_src.parent_number)
                    .filter(|&parent_orig| parent_orig != orig_num)
            });
        if let Some(orig_src) = source_by_num.get(&orig_num) {
            item.requests = orig_src.requests.clone();
        }
        for ask in &mut item.asks {
            if ask.is_open() && !ask.tag.trim().is_empty() {
                let upper = ask.tag.trim().to_ascii_uppercase();
                if let Some(mapped) = tag_remap.get(&upper) {
                    ask.tag = mapped.clone();
                }
            }
        }
        for wait in &mut item.waits {
            let trimmed = wait.on.trim().to_string();
            if let Some(rest) = trimmed
                .strip_prefix(&external_wait_prefix)
                .and_then(|s| s.strip_suffix(')'))
            {
                if let Some(orig_w) = item_number_of(rest) {
                    wait.on = format!("W{orig_w}");
                    continue;
                }
            }
            if trimmed.starts_with(['W', 'w', 'B', 'b']) {
                if let Some(dest_w) = item_number_of(&trimmed) {
                    if let Some(&orig_w) = effective_map.get(&dest_w) {
                        wait.on = format!("W{orig_w}");
                    } else {
                        // Item created in the successor (not mapped from source): namespace it so
                        // it never points at an unrelated item on source.
                        wait.on = format!("{} (W{dest_w})", dest_key.1);
                    }
                    continue;
                }
            }
            if let Some(q_num) = TransferTagState::parse_q_number(&trimmed) {
                let upper = format!("Q{q_num}");
                if let Some(mapped) = tag_remap.get(&upper) {
                    wait.on = mapped.clone();
                }
            }
        }
        push_bounded_history(
            &mut item.history,
            WorkEvent {
                at: now.to_string(),
                kind: "transfer".to_string(),
                text: format!("Restored after handoff to {} was cancelled", dest_key.1),
                status: item.status.clone(),
            },
        );
        if source_by_num.contains_key(&orig_num) {
            write_work_item_row(db, source_key, &item)?;
        } else {
            insert_work_item_strict(db, source_key, &item)?;
        }
        db.execute(
            "DELETE FROM coordinator_work_items WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND itemNumber = ?3",
            params![dest_key.0, dest_key.1, dest_num],
        )
        .map_err(sql_error)?;
        restored += 1;
    }
    db.execute(
        "UPDATE coordinator_user_requests SET skippedReason = '', skippedAt = NULL \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND skippedReason = ?3",
        params![
            source_key.0,
            source_key.1,
            format!("Transferred to {}", dest_key.1)
        ],
    )
    .map_err(sql_error)?;
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wait follows `remap`: a number the question no longer goes by would never be answered.
    #[test]
    fn a_question_the_destination_already_asks_takes_its_number_back() {
        let mut tags = TransferTagState {
            taken: HashSet::from(["Q1".to_string()]),
            floor: 1,
            ..Default::default()
        };
        assert_eq!(tags.assign("Q1"), "Q2");
        tags.same_as("Q1", "Q1");
        assert_eq!(tags.assign("Q1"), "Q1");
        assert!(tags.remap.is_empty());
    }
}
