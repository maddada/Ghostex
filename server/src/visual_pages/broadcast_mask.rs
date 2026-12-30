//! A Live page as it is served while Broadcast mode is on: the page's own text masked with the
//! screen detector, and `window.__gxBroadcast` set so the page and its kit know.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY:
//! A page can't ask whether Broadcast mode is on (its sandbox has no gxserver access), so gxserver tells it when it serves it and keeps a separate cached copy for it (`ServedKey::broadcast`). The text is masked here, in Rust, with the one detector every surface uses (gx-chat-core `screen_mask`), rather than by a second copy of its rules in the kit's JavaScript: one set of rules, the same on the desktop, the web build, the phone and a browser. Masked are text between tags and the `title`, `alt`, `placeholder` and `aria-label` attributes; never `<script>`, `<style>`, comments or other attributes, so the page's code and links keep working. Not caught: text the page's own script builds when it runs, text inside pictures, and values written as HTML entities.
//! SEE-ALSO: packages/gx-chat-core/src/screen_mask/ (the detector), serve.rs (`serve`), serve_lane.rs (`ServedKey`).

use ghostex_gx_chat_core::screen_mask::{apply_spans, screen_spans_with, KnownValue, MaskStyle};

/// What the page learns: Broadcast mode is on.
const BROADCAST_SCRIPT: &str = "<script>window.__gxBroadcast=true;</script>";

/// The attributes whose values are shown as text.
const SHOWN_ATTRIBUTES: &[&str] = &["title", "alt", "placeholder", "aria-label", "data-tab"];

/// The page's saved state as it is served while Broadcast mode is on: the answers already sent
/// (shown read-only on the page) masked like its text. The draft is left as typed: it is live input
/// the form sends again, and masking it would send dots (Broadcast mode is display only).
pub(super) fn masked_record(mut record: serde_json::Value) -> serde_json::Value {
    let known = known_values();
    let was = record["outsideAnswers"].clone();
    for key in ["answers", "outsideAnswers"] {
        if let Some(value) = record.get_mut(key) {
            mask_json_strings(value, &known);
        }
    }
    // The owner can put someone's answers on their own page and send them, so an entry that lost
    // something here says so and stays off it (kit/people.js).
    if let (Some(now), Some(was)) = (record["outsideAnswers"].as_array_mut(), was.as_array()) {
        for (entry, was) in now.iter_mut().zip(was) {
            if entry != was {
                entry["masked"] = serde_json::json!(true);
            }
        }
    }
    if let Some(cards) = record.get_mut("sentCards") {
        mask_each_card(cards, &known);
    }
    if let Some(pages) = record.get_mut(super::card_pages::RECORD_KEY) {
        mask_each_page(pages, &known);
    }
    record
}

/// The page's sent cards (cards.rs) masked: what was sent and the agent's words, never the ids and
/// addresses the page works with.
pub(super) fn mask_cards(cards: &mut serde_json::Value) {
    mask_each_card(cards, &known_values());
}

/// The Live pages asked for from its cards (card_pages.rs) masked: the names, never the addresses.
pub(super) fn mask_card_pages(pages: &mut serde_json::Value) {
    mask_each_page(pages, &known_values());
}

fn mask_each_page(pages: &mut serde_json::Value, known: &[KnownValue]) {
    for page in pages
        .as_object_mut()
        .into_iter()
        .flat_map(|pages| pages.values_mut())
    {
        for path in ["/to", "/title", "/page/title", "/failure"] {
            if let Some(value) = page.pointer_mut(path) {
                mask_json_strings(value, known);
            }
        }
    }
}

/// Puts back what [`mask_cards`] hid in the answers of a sent card that come back for a change
/// (broadcast_unmask.rs), as far as it can be told.
pub(super) fn unmask_answers(
    answers: &mut serde_json::Map<String, serde_json::Value>,
    sent: &serde_json::Map<String, serde_json::Value>,
) {
    super::broadcast_unmask::unmask_answers(answers, sent, &known_values());
}

fn mask_each_card(cards: &mut serde_json::Value, known: &[KnownValue]) {
    for card in cards
        .as_object_mut()
        .into_iter()
        .flat_map(|cards| cards.values_mut())
    {
        for path in [
            "/answers",
            "/text",
            "/thread/title",
            "/report/text",
            "/report/threadTitle",
        ] {
            if let Some(value) = card.pointer_mut(path) {
                mask_json_strings(value, known);
            }
        }
    }
}

fn mask_json_strings(value: &mut serde_json::Value, known: &[KnownValue]) {
    match value {
        serde_json::Value::String(text) => *text = mask_text(text, known),
        serde_json::Value::Array(items) => {
            for item in items {
                mask_json_strings(item, known);
            }
        }
        serde_json::Value::Object(entries) => {
            for entry in entries.values_mut() {
                mask_json_strings(entry, known);
            }
        }
        _ => {}
    }
}

/// The stored page with its shown text masked.
pub(super) fn masked_page(html: &str) -> String {
    mask_html(html, &known_values())
}

/// The rendered page with the Broadcast mode marker in its head.
///
/// CDXC:ScreenshotMode 2026-12-23 WHY:
/// The marker goes in last, once the page is rendered. In the stored page it stood between `<head>` and the built-in block, where `published_block` (builtin.rs) looks for that block, so a masked page kept the block it was published with: its policy tag refused the page's own pictures (`/visual/<id>/asset/…`, so the app and the phone showed none of them) and, in WebKit, its answers and drafts, and its script stayed as old as the page.
pub(super) fn with_marker(page: Vec<u8>) -> Vec<u8> {
    match String::from_utf8(page) {
        Ok(html) => super::serve::in_head(html, BROADCAST_SCRIPT).into_bytes(),
        Err(error) => error.into_bytes(),
    }
}

/// This computer's home folder and user name, the private values gxserver knows without the app
/// (the detector finds emails, keys and addresses on its own). Computer names stay (OrcDev: "Hide
/// the user name and home folder; computer names stay").
fn known_values() -> Vec<KnownValue> {
    let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| {
            home.to_string_lossy()
                .trim_end_matches(['/', '\\'])
                .to_string()
        })
        .filter(|home| home.len() > 1)
    else {
        return Vec::new();
    };
    let mut known = vec![KnownValue::home_folder(home.clone())];
    if let Some(user) = home
        .rsplit(['/', '\\'])
        .next()
        .filter(|user| user.chars().count() >= 3)
    {
        known.push(KnownValue::value(user));
    }
    known
}

/// `html` with the text between its tags and its shown attributes masked.
fn mask_html(html: &str, known: &[KnownValue]) -> String {
    let mut out = String::with_capacity(html.len());
    let mut index = 0;
    while index < html.len() {
        let rest = &html[index..];
        if rest.starts_with("<!--") {
            let end = rest.find("-->").map_or(rest.len(), |end| end + 3);
            out.push_str(&rest[..end]);
            index += end;
            continue;
        }
        let opens_tag = rest.starts_with('<')
            && rest[1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '/' || c == '!');
        if opens_tag {
            let end = tag_end(rest);
            let tag = &rest[..end];
            out.push_str(&mask_tag(tag, known));
            index += end;
            // Script and style bodies are code, never text: copied to their closing tag.
            if let Some(name) = raw_text_element(tag) {
                let close = format!("</{name}");
                let body_end =
                    find_ignore_case(&html[index..], &close).unwrap_or(html.len() - index);
                out.push_str(&html[index..index + body_end]);
                index += body_end;
            }
            continue;
        }
        // Past the first character, whatever its width (`—`, `•` right after a tag).
        let first = rest.chars().next().map_or(1, char::len_utf8);
        let end = rest[first..]
            .find('<')
            .map_or(rest.len(), |end| end + first);
        out.push_str(&mask_text(&rest[..end], known));
        index += end;
    }
    out
}

/// The text masked with fixed-width masks, as labels draw them.
fn mask_text(text: &str, known: &[KnownValue]) -> String {
    let spans = screen_spans_with(text, known);
    if spans.is_empty() {
        text.to_string()
    } else {
        apply_spans(text, &spans, MaskStyle::Fixed)
    }
}

/// The length of the tag `rest` starts with, through its `>` (quotes respected).
fn tag_end(rest: &str) -> usize {
    let mut quote: Option<char> = None;
    for (index, c) in rest.char_indices().skip(1) {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => return index + 1,
            None => {}
        }
    }
    rest.len()
}

/// `script` or `style` when `tag` opens one.
fn raw_text_element(tag: &str) -> Option<&'static str> {
    let name: String = tag[1..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    match name.as_str() {
        "script" => Some("script"),
        "style" => Some("style"),
        _ => None,
    }
}

/// `tag` with the quoted values of its shown attributes masked.
fn mask_tag(tag: &str, known: &[KnownValue]) -> String {
    let mut out = String::with_capacity(tag.len());
    let mut index = 0;
    while index < tag.len() {
        let rest = &tag[index..];
        let Some(eq) = rest.find('=') else {
            out.push_str(rest);
            break;
        };
        let name_start = rest[..eq]
            .trim_end()
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace() || *c == '<' || *c == '"' || *c == '\'')
            .map_or(0, |(at, c)| at + c.len_utf8());
        let name = rest[name_start..eq].trim().to_ascii_lowercase();
        let after = &rest[eq + 1..];
        let lead = after.len() - after.trim_start().len();
        let value_part = &after[lead..];
        let Some(quote) = value_part
            .chars()
            .next()
            .filter(|c| *c == '"' || *c == '\'')
        else {
            out.push_str(&rest[..=eq]);
            index += eq + 1;
            continue;
        };
        let value_end = value_part[1..]
            .find(quote)
            .map_or(value_part.len(), |end| end + 1);
        let value = &value_part[1..value_end.min(value_part.len())];
        out.push_str(&rest[..eq + 1 + lead + 1]);
        if SHOWN_ATTRIBUTES.contains(&name.as_str()) {
            out.push_str(&mask_text(value, known));
        } else {
            out.push_str(value);
        }
        let consumed = eq + 1 + lead + 1 + value.len();
        index += consumed;
    }
    out
}

/// Where `needle` (ASCII) first appears in `haystack`, ignoring ASCII case.
fn find_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    let needle = needle.as_bytes();
    haystack
        .as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}
