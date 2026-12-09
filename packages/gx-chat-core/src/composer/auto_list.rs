//! Auto List: a new line in the chat box on a list item starts the next item.
//!
//! On a line that is a `1. `, `- ` or `* ` item, the key that adds a line (Shift+Enter on the
//! desktop while Enter sends, the return key on the phone) continues the list: the next number, or
//! the same bullet, at the same indent. On an item with nothing after its marker it removes the
//! marker instead, which ends the list. The rule only runs on that key, so a lone `*` typed at the
//! start of a line still opens the Boost picker (`extras/boosts.rs`), and only while Settings >
//! Chat > Auto List (`chatAutoList`) is on; the renderers read the setting and ask this rule.
//!
//! CDXC:SessionChat 2026-12-09 DECISION:
//! User (GitHub #1335, chat extensions): Auto List "doesn't need to be an extension, just make it a
//! setting for chat ... power user feature, disabled by default". So it is the chat setting
//! `chatAutoList`, off by default, applied by both chats: the desktop and the web build on the new
//! line key (native_chat/keyboard.rs), the phone on its return key through the wasm core's
//! `autoListNewline` query.
//! SEE-ALSO: packages/settings-catalog/src/general/chat.rs (the Settings row),
//! apps/desktop/src/app/native_chat/keyboard.rs, apps/mobile/app/src/chat/ (the phone's composer).

use serde::Serialize;

/// The edit a new line on a list item makes, in byte offsets of the draft: replace
/// `start..end` with `insert` and put the caret at `caret`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListEdit {
    pub start: usize,
    pub end: usize,
    pub insert: String,
    pub caret: usize,
}

/// The same edit in UTF-16 code units (what a JavaScript string index is), with the whole new
/// draft, for the phone (`autoListNewline`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListEditUtf16 {
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub insert: String,
    pub caret: usize,
}

/// A list item's marker: its indent, the marker itself (`3.`, `-`, `*`) and where its text starts.
struct Item<'a> {
    indent: &'a str,
    marker: &'a str,
    /// Byte offset in the line where the item's text starts (after the marker and its space).
    text_at: usize,
}

fn item(line: &str) -> Option<Item<'_>> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let (indent, rest) = line.split_at(indent_len);
    let marker_len = if rest.starts_with("- ") || rest.starts_with("* ") {
        1
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 9 || !rest[digits..].starts_with(". ") {
            return None;
        }
        digits + 1
    };
    Some(Item {
        indent,
        marker: &rest[..marker_len],
        text_at: indent_len + marker_len + 1,
    })
}

fn next_marker(marker: &str) -> String {
    match marker.strip_suffix('.').and_then(|n| n.parse::<u64>().ok()) {
        Some(number) => format!("{}.", number + 1),
        None => marker.to_string(),
    }
}

/// The edit a new line at byte offset `caret` of `text` makes when that line is a list item, or
/// `None` when it is not one (the key then adds a plain line).
pub fn newline_edit(text: &str, caret: usize) -> Option<ListEdit> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let line_start = text[..caret].rfind('\n').map_or(0, |at| at + 1);
    let line_end = text[caret..].find('\n').map_or(text.len(), |at| caret + at);
    let line = &text[line_start..line_end];
    let item = item(line)?;
    // The caret inside the marker (or its indent) adds a plain line.
    if caret < line_start + item.text_at {
        return None;
    }
    if line[item.text_at..].trim().is_empty() {
        // An empty item: the marker goes and the list ends there.
        return Some(ListEdit {
            start: line_start,
            end: line_end,
            insert: String::new(),
            caret: line_start,
        });
    }
    let insert = format!("\n{}{} ", item.indent, next_marker(item.marker));
    Some(ListEdit {
        start: caret,
        end: caret,
        caret: caret + insert.len(),
        insert,
    })
}

fn byte_at_utf16(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (at, ch) in text.char_indices() {
        if units >= utf16 {
            return at;
        }
        units += ch.len_utf16();
    }
    text.len()
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// [`newline_edit`] with the caret and the answer in UTF-16 code units, and the new draft.
pub fn newline_edit_utf16(text: &str, caret: usize) -> Option<ListEditUtf16> {
    let edit = newline_edit(text, byte_at_utf16(text, caret))?;
    let next = format!(
        "{}{}{}",
        &text[..edit.start],
        edit.insert,
        &text[edit.end..]
    );
    Some(ListEditUtf16 {
        start: utf16_len(&text[..edit.start]),
        end: utf16_len(&text[..edit.end]),
        caret: utf16_len(&next[..edit.caret]),
        insert: edit.insert,
        text: next,
    })
}
