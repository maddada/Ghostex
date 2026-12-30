//! One card of a Live page the reader sent on its own ("Send this one"), as gxserver delivers it
//! to the page's agent while the rest of the page stays open:
//!
//! ```text
//! <ghostex-page-card page="<32 hex id>" title="Triage" tags="Q2310" open="21">
//! {
//!   "Ghostex #2110": "merge",
//!   "Ghostex #2110 (note)": "after the checks pass"
//! }
//! The user sent only this card. The other 21 questions on the page are still open: …
//! </ghostex-page-card>
//! ```
//!
//! With `asks="live-page"` the reader sent no answer: they want a Live page about the card, and the
//! first object holds `Live page about this card` and maybe `Note so far`.
//!
//! A card changed after it was sent has `change="true"` and `{"was": {…}, "now": {…}}`. The chats
//! show it like a change request: the reader's own words, and a quiet chip naming the page
//! (`page_change.rs`, whose readers all get both envelopes from [`super::page_change`]).
//!
//! CDXC:LivePages 2026-12-23 WHY:
//! A sent card never settles its question's tag here: the page is one thing to answer in the
//! Inbox, and a page counts as answered once every tag it still asks was answered, so a page with
//! one tagged and four untagged questions would have closed with four cards left.
//! SEE-ALSO: server/src/visual_pages/cards.rs, which writes the message.

use serde_json::{Map, Value};

use crate::questions::form_links::plain_words;
use crate::transcript::jsstr::js_trim;
use crate::transcript::page_change::{attribute, is_page_id, PageChange};

pub(crate) const OPEN: &str = "<ghostex-page-card";
pub(crate) const CLOSE: &str = "</ghostex-page-card>";
const NOTE_SUFFIX: &str = " (note)";

/// What the reader sent from a page's cards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentCards {
    /// How many cards this envelope carries.
    pub count: usize,
    /// Whether they were sent before, with other answers.
    pub changed: bool,
    /// The reader sent no answer but asked for a Live page about the card (`asks="live-page"`,
    /// server/src/visual_pages/card_pages.rs).
    pub asks_page: bool,
}

/// Parses one `<ghostex-page-card …>…</ghostex-page-card>` envelope.
pub fn parse_page_card(text: &str) -> Option<PageChange> {
    let rest = js_trim(text).strip_prefix(OPEN)?;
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
    let changed = attribute(head, "change").as_deref() == Some("true");
    let asks_page = attribute(head, "asks").as_deref() == Some("live-page");
    let mut stream = serde_json::Deserializer::from_str(body).into_iter::<Value>();
    let Some(Ok(Value::Object(sent))) = stream.next() else {
        return None;
    };
    let empty = Map::new();
    let (now, was) = if changed {
        (
            sent.get("now").and_then(Value::as_object).unwrap_or(&empty),
            sent.get("was").and_then(Value::as_object).unwrap_or(&empty),
        )
    } else {
        (&sent, &empty)
    };
    let cards = card_names(now);
    // The reader's words beside the cards (`notes="2"`) are no cards.
    let notes = attribute(head, "notes").and_then(|notes| notes.parse::<usize>().ok());
    let count = match notes {
        _ if asks_page => 1,
        Some(notes) => cards.len().saturating_sub(notes),
        None => cards.len().max(1),
    };
    Some(PageChange {
        page_id,
        title,
        note: words(now, was, &cards),
        picked_count: 0,
        cards: Some(SentCards {
            count,
            changed,
            asks_page,
        }),
        reply: None,
    })
}

/// The cards an answers object holds: each key that is no note, plus a card with only a note.
fn card_names(answers: &Map<String, Value>) -> Vec<&str> {
    let mut names: Vec<&str> = answers
        .keys()
        .filter(|key| !key.ends_with(NOTE_SUFFIX))
        .map(String::as_str)
        .collect();
    for key in answers.keys() {
        let Some(owner) = key.strip_suffix(NOTE_SUFFIX) else {
            continue;
        };
        if !names.iter().any(|name| note_of(owner, name).is_some()) {
            names.push(owner);
        }
    }
    names
}

/// What the note under `owner` is about when it belongs to the card `name`: `""` for the card
/// itself, else the choice it was written under (`<card> · <choice>`).
fn note_of<'a>(owner: &'a str, name: &str) -> Option<&'a str> {
    let rest = owner.strip_prefix(name)?;
    if rest.is_empty() {
        Some("")
    } else {
        rest.strip_prefix(" \u{b7} ")
    }
}

/// The reader's words, a paragraph a card: `Ghostex #2110: merge (was close)`, then its notes.
fn words(now: &Map<String, Value>, was: &Map<String, Value>, cards: &[&str]) -> String {
    let mut paragraphs = Vec::new();
    for name in cards {
        let pick = now.get(*name).map(shown).unwrap_or_default();
        let before = was.get(*name).map(shown).unwrap_or_default();
        let mut line = plain_words(name);
        if !pick.is_empty() {
            line.push_str(": ");
            line.push_str(&pick);
        }
        if !before.is_empty() && before != pick {
            line.push_str(&format!(" (was {before})"));
        }
        let mut lines = vec![line];
        for (key, value) in now {
            let note = shown(value);
            match key
                .strip_suffix(NOTE_SUFFIX)
                .and_then(|owner| note_of(owner, name))
            {
                Some(_) if note.is_empty() => {}
                Some("") => lines.push(note),
                Some(choice) => lines.push(format!("{choice}: {note}")),
                None => {}
            }
        }
        paragraphs.push(lines.join("\n"));
    }
    paragraphs.join("\n\n")
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) if text == "skipped" => String::new(),
        Value::String(text) => js_trim(text).to_string(),
        Value::Array(items) => items
            .iter()
            .map(shown)
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(fields) => fields
            .iter()
            .map(|(name, value)| format!("{name} {}", shown(value)))
            .collect::<Vec<_>>()
            .join(", "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The chip's words for the cards sent from one page: `1 card from “Triage”, sent on its own`, or
/// `Change to a card from “Triage”` when all of them were sent before.
pub(super) fn cards_label(title: &str, cards: &[&SentCards]) -> String {
    let title = plain_words(title);
    let page = if title.is_empty() || title == "Live page" {
        "a Live page".to_string()
    } else {
        format!("\u{201c}{title}\u{201d}")
    };
    let count: usize = cards.iter().map(|cards| cards.count).sum();
    if cards.iter().all(|cards| cards.asks_page) {
        return if count == 1 {
            format!("Asked for a Live page about a card from {page}")
        } else {
            format!("Asked for Live pages about {count} cards from {page}")
        };
    }
    if count == 0 {
        return format!("Your notes on {page}");
    }
    if cards.iter().all(|cards| cards.changed) {
        return if count == 1 {
            format!("Change to a card from {page}")
        } else {
            format!("Changes to {count} cards from {page}")
        };
    }
    if count == 1 {
        format!("1 card from {page}, sent on its own")
    } else {
        format!("{count} cards from {page}, sent on their own")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::page_change::page_change_label;

    fn request(more: &str) -> PageChange {
        let id = "0123456789abcdef0123456789abcdef";
        parse_page_card(&format!(
            "<ghostex-page-card page=\"{id}\" title=\"Triage\" tags=\"Q12\" open=\"4\" asks=\"live-page\" ask=\"explain-a\">\n{{\"Live page about this card\": \"A page goes on\"{more}}}\nThe user wants a Live page about this card.\nThe card:\n{{\"text\": \"not shown\"}}\n</ghostex-page-card>"
        ))
        .expect("read")
    }

    #[test]
    fn notes_sent_along_are_shown_and_not_counted_as_cards() {
        let id = "0123456789abcdef0123456789abcdef";
        let read = |body: &str, notes: usize| {
            parse_page_card(&format!(
                "<ghostex-page-card page=\"{id}\" title=\"Triage\" open=\"1\" notes=\"{notes}\">\n{body}\n</ghostex-page-card>"
            ))
            .expect("read")
        };
        let both = read(
            "{\"#1\": \"Yes\", \"Additional notes\": \"be quick\", \"Note on #2, no answer yet\": \"why?\"}",
            2,
        );
        assert!(both.note.contains("be quick") && both.note.contains("why?"));
        assert_eq!(
            page_change_label(&[both]),
            "1 card from \u{201c}Triage\u{201d}, sent on its own"
        );
        let only = read("{\"Additional notes\": \"be quick\"}", 1);
        assert_eq!(
            page_change_label(&[only]),
            "Your notes on \u{201c}Triage\u{201d}"
        );
    }

    #[test]
    fn a_request_for_a_live_page_reads_as_one_and_not_as_an_answer() {
        let plain = request("");
        assert_eq!(plain.note, "Live page about this card: A page goes on");
        assert_eq!(
            page_change_label(&[plain]),
            "Asked for a Live page about a card from \u{201c}Triage\u{201d}"
        );
        let noted = request(", \"Note so far\": \"why?\"");
        assert_eq!(noted.cards.as_ref().map(|cards| cards.count), Some(1));
        assert!(noted.note.contains("why?"), "{}", noted.note);
        assert!(!noted.note.contains("not shown"));
    }
}
