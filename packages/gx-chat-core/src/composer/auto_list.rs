//! Auto List: the new-line key on a list item in the chat box starts the next item.
//!
//! CDXC:SessionChat 2026-12-09 DECISION:
//! User (GitHub #1335, on the "Extensions in the chat: hooks plan" page): "this doesn't need to be an extension, just make it a setting for chat and implement it for him, power user feature, disabled by default". Settings > Chat > Auto List (`chatAutoList`, a Power User Flag, off by default): the key that adds a new line (Shift+Enter, or Enter while Cmd/Ctrl+Enter sends; the phone's return key) on a numbered (`1.`, `1)`) or bulleted (`-`, `*`, `•`) line starts the next item with the same indent and marker, the number one higher. On an item with nothing after its marker it ends the list: the marker goes and the line is left empty. Anything else adds a plain new line as before.
//! SEE-ALSO: apps/desktop/src/app/native_chat/keyboard.rs (`auto_list`, desktop and web), apps/mobile/app/src/chat/rust/autoList.ts (the phone's line-for-line copy, which must answer inside the text field's own change event without waiting on the core).

/// What the new-line key does instead of adding a plain line break: `text` replaces the bytes
/// `start..end` of the draft, and the caret goes to byte `caret` of the new draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub caret: usize,
}

/// A list item's marker at the start of a line: its length in bytes (indent, marker and the
/// spaces after it) and the marker the next item starts with.
fn list_marker(line: &str) -> Option<(usize, String)> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let (indent, rest) = line.split_at(indent_len);
    let (symbol, after) = if let Some(after) = rest
        .strip_prefix('-')
        .or_else(|| rest.strip_prefix('*'))
        .or_else(|| rest.strip_prefix('•'))
    {
        (rest[..rest.len() - after.len()].to_string(), after)
    } else {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 || digits > 9 {
            return None;
        }
        let number: u64 = rest[..digits].parse().ok()?;
        let after_digits = &rest[digits..];
        let delimiter = after_digits
            .chars()
            .next()
            .filter(|c| *c == '.' || *c == ')')?;
        (format!("{}{delimiter}", number + 1), &after_digits[1..])
    };
    let spaces = after.len() - after.trim_start_matches(' ').len();
    if spaces == 0 {
        return None;
    }
    let marker_len = line.len() - after.len() + spaces;
    Some((
        marker_len,
        format!("{indent}{symbol}{}", " ".repeat(spaces)),
    ))
}

/// Whether the line at byte `caret` of `text` is a list item. Where Tab indents (`chatTabIndents`)
/// it moves the whole item there, wherever the caret stands in it.
pub fn caret_in_list_item(text: &str, caret: usize) -> bool {
    let Some(before) = text.get(..caret) else {
        return false;
    };
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = text[line_start..].lines().next().unwrap_or_default();
    list_marker(line).is_some()
}

/// What the new-line key does at byte `caret` of `text` while Auto List is on, or `None` for a
/// plain new line: the caret's line is not a list item, or the caret is inside its marker.
pub fn auto_list_newline(text: &str, caret: usize) -> Option<ListEdit> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let line_start = text[..caret].rfind('\n').map_or(0, |at| at + 1);
    let line_end = text[caret..].find('\n').map_or(text.len(), |at| caret + at);
    let line = &text[line_start..line_end];
    let (marker_len, next) = list_marker(line)?;
    if caret < line_start + marker_len {
        return None;
    }
    if line[marker_len..].trim().is_empty() {
        // An empty item ends the list: its marker goes, and the line stays as a plain empty line.
        return Some(ListEdit {
            start: line_start,
            end: line_end,
            text: String::new(),
            caret: line_start,
        });
    }
    let inserted = format!("\n{next}");
    // Words after the caret move to the new item; the spaces before them would double its marker's.
    let spaces = text[caret..line_end].len() - text[caret..line_end].trim_start_matches(' ').len();
    Some(ListEdit {
        start: caret,
        end: caret + spaces,
        caret: caret + inserted.len(),
        text: inserted,
    })
}
