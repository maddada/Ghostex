//! Finding what to mask in Markdown, where markup can split a value.
//!
//! CDXC:ScreenshotMode 2026-12-17 WHY:
//! The chat is masked on its Markdown source, and every renderer draws that source with its markup removed. Markup inside or around a value split it for the detector while the reader saw it whole: `**Password:** abc123`, `Password: **abc123**`, `10.20.**30**.40` and `**Password:** [abc123](https://example.org)` were drawn in full (phone review). The detector also runs on the text as drawn (emphasis markers `*`, `~` and `_` that is not inside a word, inline code's backticks, and a link's brackets and address taken out), and each mask found there is mapped back to the source, so it covers the whole value and the markup inside it. Masks found on the source still apply; this pass only adds. Pipes stay, so table cells keep their shape.
//! SEE-ALSO: transcript/screen_mask.rs (`chat_spans`, the chat's masker), transcript/real_selection.rs (maps a selection back through the same masks).

use super::detect::screen_spans;
use super::span::{merge, MaskSpan};

/// What to mask in `text` read as Markdown: [`screen_spans`] on the source, joined with the masks
/// found on the text as drawn, each mapped back to the source.
pub fn markdown_spans(text: &str) -> Vec<MaskSpan> {
    let mut spans = screen_spans(text);
    let Some((drawn, source_at)) = drawn_text(text) else {
        return spans;
    };
    for span in screen_spans(&drawn) {
        let start = source_at[span.start];
        let end = source_at[span.end - 1] + 1;
        let keep = match span.keep {
            0 => 0,
            keep => source_at[span.start + keep - 1] + 1 - start,
        };
        spans.push(MaskSpan {
            start,
            end,
            keep,
            kind: span.kind,
        });
    }
    merge(spans)
}

/// `text` without its inline markup, and the source byte of each byte kept; `None` when nothing
/// was taken out.
fn drawn_text(text: &str) -> Option<(String, Vec<usize>)> {
    let bytes = text.as_bytes();
    let word = |at: Option<usize>| {
        at.and_then(|at| bytes.get(at))
            .is_some_and(u8::is_ascii_alphanumeric)
    };
    // The byte after the bracket `open` starts that closes it on the same line, nesting counted.
    let closing = |open: usize, close: u8| {
        let mut depth = 0usize;
        for (offset, byte) in bytes[open..].iter().enumerate() {
            match *byte {
                b'\n' => return None,
                byte if byte == bytes[open] => depth += 1,
                byte if byte == close => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(open + offset + 1);
                    }
                }
                _ => {}
            }
        }
        None
    };
    let mut drawn = Vec::with_capacity(bytes.len());
    let mut source_at = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            b'*' | b'~' | b'_' | b'`' => {
                let run_end = bytes[at..]
                    .iter()
                    .position(|b| *b != byte)
                    .map_or(bytes.len(), |len| at + len);
                // `snake_case` keeps its underscores: inside a word `_` is not emphasis.
                if byte == b'_' && word(at.checked_sub(1)) && word(Some(run_end)) {
                    drawn.extend_from_slice(&bytes[at..run_end]);
                    source_at.extend(at..run_end);
                }
                at = run_end;
            }
            b'[' => at += 1,
            // A link's address (`](…)`) or reference (`][…]`) is not drawn with its label.
            b']' => {
                at = match bytes.get(at + 1) {
                    Some(b'(') => closing(at + 1, b')'),
                    Some(b'[') => closing(at + 1, b']'),
                    _ => None,
                }
                .unwrap_or(at + 1);
            }
            _ => {
                drawn.push(byte);
                source_at.push(at);
                at += 1;
            }
        }
    }
    if drawn.len() == bytes.len() {
        return None;
    }
    // Only ASCII bytes were taken out, so every character is whole.
    String::from_utf8(drawn)
        .ok()
        .map(|drawn| (drawn, source_at))
}
