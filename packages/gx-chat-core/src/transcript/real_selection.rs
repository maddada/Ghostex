//! The real text behind a selection the reader made in one masked chat field.
//!
//! CDXC:ScreenshotMode 2026-12-17 WHY: OrcDev: Copy copies the real text, agents get the real
//! text. A selection is cut out of what is drawn, so it holds the masks. It is mapped back only
//! inside the one field it was made in (a message's `text` and its `realText` twin), by position:
//! masking the twin again must give the drawn text exactly, every place the selection occurs in it
//! must map to the same real text, and neither end may fall inside a mask (a part of a mask is
//! never widened to the whole secret). Otherwise it stays as drawn. The first version looked each
//! piece up in every string the core had masked, newest first, which could hand one message's key
//! to another and widened a cut mask to its whole secret.
//! SEE-ALSO: transcript/screen_mask.rs (`chat_spans`, the masker this mirrors), packages/gx-chat-wasm
//! (`gx_real_selection` for the phone), apps/desktop/src/app/screenshot_mode.rs.

use std::ops::Range;

use crate::screen_mask::{apply_spans, MaskSpan, MaskStyle};
use crate::transcript::screen_mask::chat_spans;

/// One mask: where it sits in the drawn text and where its secret sits in the real one.
struct Mask {
    shown: Range<usize>,
    real: Range<usize>,
}

/// The masks of `shown` against `real`, or `None` unless masking `real` now draws `shown`
/// exactly (a private value added or removed since, or a different field).
fn masks_of(shown: &str, real: &str) -> Option<Vec<Mask>> {
    let spans = chat_spans(real);
    let mut masks = Vec::with_capacity(spans.len());
    let mut drawn = String::with_capacity(shown.len());
    let mut cursor = 0;
    for span in &spans {
        drawn.push_str(&real[cursor..span.start]);
        let start = drawn.len();
        let alone = MaskSpan {
            start: 0,
            end: span.end - span.start,
            ..*span
        };
        drawn.push_str(&apply_spans(
            &real[span.start..span.end],
            &[alone],
            MaskStyle::Fixed,
        ));
        masks.push(Mask {
            shown: start..drawn.len(),
            real: span.start..span.end,
        });
        cursor = span.end;
    }
    drawn.push_str(&real[cursor..]);
    (drawn == shown).then_some(masks)
}

/// Where byte `at` of the drawn text falls in the real one, or `None` when it falls inside a mask.
fn real_at(masks: &[Mask], at: usize) -> Option<usize> {
    let mut shift: isize = 0;
    for mask in masks {
        if at <= mask.shown.start {
            break;
        }
        if at < mask.shown.end {
            return None;
        }
        shift += mask.real.len() as isize - mask.shown.len() as isize;
    }
    usize::try_from(at as isize + shift).ok()
}

/// The real text behind `selected`, a run the reader selected in `shown` (one masked field), with
/// `real` that field's real twin; `None` when it cannot be mapped exactly (then the selection is
/// used as drawn) or holds no mask.
pub fn real_selection(shown: &str, real: &str, selected: &str) -> Option<String> {
    if selected.is_empty() || shown == real || !shown.contains(selected) {
        return None;
    }
    let masks = masks_of(shown, real)?;
    let mut found: Option<&str> = None;
    let mut from = 0;
    while let Some(offset) = shown[from..].find(selected) {
        let start = from + offset;
        let end = start + selected.len();
        let piece = real.get(real_at(&masks, start)?..real_at(&masks, end)?)?;
        if found.is_some_and(|earlier| earlier != piece) {
            return None;
        }
        found = Some(piece);
        from = start + shown[start..].chars().next().map_or(1, char::len_utf8);
    }
    found.filter(|piece| *piece != selected).map(str::to_string)
}

/// The real text of bytes `range` of `shown` (one masked field, `real` its twin), when the
/// renderer knows exactly where a piece it drew sits (a formula's source in a reply): `None`
/// unless masking `real` draws `shown` exactly and neither end falls inside a mask.
pub fn real_range(shown: &str, real: &str, range: Range<usize>) -> Option<String> {
    if shown == real {
        return None;
    }
    shown.get(range.clone())?;
    let masks = masks_of(shown, real)?;
    real.get(real_at(&masks, range.start)?..real_at(&masks, range.end)?)
        .map(str::to_string)
}

/// The code of the block that starts at byte `start` of `shown` and holds `code`, as the same
/// block reads in `real` (the field's real twin): the fenced and indented blocks of both are
/// listed in order by the chat's Markdown parser (markdown-rs, which the desktop's text view uses
/// too), the block is found among the drawn ones by where it starts and what it holds, and the
/// twin's block at that index is the answer. `None` when the two do not have as many blocks or the
/// block is not found, and Copy then copies it as drawn.
pub fn real_code_block(shown: &str, real: &str, start: usize, code: &str) -> Option<String> {
    let drawn = code_blocks(shown);
    let twins = code_blocks(real);
    if drawn.len() != twins.len() {
        return None;
    }
    let index = drawn
        .iter()
        .position(|(at, drawn)| *at == start && drawn == code)?;
    twins.into_iter().nth(index).map(|(_, code)| code)
}

/// Every code block of `markdown`, in order: where it starts and its code.
fn code_blocks(markdown: &str) -> Vec<(usize, String)> {
    fn walk(node: &markdown::mdast::Node, out: &mut Vec<(usize, String)>) {
        if let markdown::mdast::Node::Code(code) = node {
            if let Some(position) = &code.position {
                out.push((position.start.offset, code.value.clone()));
            }
        }
        for child in node.children().into_iter().flatten() {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    if let Ok(root) = markdown::to_mdast(markdown, &markdown::ParseOptions::gfm()) {
        walk(&root, &mut out);
    }
    out
}
