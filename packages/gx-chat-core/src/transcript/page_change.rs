//! Change requests a reader sent for an agent's Live page ("Ask for changes…"), as gxserver
//! delivers them to the owning agent or coordinator:
//!
//! ```text
//! <ghostex-page-change page="<32 hex id>" title="Pricing options">
//! {
//!   "change": "Make option B clearer and add pricing",
//!   "picked so far": { "Q1": "A" }
//! }
//! Publish the new version with: ghostex show <file.html> --replaces <32 hex id>
//! Keep the picks above where the new page asks the same question.
//! </ghostex-page-change>
//! ```
//!
//! The agent still receives the full tag untouched. Every human-facing surface (chat bubbles on
//! desktop, web and phone, Quiet View, Inbox previews, queued prompts, Sent History, minimap,
//! notifications, chat search and sidebar previews) parses the envelope here so the reader sees
//! their own words plus a quiet chip or line naming the page.
//!
//! Cards sent on their own (`page_card.rs`) are read here too, so every one of those surfaces shows
//! them the same way.
//!
//! A card's answer (`card_reply.rs`) is read here for the same reason.
//!
//! CDXC:LivePages 2026-12-22 SEE-ALSO:
//! The envelope is written by server/src/visual_pages/user_actions.rs; the quiet page chip is
//! drawn by apps/desktop/src/app/native_chat/transcript.rs (+ user_message_look.rs,
//! being_built_panel.rs) and on the phone by
//! apps/mobile/app/src/chat/native/transcript/MessageRow.tsx (+ BeingBuilt.tsx).

use serde_json::{json, Value};

use crate::questions::form_links::plain_words;
use crate::transcript::jsstr::js_trim;
use crate::transcript::{card_reply, page_card};

const OPEN: &str = "<ghostex-page-change";
const CLOSE: &str = "</ghostex-page-change>";
const WITHDRAWN_OPEN: &str = "<ghostex-page-withdrawn";
const WITHDRAWN_CLOSE: &str = "</ghostex-page-withdrawn>";

/// One change request on a Live page, as its message carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageChange {
    pub page_id: String,
    pub title: String,
    /// The user's own requested changes (extracted from JSON `"change"` or plain fallback).
    pub note: String,
    /// How many draft picks were included under `"picked so far"`.
    pub picked_count: usize,
    /// Set when this is not a change request but cards of the page sent on their own
    /// (`page_card.rs`); `note` is then what they say.
    pub cards: Option<page_card::SentCards>,
    /// Set when this is an answer to a card (`card_reply.rs`): `title` is the card's, empty when
    /// the message names only its tag, and `page_id` is empty unless the card is a Live page.
    pub reply: Option<card_reply::CardReply>,
}

pub(super) fn attribute(head: &str, name: &str) -> Option<String> {
    let start = head.find(&format!("{name}=\""))? + name.len() + 2;
    let end = head[start..].find('"')? + start;
    Some(
        head[start..end]
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

pub(super) fn is_page_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Finds the closing tag (`</ghostex-page-change>`) starting from `body_start`, skipping past any
/// closing-tag text embedded inside the leading JSON payload so user notes mentioning the tag
/// cannot end the envelope early.
fn find_envelope_close(text: &str, body_start: usize, close: &str) -> Option<usize> {
    let tail = &text[body_start..];
    let first_non_ws = tail.trim_start();
    if first_non_ws.starts_with('{') {
        let mut stream = serde_json::Deserializer::from_str(first_non_ws).into_iter::<Value>();
        if let Some(Ok(_)) = stream.next() {
            let offset = text.len() - first_non_ws.len() + stream.byte_offset();
            if let Some(rel) = text[offset..].find(close) {
                return Some(offset + rel);
            }
        }
    }
    tail.find(close).map(|rel| body_start + rel)
}

/// Whether `text` holds an envelope this module reads.
fn has_envelope(text: &str) -> bool {
    text.contains(OPEN) || text.contains(page_card::OPEN) || card_reply::read(text).is_some()
}

/// Every envelope in `text` in document order. One inside another's JSON (a note that quotes the
/// tag) belongs to the outer one.
fn scan_page_change_spans(text: &str) -> Vec<(usize, usize, PageChange)> {
    let mut found = scan_spans(text, OPEN, CLOSE, parse_page_change);
    found.extend(scan_spans(
        text,
        page_card::OPEN,
        page_card::CLOSE,
        page_card::parse_page_card,
    ));
    found.sort_by_key(|(open, ..)| *open);
    let mut end = 0usize;
    found.retain(|(open, close, _)| {
        let outside = *open >= end;
        if outside {
            end = *close;
        }
        outside
    });
    found
}

fn scan_spans(
    text: &str,
    open_tag: &str,
    close_tag: &str,
    parse: impl Fn(&str) -> Option<PageChange>,
) -> Vec<(usize, usize, PageChange)> {
    let mut found = Vec::new();
    let mut scan = 0usize;
    while let Some(rel_open) = text[scan..].find(open_tag) {
        let open = scan + rel_open;
        let after_open = &text[open + open_tag.len()..];
        if !after_open
            .chars()
            .next()
            .is_some_and(|ch| ch.is_whitespace() || ch == '>')
        {
            scan = open + open_tag.len();
            continue;
        }
        let Some(head_rel_end) = after_open.find('>') else {
            break;
        };
        let head = &after_open[..head_rel_end];
        if head.contains('<') {
            scan = open + open_tag.len();
            continue;
        }
        let body_start = open + open_tag.len() + head_rel_end + 1;
        let Some(close_start) = find_envelope_close(text, body_start, close_tag) else {
            break;
        };
        let close = close_start + close_tag.len();
        if let Some(change) = parse(&text[open..close]) {
            found.push((open, close, change));
            scan = close;
        } else {
            scan = open + open_tag.len();
        }
    }
    found
}

/// Parses one `<ghostex-page-change ...>...</ghostex-page-change>` envelope.
pub fn parse_page_change(text: &str) -> Option<PageChange> {
    let text = js_trim(text);
    let rest = text.strip_prefix(OPEN)?;
    if !rest
        .chars()
        .next()
        .is_some_and(|ch| ch.is_whitespace() || ch == '>')
    {
        return None;
    }
    let head_end = rest.find('>')?;
    let head = &rest[..head_end];
    if head.contains('<') {
        return None;
    }
    let body = js_trim(rest[head_end + 1..].strip_suffix(CLOSE)?);
    let page_id = attribute(head, "page").filter(|id| is_page_id(id))?;
    let title = attribute(head, "title")
        .map(|title| js_trim(&title).to_string())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| "Live page".to_string());

    let (note, picked_count) = extract_note_and_picks(body);
    Some(PageChange {
        page_id,
        title,
        note,
        picked_count,
        cards: None,
        reply: None,
    })
}

fn extract_note_and_picks(body: &str) -> (String, usize) {
    let trimmed = body.trim();
    if trimmed.starts_with('{') {
        let mut stream = serde_json::Deserializer::from_str(trimmed).into_iter::<Value>();
        if let Some(Ok(Value::Object(map))) = stream.next() {
            let note = map
                .get("change")
                .or_else(|| map.get("note"))
                .and_then(Value::as_str)
                .map(|s| js_trim(s).to_string())
                .unwrap_or_default();
            let picked = map
                .get("picked so far")
                .and_then(Value::as_object)
                .map_or(0, |picks| picks.len());
            return (note, picked);
        }
    }
    // Plain-text fallback if an envelope ever arrived without JSON framing: strip the agent
    // publish instruction lines and keep the user's own words.
    let kept: Vec<&str> = trimmed
        .lines()
        .filter(|line| {
            let l = line.trim();
            !l.starts_with("Publish the new version with:")
                && !l.starts_with("Keep the picks above where the new page asks")
        })
        .collect();
    (js_trim(&kept.join("\n")).to_string(), 0)
}

/// All `<ghostex-page-change>` and `<ghostex-page-card>` envelopes in `text` (in document order) plus any plain text written
/// around them. A card's answer (`card_reply.rs`) is one entry and the whole message.
pub fn split_all_page_changes(text: &str) -> (Vec<PageChange>, String) {
    if let Some(reply) = card_reply::read(text) {
        return (vec![reply], String::new());
    }
    let spans = scan_page_change_spans(text);
    if spans.is_empty() {
        return (Vec::new(), text.to_string());
    }
    let mut found = Vec::with_capacity(spans.len());
    let mut parts: Vec<&str> = Vec::new();
    let mut cursor = 0usize;
    for (open, close, change) in spans {
        let gap = js_trim(&text[cursor..open]);
        if !gap.is_empty() {
            parts.push(gap);
        }
        found.push(change);
        cursor = close;
    }
    let tail = js_trim(&text[cursor..]);
    if !tail.is_empty() {
        parts.push(tail);
    }
    (found, parts.join("\n\n"))
}

/// Joins the user's own words from `changes` and any surrounding `rest`.
pub fn combine_user_words(changes: &[PageChange], rest: &str) -> String {
    let mut parts: Vec<&str> = changes
        .iter()
        .map(|change| js_trim(&change.note))
        .filter(|note| !note.is_empty())
        .collect();
    let rest = js_trim(rest);
    if !rest.is_empty() {
        parts.push(rest);
    }
    parts.join("\n\n")
}

/// Short quiet label naming the page(s) whose changes were requested:
/// `Changes to “Pricing options”`, or `Changes to a Live page` when unnamed.
///
/// Cards sent on their own say so by page instead (`page_card::cards_label`).
///
/// A card's answer is named by the card's title alone, or not at all when the message has none.
pub fn page_change_label(changes: &[PageChange]) -> String {
    if let [PageChange {
        title,
        reply: Some(reply),
        ..
    }] = changes
    {
        return match plain_words(title) {
            title if title.is_empty() || !reply.items.is_empty() => title,
            title => format!("\u{201c}{title}\u{201d}"),
        };
    }
    let (cards, changes): (Vec<&PageChange>, Vec<&PageChange>) =
        changes.iter().partition(|change| change.cards.is_some());
    let mut labels: Vec<String> = Vec::new();
    let mut pages: Vec<&str> = Vec::new();
    for card in &cards {
        if pages.contains(&card.page_id.as_str()) {
            continue;
        }
        pages.push(&card.page_id);
        let sent: Vec<&page_card::SentCards> = cards
            .iter()
            .filter(|other| other.page_id == card.page_id)
            .filter_map(|other| other.cards.as_ref())
            .collect();
        labels.push(page_card::cards_label(&card.title, &sent));
    }
    if !changes.is_empty() {
        labels.push(change_requests_label(&changes));
    }
    labels.join(" \u{b7} ")
}

fn change_requests_label(changes: &[&PageChange]) -> String {
    match changes {
        [] => String::new(),
        [only] => {
            let title = plain_words(&only.title);
            if title.is_empty() || title == "Live page" {
                "Changes to a Live page".to_string()
            } else {
                format!("Changes to \u{201c}{title}\u{201d}")
            }
        }
        many => {
            let titles: Vec<String> = many
                .iter()
                .map(|c| {
                    let t = plain_words(&c.title);
                    if t.is_empty() {
                        "\u{201c}Live page\u{201d}".to_string()
                    } else {
                        format!("\u{201c}{t}\u{201d}")
                    }
                })
                .collect();
            format!("Changes to {}", titles.join(", "))
        }
    }
}

/// What the chip in the bubble says: the title of the page or card alone, since the user's words
/// under it say the rest (CDXC:SessionChat 2026-12-26 in `card_reply.rs`).
fn chip_label(changes: &[PageChange]) -> String {
    let mut titles: Vec<String> = Vec::new();
    for change in changes {
        let title = match plain_words(&change.title) {
            title if title.is_empty() && change.reply.is_none() => "Live page".to_string(),
            title => title,
        };
        if !titles.contains(&title) {
            titles.push(title);
        }
    }
    titles.join(", ")
}

/// The projected `pageChange` object attached to a user transcript row when it holds one or more
/// `<ghostex-page-change>` envelopes or answers a card. Additive and optional so older clients
/// ignore it: a card's answer adds `icon`, `ref` (its key in the document's `replyCards`),
/// `pressed` and, for several approved together, `items` (a chip each).
pub fn project_page_change(changes: &[PageChange], page_link: Option<Value>) -> Value {
    let Some(first) = changes.first() else {
        return Value::Null;
    };
    let picked_count: usize = changes.iter().map(|c| c.picked_count).sum();
    let title = plain_words(&first.title);
    let label = chip_label(changes);
    let mut card = json!({
        "pageId": first.page_id,
        "title": if title.is_empty() { first.title.as_str() } else { title.as_str() },
        "label": label,
        "pickedCount": picked_count,
    });
    if let Some(link) = page_link {
        card["page"] = link;
    }
    if let Some(reply) = &first.reply {
        card["icon"] = json!(reply.icon);
        card["ref"] = json!(reply.reference);
        card["pressed"] = json!(reply.pressed);
        if !reply.items.is_empty() {
            card["items"] = reply
                .items
                .iter()
                .map(|item| project_page_change(std::slice::from_ref(item), None))
                .collect();
        }
    }
    card
}

/// `text` with every `<ghostex-page-change>` envelope replaced by the user's own words (never the
/// raw tag, JSON payload, or agent publish command). Text without envelopes is returned unchanged.
pub fn plain_text(text: &str) -> String {
    if !has_envelope(text) {
        return text.to_string();
    }
    let (changes, rest) = split_all_page_changes(text);
    if changes.is_empty() {
        return text.to_string();
    }
    let combined = combine_user_words(&changes, &rest);
    if combined.is_empty() {
        page_change_label(&changes)
    } else {
        combined
    }
}

/// One-line human preview carrying the user's own words plus the quiet page name
/// (`<words> · Changes to “<title>”`) for single-line surfaces: queued prompt preview, delivery
/// notices, notifications, minimap, chat search, and sidebar previews.
pub fn preview_line(text: &str) -> String {
    if !has_envelope(text) {
        return text.to_string();
    }
    let (changes, rest) = split_all_page_changes(text);
    if changes.is_empty() {
        return text.to_string();
    }
    let words = combine_user_words(&changes, &rest);
    let label = page_change_label(&changes);
    if words.is_empty() {
        label
    } else if label.is_empty() {
        words
    } else {
        format!("{words} \u{b7} {label}")
    }
}

/// Strips any bare `<ghostex-page-withdrawn ...>...</ghostex-page-withdrawn>` blocks so an
/// unwrapped withdrawal notice can never show as a raw tag in any chat or preview surface.
pub fn without_page_withdrawn(text: &str) -> String {
    if !text.contains(WITHDRAWN_OPEN) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(WITHDRAWN_OPEN) {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        match after.find(WITHDRAWN_CLOSE) {
            Some(end) => rest = &after[end + WITHDRAWN_CLOSE.len()..],
            None => {
                out.push_str(after);
                return out;
            }
        }
    }
    out.push_str(rest);
    js_trim(&out).to_string()
}

/// True when `text` contains only `<ghostex-page-withdrawn ...>...</ghostex-page-withdrawn>`
/// block(s) and whitespace.
pub fn is_page_withdrawn_only(text: &str) -> bool {
    text.contains(WITHDRAWN_OPEN) && without_page_withdrawn(text).trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE_ID: &str = "0123456789abcdef0123456789abcdef";

    fn sample_envelope(title: &str, note: &str, picked: bool) -> String {
        let mut body = serde_json::Map::new();
        body.insert("change".to_string(), json!(note));
        if picked {
            body.insert("picked so far".to_string(), json!({ "Q1": "Option A" }));
        }
        let payload = serde_json::to_string_pretty(&Value::Object(body)).unwrap();
        let keep = if picked {
            "\nKeep the picks above where the new page asks the same question."
        } else {
            ""
        };
        format!(
            "<ghostex-page-change page=\"{PAGE_ID}\" title=\"{title}\">\n{payload}\nPublish the new version with: ghostex show <file.html> --replaces {PAGE_ID}{keep}\n</ghostex-page-change>"
        )
    }

    #[test]
    fn parses_standard_page_change_envelope_and_extracts_user_words() {
        let raw = sample_envelope(
            "Pricing &amp; Plans",
            "Add annual pricing to option B",
            true,
        );
        let parsed = parse_page_change(&raw).expect("parsed");
        assert_eq!(parsed.page_id, PAGE_ID);
        assert_eq!(parsed.title, "Pricing & Plans");
        assert_eq!(parsed.note, "Add annual pricing to option B");
        assert_eq!(parsed.picked_count, 1);

        assert_eq!(plain_text(&raw), "Add annual pricing to option B");
        assert_eq!(
            preview_line(&raw),
            "Add annual pricing to option B \u{b7} Changes to \u{201c}Pricing & Plans\u{201d}"
        );
    }

    #[test]
    fn handles_closing_tag_mentioned_inside_user_change_note() {
        let raw = sample_envelope(
            "Tag test",
            "Don't print </ghostex-page-change> in the chat bubble",
            false,
        );
        let (changes, rest) = split_all_page_changes(&raw);
        assert_eq!(changes.len(), 1);
        assert!(rest.is_empty());
        assert_eq!(
            changes[0].note,
            "Don't print </ghostex-page-change> in the chat bubble"
        );
    }

    #[test]
    fn combines_envelopes_with_surrounding_prose() {
        let raw = format!(
            "{}\n\nAlso keep it short.",
            sample_envelope("Release notes", "Drop the beta caveat", false)
        );
        let (changes, rest) = split_all_page_changes(&raw);
        assert_eq!(changes.len(), 1);
        assert_eq!(rest, "Also keep it short.");
        assert_eq!(
            combine_user_words(&changes, &rest),
            "Drop the beta caveat\n\nAlso keep it short."
        );
    }

    #[test]
    fn strips_bare_page_withdrawn_blocks() {
        let raw = format!(
            "<ghostex-page-withdrawn page=\"{PAGE_ID}\" title=\"Old\">\nThe user withdrew this page.\n</ghostex-page-withdrawn>"
        );
        assert!(is_page_withdrawn_only(&raw));
        assert_eq!(without_page_withdrawn(&raw), "");
    }
}
