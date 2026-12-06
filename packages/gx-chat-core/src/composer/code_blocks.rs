//! The fenced code blocks in a chat box draft, which the chat box draws as a code panel.
//!
//! CDXC:SessionChat 2026-12-03 DECISION:
//! On the options page the user picked "panel, fences shown": a fenced block typed or pasted in
//! the chat box sits on a rounded shaded panel in the code font, with its code in the transcript's
//! code colours, and its ``` lines stay in the text, drawn faint, so editing them works like any
//! other text. The draft itself is never changed. A block with no closing fence yet runs to the
//! draft's end, so the panel appears as soon as the opening fence is typed.
//!
//! The rules are CommonMark's: a fence is three or more backticks or tildes, indented by at most
//! three spaces; a backtick fence's info string has no backtick; the closing fence uses the same
//! character, is at least as long, and has nothing after it but spaces.
//!
//! Offsets are UTF-8 byte offsets into the draft, which is what the desktop text field takes.

use std::ops::Range;

/// One fenced block in a draft. Every range is line-aligned: it starts at a line's start and ends
/// at that line's end, before its newline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FencedCodeBlock {
    /// The whole block, from the opening fence's line to the closing fence's line (or the draft's
    /// end while the block is still open): what the panel covers.
    pub range: Range<usize>,
    /// The opening fence's line.
    pub open_fence: Range<usize>,
    /// The code between the fences; empty (at the line after the opening fence) when there is
    /// none.
    pub code: Range<usize>,
    /// The closing fence's line, absent while the block is still open.
    pub close_fence: Option<Range<usize>>,
    /// The first word of the info string (`rust` in ```` ```rust title ````), lowercased.
    pub language: Option<String>,
}

/// An opening fence on `line`: its character, length and info string.
fn opening_fence(line: &str) -> Option<(char, usize, &str)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let marker = trimmed.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let length = trimmed.chars().take_while(|c| *c == marker).count();
    if length < 3 {
        return None;
    }
    let info = trimmed[length..].trim();
    if marker == '`' && info.contains('`') {
        return None;
    }
    Some((marker, length, info))
}

fn closes(line: &str, marker: char, length: usize) -> bool {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return false;
    }
    let run = trimmed.chars().take_while(|c| *c == marker).count();
    run >= length && trimmed[run * marker.len_utf8()..].trim().is_empty()
}

/// Every fenced block in `text`, in order.
pub fn fenced_code_blocks(text: &str) -> Vec<FencedCodeBlock> {
    // Each line's range, without its newline (a `\r` before it stays part of the line, as the
    // text field keeps it).
    let mut lines: Vec<Range<usize>> = Vec::new();
    let mut start = 0;
    for (index, character) in text.char_indices() {
        if character == '\n' {
            lines.push(start..index);
            start = index + 1;
        }
    }
    lines.push(start..text.len());
    let line_text = |range: &Range<usize>| text[range.clone()].trim_end_matches('\r');

    let mut blocks = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let open = lines[index].clone();
        let Some((marker, length, info)) = opening_fence(line_text(&open)) else {
            index += 1;
            continue;
        };
        let language = info
            .split_whitespace()
            .next()
            .map(str::to_lowercase)
            .filter(|word| !word.is_empty());
        let close =
            (index + 1..lines.len()).find(|line| closes(line_text(&lines[*line]), marker, length));
        let last = close.unwrap_or(lines.len() - 1);
        let code = if index + 1 <= last && close.is_none_or(|close| close > index + 1) {
            let code_last = close.map_or(last, |close| close - 1);
            lines[index + 1].start..lines[code_last].end
        } else {
            let at = lines.get(index + 1).map_or(open.end, |line| line.start);
            at..at
        };
        blocks.push(FencedCodeBlock {
            range: open.start..lines[last].end,
            open_fence: open,
            code,
            close_fence: close.map(|close| lines[close].clone()),
            language,
        });
        index = last + 1;
    }
    blocks
}
