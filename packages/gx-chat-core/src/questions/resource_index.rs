//! The session's resource index: every question form, question page, plain page and chart the
//! whole conversation ever held, as small records gxserver keeps per session and sends the chat
//! (`resourceIndex` on its frames), so the Resources pill and list cover the conversation and not
//! only the transcript rows the chat has loaded.
//!
//! The chat derives the same things from its loaded rows (`transcript/open_questions.rs`,
//! `questions/content.rs`) and that stays authoritative for what it holds: an index record is
//! listed only for an id the loaded rows do not have (`questions/open_questions.rs`). gxserver builds
//! the records with the functions here, from the same parsers, so the two never read a block
//! differently.
//!
//! CDXC:SessionChat 2026-10-30 DECISION:
//! User: "i only see 42 resources here for your session but i have waaaay more can u please somehow remember the number?" and "i also want to be able to see any of the inline html files that were posted in a thread". The pill showed 42 because it counted only the rows the chat had loaded (the newest 300 messages, more as the reader scrolls up) while the conversation held several hundred forms and pages. gxserver now keeps a resource index per session, fed by the same incremental transcript read that counts open questions, stored in its own table so it survives restarts, compaction and a partly loaded chat, and backfilled once from the transcript off every UI path. A coordinator's index also lists the pages its threads posted (`ThreadRef`), resolved threads included.

use std::collections::{HashMap, HashSet};

use ghostex_gx_protocol::ChatMessage;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::transcript::open_questions::{Asker, AskerKind};
use crate::transcript::prose::prose_markdown;
use crate::transcript::question_forms::{finished_fences, is_questions_language, parse_form};

/// The thread a page was posted in, on an entry of a coordinator's index.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadRef {
    pub title: String,
    pub project_id: String,
    pub session_id: String,
}

/// One resource of a session, as gxserver stores it and the chat reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceEntry {
    /// The form's id, the page's id, or the chart's (`questions/content.rs` `chart_id`).
    pub id: String,
    /// `form` (Q&A), `page` (HTML) or `chart`.
    pub kind: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// When the reply holding it arrived (epoch ms), when the transcript says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<i64>,
    /// `waiting`, `answered`, `withdrawn`, or `other` for a page or chart that asks nothing.
    #[serde(default)]
    pub status: String,
    /// A page's address, which opens it where the reader's Open Ghostex pages in setting says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// A page's `"source"`, the file it was published from (server/src/ghostex_cli/show.rs
    /// `source_key`), so a star follows a newer version of it (`questions::later::starred_page_ids`).
    /// Absent on a page block printed before 2026-11-16 and on a record stored before then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Set on a page copied from a worker thread's own transcript into its coordinator's index
    /// (`session_chat_resources::thread_pages`). Kept `None` on coordinator-owned entries so
    /// `open_questions` never drops a coordinator's own page from Pings or Unanswered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<ThreadRef>,
    /// Worker thread that published this page directly into its coordinator's Inbox (Coordinators
    /// v2 `fromThread`). Separate from `thread` because the page belongs to the coordinator's own
    /// Inbox, even on older clients that only check `thread.is_none()`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_thread: Option<ThreadRef>,
    /// Where the reply that holds it starts in the transcript file (bytes), so gxserver can read
    /// that one reply back without reading the file (`readSessionChatResource`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    /// Where the message that answered it starts, when it is answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers_offset: Option<u64>,
    /// Where the next user message after the reply starts, which ends the reply's turn: a history
    /// page that ends there holds the whole turn (`questions/resource_modal.rs`, "Go to chat").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_end: Option<u64>,
    /// Set on a page no reply holds: a section the reader opened through a link on this session's
    /// published cover page, which answers to this session (the cover's page id;
    /// server/src/visual_pages/file_page.rs `page_for_cover_link`). The chat lists it like the
    /// cover's own card until it is answered or marked as read ([`add_linked_pages`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_from: Option<String>,
    /// A page that asks nothing and waits to be marked as read (`Asker::seen_only`), on a
    /// [`linked_from`](Self::linked_from) entry, whose block the chat never reads.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub awaits_seen: bool,
    /// Set on a page that fulfilled an explicit coming-page request (`start-thread --page`),
    /// preserved across same-file and `--replaces` republishes so Inbox `Statuses` sorts it above
    /// unrequested proof pages (`CDXC:Coordinators 2026-12-09`, W151 Q1059). Older clients ignore
    /// this optional field.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requested: bool,
    /// When the reader answered, marked seen, dismissed, or opened this resource (epoch ms), so
    /// Inbox `Recent` orders and retains rows by when the user handled them instead of when the
    /// agent originally posted them (`CDXC:Coordinators 2026-12-09`, W172). Older clients ignore
    /// this optional field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at_ms: Option<i64>,
}

/// The forms (`kind` `form`) or question pages (`page`) the index (the chat's `resourceIndex`)
/// records as settled, by id, with how: `answered` or `withdrawn`. The index reads the whole
/// conversation, so it settles a loaded question whose answer or withdrawal is outside the rows the
/// chat has loaded (a jump read's window ends at the question's turn, before its answer). Its
/// `answered` also counts answers waiting in the session's queue, as the pill does.
pub fn settled_by_index<'a>(index: &'a [Value], kind: &str) -> HashMap<&'a str, &'a str> {
    index
        .iter()
        .filter(|entry| entry.get("kind").and_then(Value::as_str) == Some(kind))
        .filter_map(|entry| {
            let status = entry.get("status").and_then(Value::as_str)?;
            let id = entry.get("id").and_then(Value::as_str)?;
            matches!(status, "answered" | "withdrawn").then_some((id, status))
        })
        .collect()
}

/// The session's resource index (`SessionState::resource_index`): gxserver's records as they came,
/// with what the chat reads from them worked out once per index rather than once per use.
///
/// CDXC:SessionChat 2026-11-08 WHY:
/// User: "ghostex app gets slower with time until it becomes super slow ... even pasting an image takes long". Every chat event assembles the document again, and the Resources pill, the forms and their sync asked the index about each form one at a time: each question rebuilt a map of the whole index (`settled_by_index`) or scanned it, and the records were re-read from JSON after comparing the whole index with the last one read. A coordinator chat with ~500 forms and an 800-record index spent most of the chat worker's time there (the worker sat at 100% in the user's app, and a pasted image waited behind it). The lookups are now built when the index changes and shared by every reader until it changes again; writing to the index through `DerefMut` drops them.
#[derive(Clone, Debug, Default)]
pub struct ResourceIndex {
    /// Shared, so a kept copy (`document::AssembleCache`) is the same records and compares by
    /// address; a write copies them first.
    entries: std::sync::Arc<Vec<Value>>,
    view: std::sync::OnceLock<std::sync::Arc<IndexView>>,
}

/// What the chat reads from a resource index, built once per index.
#[derive(Debug, Default)]
pub struct IndexView {
    /// `settled_by_index(index, "form")`, owned.
    forms: HashMap<String, &'static str>,
    /// `settled_by_index(index, "page")`, owned.
    pages: HashMap<String, &'static str>,
    /// The forms `answered_in_transcript` holds.
    forms_in_transcript: HashSet<String>,
    /// The records, read from JSON (an entry that does not read is left out).
    records: std::sync::Arc<Vec<ResourceEntry>>,
}

impl IndexView {
    fn new(index: &[Value]) -> Self {
        let settled = |kind: &str| -> HashMap<String, &'static str> {
            settled_by_index(index, kind)
                .into_iter()
                .map(|(id, status)| {
                    let status = if status == "answered" {
                        "answered"
                    } else {
                        "withdrawn"
                    };
                    (id.to_string(), status)
                })
                .collect()
        };
        let forms_in_transcript = index
            .iter()
            .filter(|entry| {
                entry.get("kind").and_then(Value::as_str) == Some("form")
                    && entry.get("status").and_then(Value::as_str) == Some("answered")
                    && entry.get("answersOffset").is_some_and(Value::is_u64)
            })
            .filter_map(|entry| entry.get("id").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        Self {
            forms: settled("form"),
            pages: settled("page"),
            forms_in_transcript,
            records: std::sync::Arc::new(
                index
                    .iter()
                    .filter_map(|value| serde_json::from_value(value.clone()).ok())
                    .collect(),
            ),
        }
    }

    /// The forms the index records answered or withdrawn, by id (`settled_by_index`).
    pub fn settled_forms(&self) -> &HashMap<String, &'static str> {
        &self.forms
    }

    /// The question pages the index records answered or withdrawn, by id (`settled_by_index`).
    pub fn settled_pages(&self) -> &HashMap<String, &'static str> {
        &self.pages
    }

    /// Whether the index records the form answered (`settled_by_index` says `answered`).
    pub fn form_answered(&self, id: &str) -> bool {
        self.forms.get(id) == Some(&"answered")
    }

    /// [`answered_in_transcript`] for this index.
    pub fn answered_in_transcript(&self, id: &str) -> bool {
        self.forms_in_transcript.contains(id)
    }

    /// The index's records.
    pub fn records(&self) -> &std::sync::Arc<Vec<ResourceEntry>> {
        &self.records
    }
}

impl ResourceIndex {
    /// The lookups for the index as it stands, built on first use after a change.
    pub fn view(&self) -> &IndexView {
        self.view
            .get_or_init(|| std::sync::Arc::new(IndexView::new(&self.entries)))
    }
}

impl From<Vec<Value>> for ResourceIndex {
    fn from(entries: Vec<Value>) -> Self {
        Self {
            entries: std::sync::Arc::new(entries),
            view: std::sync::OnceLock::new(),
        }
    }
}

/// The frame's own records, shared rather than copied (`ghostex_gx_protocol::shared::Shared`).
impl From<ghostex_gx_protocol::shared::Shared<Vec<Value>>> for ResourceIndex {
    fn from(entries: ghostex_gx_protocol::shared::Shared<Vec<Value>>) -> Self {
        Self {
            entries: entries.0,
            view: std::sync::OnceLock::new(),
        }
    }
}

impl ResourceIndex {
    /// Whether this index holds `entries`' own allocation.
    pub fn shares(&self, entries: &ghostex_gx_protocol::shared::Shared<Vec<Value>>) -> bool {
        std::sync::Arc::ptr_eq(&self.entries, &entries.0)
    }
}

impl PartialEq<ghostex_gx_protocol::shared::Shared<Vec<Value>>> for ResourceIndex {
    fn eq(&self, other: &ghostex_gx_protocol::shared::Shared<Vec<Value>>) -> bool {
        std::sync::Arc::ptr_eq(&self.entries, &other.0) || *self.entries == **other
    }
}

impl FromIterator<Value> for ResourceIndex {
    fn from_iter<I: IntoIterator<Item = Value>>(entries: I) -> Self {
        Vec::from_iter(entries).into()
    }
}

impl std::ops::Deref for ResourceIndex {
    type Target = Vec<Value>;

    fn deref(&self) -> &Vec<Value> {
        &self.entries
    }
}

impl std::ops::DerefMut for ResourceIndex {
    /// A write can change any record, so what was read from them goes.
    fn deref_mut(&mut self) -> &mut Vec<Value> {
        self.view = std::sync::OnceLock::new();
        std::sync::Arc::make_mut(&mut self.entries)
    }
}

impl PartialEq for ResourceIndex {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.entries, &other.entries) || self.entries == other.entries
    }
}

impl PartialEq<Vec<Value>> for ResourceIndex {
    fn eq(&self, other: &Vec<Value>) -> bool {
        *self.entries == *other
    }
}

/// Marks the loaded askers the index records as settled (`settled_by_index`): answered, or
/// withdrawn when the loaded rows do not say answered. The loaded rows can hold a question without
/// its answer (a jump read's window, a reload), and a Q-tag link, the ? pill and the Resources row
/// all read these marks, so a tag whose answer is outside the loaded rows reads answered, not amber.
pub fn settle_loaded(askers: &mut [Asker], index: &[Value]) {
    if index.is_empty() {
        return;
    }
    settle_loaded_by(askers, &IndexView::new(index));
}

/// [`settle_loaded`] with the index's lookups already built (`ResourceIndex::view`).
pub fn settle_loaded_by(askers: &mut [Asker], view: &IndexView) {
    for asker in askers.iter_mut() {
        let settled = match asker.kind {
            AskerKind::Form => &view.forms,
            AskerKind::Page => &view.pages,
        };
        match settled.get(asker.id.as_str()) {
            Some(&"answered") => asker.answered = true,
            Some(&"withdrawn") if !asker.answered => asker.obsolete = true,
            _ => {}
        }
    }
}

/// Adds the pages the index lists as opened through a link on this session's cover page
/// ([`ResourceEntry::linked_from`]) and still waiting, which no reply in the transcript holds, as
/// askers of the cover's reply (its Show in chat), so the dock, the counts and Mark as read list
/// them like the cover's own card.
///
/// CDXC:SessionChat 2026-11-21 DECISION:
/// User (Q4352, "A. Same publisher as the cover"): a section opened through a published cover's
/// link answers to the cover's agent, and waits in Needs you once opened until it is answered or
/// marked as read. gxserver lists it in the session's index from the first click (its session
/// learns of it no other way: no reply holds its card).
pub fn add_linked_pages(askers: &mut Vec<Asker>, view: &IndexView) {
    // When multiple waiting unpasted `published` entries share a `source` (same file republished
    // before retirement settles), lift only the newest one into `askers`.
    let mut newest_published_by_source: HashMap<&str, (i64, usize)> = HashMap::new();
    for (idx, entry) in view.records.iter().enumerate() {
        if entry.kind == "page"
            && entry.status == "waiting"
            && entry.linked_from.as_deref() == Some("published")
        {
            if let Some(src) = entry.source.as_deref().filter(|s| !s.is_empty()) {
                let rank = (entry.at_ms.unwrap_or(i64::MIN), idx);
                let slot = newest_published_by_source.entry(src).or_insert(rank);
                if rank > *slot {
                    *slot = rank;
                }
            }
        }
    }
    for (idx, entry) in view.records.iter().enumerate() {
        let Some(cover) = entry.linked_from.as_deref() else {
            continue;
        };
        if entry.kind != "page"
            || entry.status != "waiting"
            || askers.iter().any(|asker| asker.id == entry.id)
        {
            continue;
        }
        if cover == "published" {
            if let Some(src) = entry.source.as_deref().filter(|s| !s.is_empty()) {
                let rank = (entry.at_ms.unwrap_or(i64::MIN), idx);
                if newest_published_by_source
                    .get(src)
                    .is_some_and(|&best| best != rank)
                {
                    continue;
                }
            }
        }
        let message_id = askers
            .iter()
            .find(|asker| asker.id == cover)
            .map(|asker| asker.message_id.clone())
            .unwrap_or_default();
        // A page published and never pasted that asks nothing is a status even when its record
        // lacks the `awaitsSeen` mark, as gxserver counts it (`unpasted_published_pages`).
        //
        // CDXC:Coordinators 2026-12-06 WHY:
        // User, on the phone: "Even the status ones are showing me as ping." A page that asks
        // nothing reached the Inbox without the mark (a thread's page forwarded from a computer on
        // an older Ghostex, whose answer has no `awaitsSeen`, or a page published without it), so
        // it waited among the pings as "1 question" while gxserver left it out of the pink dot and
        // notified nothing. A cover's section keeps the mark alone: its index entry lists no tags.
        let seen_only = entry.awaits_seen || (cover == "published" && entry.tags.is_empty());
        askers.push(Asker {
            id: entry.id.clone(),
            kind: AskerKind::Page,
            message_id,
            tags: entry.tags.clone(),
            answered: false,
            obsolete: false,
            withdrawn: Vec::new(),
            keys: Vec::new(),
            skipped: Vec::new(),
            superseded: Vec::new(),
            inherited: false,
            seen_only,
            source: entry.source.clone(),
            replaced: false,
            said: Vec::new(),
            title: entry.title.clone(),
            at: entry.at_ms,
            prints: Vec::new(),
            rounds: Vec::new(),
            outside_answerers: Vec::new(),
            outside_answered_at: None,
        });
    }
}

/// Whether `id` is a published Live page auto-surfaced into Needs you because its card was never
/// pasted into the chat (`linkedFrom: "published"`, work-items review Card 2 & Q637).
pub fn is_unpasted_published(index: &ResourceIndex, id: &str) -> bool {
    index.view().records.iter().any(|entry| {
        entry.kind == "page" && entry.id == id && entry.linked_from.as_deref() == Some("published")
    })
}

/// Whether the index records the form's answers in the transcript itself (where its answers
/// message starts), not only in the queue: the answers can be read back by
/// `readSessionChatResource` and stay given whatever happens to the queue.
pub fn answered_in_transcript(index: &[Value], id: &str) -> bool {
    index.iter().any(|entry| {
        entry.get("id").and_then(Value::as_str) == Some(id)
            && entry.get("kind").and_then(Value::as_str) == Some("form")
            && entry.get("status").and_then(Value::as_str) == Some("answered")
            && entry.get("answersOffset").is_some_and(Value::is_u64)
    })
}

/// The resources one assistant reply holds, in order, with no status yet (`settle` decides it).
pub fn scan_message(message: &ChatMessage) -> Vec<ResourceEntry> {
    if message.role != ghostex_gx_protocol::ChatRole::Assistant {
        return Vec::new();
    }
    let markdown = prose_markdown(&message.blocks);
    let mut found = Vec::new();
    // One-click questions (answer links in the prose) ask as one-question forms, first, as
    // `transcript::open_questions::asker_entries` reads them.
    //
    // CDXC:SessionStatus 2026-11-08 WHY:
    // The sidebar's asking dot counts every one-click question in the whole conversation (gxserver
    // reads it all), but the chat's ? pill saw only those in the rows it had loaded, because the
    // index it reads for older questions listed fenced forms and pages alone. An unanswered one-click
    // question older than the loaded rows drew the pink dot with no ? pill to find it by. Listed
    // here, the pill counts and opens it (the Resources modal reads it back as a form,
    // `question_forms` includes one-click ones), and the two always agree.
    for question in crate::transcript::inline_answers::inline_questions(&markdown) {
        let form = question.form();
        found.push(ResourceEntry {
            id: form.id,
            kind: "form".to_string(),
            title: question.question.clone(),
            tags: vec![question.tag.clone()],
            at_ms: message.timestamp,
            offset: message.byte_offset,
            ..ResourceEntry::default()
        });
    }
    if !markdown.contains("```") && !markdown.contains("~~~") {
        return found;
    }
    for (language, body) in finished_fences(&markdown) {
        let entry = if is_questions_language(&language) {
            let form = parse_form(&body);
            if !form.error.is_empty() || form.questions.is_empty() {
                continue;
            }
            let mut tags: Vec<String> = Vec::new();
            for tag in form.questions.iter().map(|question| question.tag.as_str()) {
                if !tag.is_empty() && !tags.iter().any(|known| known.eq_ignore_ascii_case(tag)) {
                    tags.push(tag.to_string());
                }
            }
            let title = form
                .questions
                .iter()
                .map(|question| question.title.trim())
                .find(|title| !title.is_empty())
                .unwrap_or(form.title.trim())
                .to_string();
            ResourceEntry {
                id: form.id,
                kind: "form".to_string(),
                title,
                tags,
                ..ResourceEntry::default()
            }
        } else if ghostex_gx_visual::is_visual_language(&language) {
            if let Some(page) = ghostex_gx_visual::page_reference(&body) {
                let id = page.page_id().map_or(page.url.clone(), str::to_string);
                ResourceEntry {
                    id,
                    kind: "page".to_string(),
                    title: page.title.trim().to_string(),
                    tags: page.questions.clone().unwrap_or_default(),
                    url: Some(page.url.clone()),
                    source: page.source.clone(),
                    awaits_seen: page.questions.is_none() && page.awaits_seen,
                    ..ResourceEntry::default()
                }
            } else {
                ResourceEntry {
                    id: crate::questions::content::chart_id(&body),
                    kind: "chart".to_string(),
                    title: ghostex_gx_visual::drawing_title(&body)
                        .flatten()
                        .unwrap_or_default(),
                    ..ResourceEntry::default()
                }
            }
        } else {
            continue;
        };
        found.push(ResourceEntry {
            at_ms: message.timestamp,
            offset: message.byte_offset,
            ..entry
        });
    }
    found
}

/// Adds `more` to `entries`, each id once (the first one wins, as the askers' dedupe does).
pub fn append_unique(entries: &mut Vec<ResourceEntry>, more: Vec<ResourceEntry>) {
    let mut known: HashSet<String> = entries.iter().map(|entry| entry.id.clone()).collect();
    for entry in more {
        if known.insert(entry.id.clone()) {
            entries.push(entry);
        }
    }
}

/// Decides one entry's status from the settled askers (`transcript::open_questions::settle_askers`,
/// with the inherited ones marked): a form or question page is `waiting`, `answered` or
/// `withdrawn`; a page that asks nothing and a chart are `other`. Returns `None` when the entry's
/// asker was inherited from a parent session and should be dropped.
pub fn settled_status(entry: &ResourceEntry, askers: &[Asker]) -> Option<&'static str> {
    let asks = entry.kind == "form" || (entry.kind == "page" && !entry.tags.is_empty());
    let asker = askers
        .iter()
        .find(|asker| asker.id == entry.id)
        .filter(|asker| {
            matches!(
                (&asker.kind, entry.kind.as_str()),
                (AskerKind::Form, "form") | (AskerKind::Page, "page")
            )
        });
    match (asks, asker) {
        (_, Some(asker)) if asker.inherited => None,
        (_, Some(asker)) => Some(if asker.answered {
            "answered"
        } else if asker.obsolete {
            "withdrawn"
        } else {
            "waiting"
        }),
        (true, None) => Some("answered"),
        (false, None) => Some("other"),
    }
}

/// Decides each entry's status from the settled askers (`transcript::open_questions::settle_askers`,
/// with the inherited ones marked): a form or question page is `waiting`, `answered` or
/// `withdrawn`; a page that asks nothing and a chart are `other`. An entry whose asker was
/// inherited from a parent session is dropped.
pub fn settle(entries: Vec<ResourceEntry>, askers: &[Asker]) -> Vec<ResourceEntry> {
    entries
        .into_iter()
        .filter_map(|mut entry| {
            entry.status = settled_status(&entry, askers)?.to_string();
            Some(entry)
        })
        .collect()
}

/// Merges a session's stored entries with the ones just read: an id read again takes the new
/// record (its status may have moved), an id the read no longer finds (the transcript was
/// compacted or rewritten) keeps its stored record, and the newest `limit` survive.
pub fn merge(
    stored: Vec<ResourceEntry>,
    read: Vec<ResourceEntry>,
    limit: usize,
) -> Vec<ResourceEntry> {
    let fresh: HashSet<&str> = read.iter().map(|entry| entry.id.as_str()).collect();
    let mut merged: Vec<ResourceEntry> = stored
        .into_iter()
        .filter(|entry| !fresh.contains(entry.id.as_str()))
        .collect();
    merged.extend(read);
    merged.sort_by_key(|entry| entry.at_ms.unwrap_or(i64::MIN));
    if merged.len() > limit {
        merged.drain(..merged.len() - limit);
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ChatRow;
    use crate::transcript::open_questions::{asker_entries, settle_askers, Found};

    fn reply_message(id: &str, at: i64, text: &str) -> ChatMessage {
        serde_json::from_value(serde_json::json!({
            "id": id, "role": "assistant", "source": "transcript", "timestamp": at,
            "blocks": [{"type": "text", "text": text}],
        }))
        .unwrap()
    }

    fn reply(id: &str, at: i64, text: &str) -> crate::state::ChatRow {
        std::sync::Arc::new(reply_message(id, at, text))
    }

    fn form(tag: &str, title: &str) -> String {
        format!(
            "```questions\n{{\"title\":\"{title}\",\"questions\":[{{\"tag\":\"{tag}\",\"title\":\"{title}?\",\"choices\":[\"A\",\"B\"]}}]}}\n```"
        )
    }

    const PAGE: &str = "```visual\n{\"page\":{\"title\":\"Notes\",\"url\":\"http://127.0.0.1:1/visual/0123456789abcdef0123456789abcdef\"}}\n```";
    const CHART: &str = "```visual\n{\"title\":\"Runs\",\"rows\":[{\"stats\":[{\"label\":\"Passed\",\"value\":3}]}]}\n```";

    fn index(messages: &[ChatRow], answered: &[String]) -> Vec<ResourceEntry> {
        let mut entries = Vec::new();
        let mut found: Vec<Found> = Vec::new();
        for message in messages {
            append_unique(&mut entries, scan_message(message));
            found.extend(asker_entries(std::iter::once(&**message), &found));
        }
        settle(entries, &settle_askers(&found, answered))
    }

    #[test]
    fn a_reply_yields_its_forms_pages_and_charts_with_what_opens_them() {
        let messages = [reply(
            "m1",
            1_000,
            &format!("{}\n{PAGE}\n{CHART}", form("Q1", "Pick")),
        )];
        let entries = index(&messages, &[]);
        let kinds: Vec<(&str, &str)> = entries
            .iter()
            .map(|entry| (entry.kind.as_str(), entry.status.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [("form", "waiting"), ("page", "other"), ("chart", "other")]
        );
        assert_eq!(entries[0].tags, ["Q1"]);
        assert_eq!(entries[1].title, "Notes");
        assert!(entries[1]
            .url
            .as_deref()
            .is_some_and(|url| url.contains("/visual/")));
        assert_eq!(entries[2].title, "Runs");
        assert!(entries.iter().all(|entry| entry.at_ms == Some(1_000)));
    }

    #[test]
    fn statuses_follow_answers_and_withdrawals() {
        let withdraw = "```questions\n{\"withdraw\":[\"Q2\"]}\n```";
        let messages = [
            reply("m1", 1, &form("Q1", "One")),
            reply("m2", 2, &form("Q2", "Two")),
            reply("m3", 3, &form("Q3", "Three")),
            reply("m4", 4, withdraw),
        ];
        let one = index(&messages, &[]);
        let id = |tag: &str| {
            one.iter()
                .find(|entry| entry.tags == [tag])
                .map(|entry| entry.id.clone())
                .unwrap()
        };
        let status = |entries: &[ResourceEntry], tag: &str| {
            entries
                .iter()
                .find(|entry| entry.tags == [tag])
                .unwrap()
                .status
                .clone()
        };
        assert_eq!(status(&one, "Q1"), "waiting");
        assert_eq!(status(&one, "Q2"), "withdrawn");
        let answered = index(&messages, &[id("Q1")]);
        assert_eq!(status(&answered, "Q1"), "answered");
        assert_eq!(status(&answered, "Q3"), "waiting");
    }

    /// A Q-tag whose form's answer or withdrawal is outside the loaded rows reads as the index
    /// records it, not open.
    #[test]
    fn tags_read_what_the_index_records() {
        use crate::transcript::open_questions::{askers, linkable_tags, TagState};
        let messages = [
            reply("m1", 1, &form("Q1", "One")),
            reply("m2", 2, &form("Q2", "Two")),
            reply("m3", 3, &form("Q3", "Three")),
        ];
        let mut loaded = askers(&messages, &[]);
        let states = |askers: &[Asker]| -> Vec<TagState> {
            linkable_tags(askers)
                .into_iter()
                .map(|tag| tag.state)
                .collect()
        };
        assert_eq!(states(&loaded), [TagState::Open; 3]);
        let entry = |at: usize, status: &str| serde_json::json!({"id": loaded[at].id, "kind": "form", "status": status});
        let recorded = vec![entry(0, "answered"), entry(1, "withdrawn")];
        settle_loaded(&mut loaded, &recorded);
        assert_eq!(
            states(&loaded),
            [TagState::Answered, TagState::Withdrawn, TagState::Open]
        );
    }

    #[test]
    fn the_same_id_is_listed_once() {
        let messages = [reply("m1", 1, CHART), reply("m2", 2, CHART)];
        assert_eq!(index(&messages, &[]).len(), 1);
    }

    #[test]
    fn a_merge_keeps_what_a_compacted_transcript_no_longer_holds() {
        let old = ResourceEntry {
            id: "old".into(),
            kind: "form".into(),
            status: "waiting".into(),
            at_ms: Some(1),
            ..ResourceEntry::default()
        };
        let moved = ResourceEntry {
            status: "answered".into(),
            ..old.clone()
        };
        let new = ResourceEntry {
            id: "new".into(),
            at_ms: Some(5),
            ..old.clone()
        };
        // The transcript was rewritten: it lost `old` and holds `new`.
        let merged = merge(vec![old.clone()], vec![new.clone()], 10);
        assert_eq!(
            merged.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["old", "new"]
        );
        // An id read again takes the new status.
        let merged = merge(vec![old], vec![moved], 10);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].status, "answered");
        // The newest `limit` survive.
        let many: Vec<ResourceEntry> = (0..5)
            .map(|n| ResourceEntry {
                id: n.to_string(),
                at_ms: Some(n),
                ..new.clone()
            })
            .collect();
        let kept = merge(Vec::new(), many, 2);
        assert_eq!(
            kept.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["3", "4"]
        );
    }

    /// A measurement, not a check: `GX_COUNT_JSONL=<claude transcript> cargo test --release
    /// -- --ignored count_a_claude_transcript --nocapture` streams a Claude transcript (never held
    /// whole in memory) and prints what the resource index would hold for it.
    #[test]
    #[ignore]
    fn count_a_claude_transcript() {
        use std::io::BufRead;
        let Ok(path) = std::env::var("GX_COUNT_JSONL") else {
            return;
        };
        let reader = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(path).unwrap());
        let mut entries: Vec<ResourceEntry> = Vec::new();
        let mut found: Vec<Found> = Vec::new();
        let mut answered: Vec<String> = Vec::new();
        let (mut lines, mut replies) = (0u64, 0u64);
        for line in reader.lines() {
            let Ok(line) = line else { continue };
            lines += 1;
            let asks = line.contains("```") || line.contains("~~~");
            let answers = line.contains("ghostex-page-answers");
            if !(asks || answers) {
                continue;
            }
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            let role = value["type"].as_str().unwrap_or_default();
            let text: String = value["message"]["content"]
                .as_array()
                .map(|blocks| {
                    blocks
                        .iter()
                        .filter_map(|block| block["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n\n")
                })
                .or_else(|| value["message"]["content"].as_str().map(str::to_string))
                .unwrap_or_default();
            if role == "user" {
                answered.extend(crate::transcript::page_answers::answers_page_ids(&text));
                continue;
            }
            if role != "assistant" {
                continue;
            }
            replies += 1;
            let message = reply(&format!("m{lines}"), lines as i64, &text);
            append_unique(&mut entries, scan_message(&message));
            found.extend(asker_entries(std::iter::once(&*message), &found));
        }
        let index = settle(entries, &settle_askers(&found, &answered));
        let count = |kind: &str, status: &str| {
            index
                .iter()
                .filter(|e| e.kind == kind && (status.is_empty() || e.status == status))
                .count()
        };
        eprintln!(
            "lines {lines}, replies with fences {replies}: {} resources = {} forms ({} waiting, {} answered, {} withdrawn) + {} pages ({} ask) + {} charts",
            index.len(), count("form", ""), count("form", "waiting"), count("form", "answered"), count("form", "withdrawn"),
            count("page", ""), index.iter().filter(|e| e.kind == "page" && !e.tags.is_empty()).count(), count("chart", ""),
        );
    }
}
