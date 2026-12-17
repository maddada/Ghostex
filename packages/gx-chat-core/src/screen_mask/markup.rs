//! Finding what to mask in Markdown, where markup can split a value.
//!
//! CDXC:ScreenshotMode 2026-12-17 WHY:
//! The chat is masked on its Markdown source, and every renderer draws that source with its markup removed. Markup inside or around a value split it for the detector while the reader saw it whole: `**Password:** abc123`, `**Password\:** abc123`, `10.20.**30**.40`, ``10.20.`30`.40``, `` `API_KEY` = `abc123` ``, `**Password:** [abc123](https://example.org)` and `[alice](https://a.org)@example.com` were drawn in full (phone and desktop reviews). So the detector also reads the text as drawn: emphasis markers (`*`, `~`, and `_` that is not inside a word), an escape's backslash, a link's `[` and its `](…)` or `][…]` taken out. It reads it twice, once with code spans' backticks kept (a code span is one value: `` **Password:** `pa,ss123` ``) and once without (a code span joins the text around it). Each mask found there covers only the drawn characters it spans in the source, never markup, and a trailing piece of only sentence punctuation (the `.` after a link) is left. A mask found on the source never covers a link's `](…)` either, so a value running into a link's address (`[--password abc123](https://a.org)`) keeps the link, and the address is read on its own. A mask over a link's syntax broke an inline command's link and drew its `ghostex-run:` address as text. Masks found on the source still apply; these passes only add.
//! SEE-ALSO: transcript/screen_mask.rs (`chat_spans`, the chat's masker), transcript/real_selection.rs (maps a selection back through the same masks).

use std::ops::Range;

use super::detect::screen_spans;
use super::span::{merge, MaskKind, MaskSpan};

/// What to mask in `text` read as Markdown: [`screen_spans`] on the source, kept off link syntax,
/// joined with the masks found on the text as drawn, each laid over the source characters it
/// covers.
pub fn markdown_spans(text: &str) -> Vec<MaskSpan> {
    let tails = link_tails(text);
    let mut spans = off_link_syntax(text, screen_spans(text), &tails);
    for keep_code_spans in [true, false] {
        let Some((drawn, source_at)) = drawn_text(text, &tails, keep_code_spans) else {
            continue;
        };
        for span in screen_spans(&drawn) {
            drawn_span(&drawn, &source_at, span, &mut spans);
        }
    }
    merge(spans)
}

/// A mask found on the drawn text, laid over the source runs its drawn bytes come from.
fn drawn_span(drawn: &str, source_at: &[usize], span: MaskSpan, spans: &mut Vec<MaskSpan>) {
    let mut pieces: Vec<(usize, usize, usize)> = Vec::new();
    for (index, at) in source_at[span.start..span.end].iter().copied().enumerate() {
        match pieces.last_mut() {
            Some((_, end, _)) if *end == at => *end = at + 1,
            _ => pieces.push((at, at + 1, span.start + index)),
        }
    }
    if let [(start, end, _)] = pieces[..] {
        // One run: the kept prefix (`sk-ant-`) is the same bytes in the source.
        spans.push(MaskSpan { start, end, ..span });
        return;
    }
    // A value cut by markup is drawn as plain masks, so no piece reads as its kind. The sentence
    // punctuation after a link or a code span is not part of it.
    if let Some(&(start, end, drawn_at)) = pieces.last() {
        let tail = &drawn[drawn_at..drawn_at + (end - start)];
        if tail
            .bytes()
            .all(|b| matches!(b, b'.' | b',' | b':' | b';' | b'!' | b'?'))
        {
            pieces.pop();
        }
    }
    for (start, end, _) in pieces {
        spans.push(MaskSpan {
            start,
            end,
            keep: 0,
            kind: MaskKind::Value,
        });
    }
}

/// `spans` with the link syntax (`](…)`, `][…]`) they run into cut out. A mask inside a link's
/// address stays; an address a mask ran into is read again on its own.
fn off_link_syntax(text: &str, spans: Vec<MaskSpan>, tails: &[Range<usize>]) -> Vec<MaskSpan> {
    if tails.is_empty() {
        return spans;
    }
    let mut out = Vec::with_capacity(spans.len());
    let mut first = 0;
    for span in spans {
        while tails.get(first).is_some_and(|tail| tail.end <= span.start) {
            first += 1;
        }
        let crossed: Vec<&Range<usize>> = tails[first..]
            .iter()
            .take_while(|tail| tail.start < span.end)
            .filter(|tail| !(tail.start + 2 <= span.start && span.end < tail.end))
            .collect();
        if crossed.is_empty() {
            out.push(span);
            continue;
        }
        let mut from = span.start;
        for tail in crossed {
            if tail.start > from {
                out.push(MaskSpan {
                    start: from,
                    end: tail.start,
                    keep: 0,
                    kind: MaskKind::Value,
                });
            }
            let address = tail.start + 2..tail.end - 1;
            out.extend(
                screen_spans(&text[address.clone()])
                    .into_iter()
                    .map(|inner| MaskSpan {
                        start: inner.start + address.start,
                        end: inner.end + address.start,
                        ..inner
                    }),
            );
            from = from.max(tail.end);
        }
        if from < span.end {
            out.push(MaskSpan {
                start: from,
                end: span.end,
                keep: 0,
                kind: MaskKind::Value,
            });
        }
    }
    merge(out)
}

/// Each link's `](address)` or `][reference]`, from its `]` to its closing bracket, on one line
/// with nesting counted. Linear: an opening bracket left before a search gave up is not searched
/// again.
fn link_tails(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut tails = Vec::new();
    let mut unclosed = [0usize; 2];
    let mut at = 0;
    while let Some(offset) = bytes[at..].iter().position(|b| *b == b']') {
        let close_at = at + offset;
        at = close_at + 1;
        let open = close_at + 1;
        let (close, slot) = match bytes.get(open) {
            Some(b'(') => (b')', 0),
            Some(b'[') => (b']', 1),
            _ => continue,
        };
        if open < unclosed[slot] {
            continue;
        }
        let mut depth = 0usize;
        let mut end = None;
        for (index, byte) in bytes[open..].iter().enumerate() {
            match *byte {
                b'\n' => break,
                byte if byte == bytes[open] => depth += 1,
                byte if byte == close => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(open + index + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        match end {
            Some(end) => {
                tails.push(close_at..end);
                at = end;
            }
            None => {
                unclosed[slot] = bytes[open..]
                    .iter()
                    .position(|b| *b == b'\n')
                    .map_or(bytes.len(), |len| open + len);
            }
        }
    }
    tails
}

/// `text` as drawn, and the source byte of each drawn byte; `None` when nothing was taken out.
fn drawn_text(
    text: &str,
    tails: &[Range<usize>],
    keep_code_spans: bool,
) -> Option<(String, Vec<usize>)> {
    let bytes = text.as_bytes();
    let word = |at: Option<usize>| {
        at.and_then(|at| bytes.get(at))
            .is_some_and(u8::is_ascii_alphanumeric)
    };
    let mut drawn = Vec::with_capacity(bytes.len());
    let mut source_at = Vec::with_capacity(bytes.len());
    let mut changed = false;
    let mut tail = tails.iter().peekable();
    let mut at = 0;
    while at < bytes.len() {
        while tail.peek().is_some_and(|next| next.end <= at) {
            tail.next();
        }
        if let Some(next) = tail.peek().filter(|next| next.start == at) {
            changed = true;
            at = next.end;
            continue;
        }
        let byte = bytes[at];
        match byte {
            b'*' | b'~' | b'_' | b'`' if byte != b'`' || !keep_code_spans => {
                let run_end = bytes[at..]
                    .iter()
                    .position(|b| *b != byte)
                    .map_or(bytes.len(), |len| at + len);
                // `snake_case` keeps its underscores: inside a word `_` is not emphasis.
                if byte == b'_' && word(at.checked_sub(1)) && word(Some(run_end)) {
                    drawn.extend_from_slice(&bytes[at..run_end]);
                    source_at.extend(at..run_end);
                } else {
                    changed = true;
                }
                at = run_end;
            }
            b'\\' if bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) => {
                changed = true;
                drawn.push(bytes[at + 1]);
                source_at.push(at + 1);
                at += 2;
            }
            b'[' | b']' => {
                changed = true;
                at += 1;
            }
            _ => {
                drawn.push(byte);
                source_at.push(at);
                at += 1;
            }
        }
    }
    if !changed {
        return None;
    }
    // Only ASCII bytes were taken out, so every character is whole.
    String::from_utf8(drawn)
        .ok()
        .map(|drawn| (drawn, source_at))
}
