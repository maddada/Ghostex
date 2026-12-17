//! Finding what to mask in Markdown, where markup can split a value.
//!
//! CDXC:ScreenshotMode 2026-12-17 WHY:
//! The chat is masked on its Markdown source, and every renderer draws that source with its markup removed. Markup inside or around a value split it for the detector while the reader saw it whole: `**Password:** abc123`, `Password: **abc123**`, `**Password\:** abc123`, `10.20.**30**.40` and `**Password:** [abc123](https://example.org)` were drawn in full (phone and desktop reviews). The detector also runs on the text as drawn: emphasis markers (`*`, `~`, and `_` that is not inside a word) and the backslash of an escape taken out, a link's `[` taken out and its `](…)` or `][…]` read as a word break. Each mask found there covers only the drawn characters it spans in the source, never the markup between them: a mask that swallowed a link's address broke an inline command's link and drew its address (`ghostex-run:…`) as text. Backticks and pipes stay, so code spans and table cells still end a value. Masks found on the source still apply; this pass only adds.
//! SEE-ALSO: transcript/screen_mask.rs (`chat_spans`, the chat's masker), transcript/real_selection.rs (maps a selection back through the same masks).

use super::detect::screen_spans;
use super::span::{merge, MaskKind, MaskSpan};

/// What to mask in `text` read as Markdown: [`screen_spans`] on the source, joined with the masks
/// found on the text as drawn, each laid over the source characters it covers.
pub fn markdown_spans(text: &str) -> Vec<MaskSpan> {
    let mut spans = screen_spans(text);
    let Some((drawn, source_at)) = drawn_text(text) else {
        return spans;
    };
    for span in screen_spans(&drawn) {
        // The source runs the span's drawn bytes come from, split where markup was taken out.
        let mut pieces: Vec<(usize, usize)> = Vec::new();
        for at in source_at[span.start..span.end].iter().flatten().copied() {
            match pieces.last_mut() {
                Some((_, end)) if *end == at => *end = at + 1,
                _ => pieces.push((at, at + 1)),
            }
        }
        if let [(start, end)] = pieces[..] {
            // One run: the kept prefix (`sk-ant-`) is the same bytes in the source.
            let keep = if source_at[span.start] == Some(start) {
                span.keep
            } else {
                0
            };
            spans.push(MaskSpan {
                start,
                end,
                keep,
                kind: span.kind,
            });
            continue;
        }
        // A value cut by markup is drawn as plain masks, so no piece reads as its kind.
        for (start, end) in pieces {
            spans.push(MaskSpan {
                start,
                end,
                keep: 0,
                kind: MaskKind::Value,
            });
        }
    }
    merge(spans)
}

/// `text` as drawn, and the source byte of each drawn byte (`None` for a word break standing for
/// a link's address); `None` when nothing was taken out.
fn drawn_text(text: &str) -> Option<(String, Vec<Option<usize>>)> {
    let bytes = text.as_bytes();
    let word = |at: Option<usize>| {
        at.and_then(|at| bytes.get(at))
            .is_some_and(u8::is_ascii_alphanumeric)
    };
    // Where a search for a closing bracket last gave up (the end of its line): an opening bracket
    // before it is not searched again, which keeps the walk linear.
    let mut unclosed = [0usize; 2];
    let mut closing = |open: usize| {
        let (close, slot) = match bytes[open] {
            b'(' => (b')', 0),
            _ => (b']', 1),
        };
        if open < unclosed[slot] {
            return None;
        }
        let mut depth = 0usize;
        for (offset, byte) in bytes[open..].iter().enumerate() {
            match *byte {
                b'\n' => {
                    unclosed[slot] = open + offset;
                    return None;
                }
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
        unclosed[slot] = bytes.len();
        None
    };
    let mut drawn = Vec::with_capacity(bytes.len());
    let mut source_at = Vec::with_capacity(bytes.len());
    let mut changed = false;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match byte {
            b'*' | b'~' | b'_' => {
                let run_end = bytes[at..]
                    .iter()
                    .position(|b| *b != byte)
                    .map_or(bytes.len(), |len| at + len);
                // `snake_case` keeps its underscores: inside a word `_` is not emphasis.
                if byte == b'_' && word(at.checked_sub(1)) && word(Some(run_end)) {
                    drawn.extend_from_slice(&bytes[at..run_end]);
                    source_at.extend((at..run_end).map(Some));
                } else {
                    changed = true;
                }
                at = run_end;
            }
            b'\\' if bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) => {
                changed = true;
                drawn.push(bytes[at + 1]);
                source_at.push(Some(at + 1));
                at += 2;
            }
            b'[' => {
                changed = true;
                at += 1;
            }
            b']' => {
                changed = true;
                match bytes.get(at + 1) {
                    Some(b'(' | b'[') => match closing(at + 1) {
                        Some(end) => {
                            drawn.push(b' ');
                            source_at.push(None);
                            at = end;
                        }
                        None => at += 1,
                    },
                    _ => at += 1,
                }
            }
            _ => {
                drawn.push(byte);
                source_at.push(Some(at));
                at += 1;
            }
        }
    }
    if !changed {
        return None;
    }
    // Only ASCII bytes were taken out or added, so every character is whole.
    String::from_utf8(drawn)
        .ok()
        .map(|drawn| (drawn, source_at))
}
