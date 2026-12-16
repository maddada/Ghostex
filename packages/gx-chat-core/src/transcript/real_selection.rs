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

/// How a selection reads in one masked field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldSelection {
    /// The field does not hold the selection as drawn.
    Absent,
    /// Every place the field holds it maps exactly to this real text (the selection itself when
    /// it covers no mask).
    Mapped(String),
    /// The field holds it, but not every place maps exactly to the same real text.
    Unsure,
}

/// How `selected`, a run the reader selected in `shown` (one masked field, `real` its real twin),
/// reads in that field ([`FieldSelection`]).
pub fn field_selection(shown: &str, real: &str, selected: &str) -> FieldSelection {
    if selected.is_empty() || !shown.contains(selected) {
        return FieldSelection::Absent;
    }
    if shown == real {
        return FieldSelection::Mapped(selected.to_string());
    }
    let Some(masks) = masks_of(shown, real) else {
        return FieldSelection::Unsure;
    };
    let mut found: Option<&str> = None;
    let mut from = 0;
    while let Some(offset) = shown[from..].find(selected) {
        let start = from + offset;
        let end = start + selected.len();
        let Some(piece) = real_at(&masks, start)
            .zip(real_at(&masks, end))
            .and_then(|(start, end)| real.get(start..end))
        else {
            return FieldSelection::Unsure;
        };
        if found.is_some_and(|earlier| earlier != piece) {
            return FieldSelection::Unsure;
        }
        found = Some(piece);
        from = start + shown[start..].chars().next().map_or(1, char::len_utf8);
    }
    found.map_or(FieldSelection::Absent, |piece| {
        FieldSelection::Mapped(piece.to_string())
    })
}

/// The real text behind `selected` in one masked field: `None` unless it maps exactly and differs
/// from what is drawn (then the selection is used as drawn).
pub fn real_selection(shown: &str, real: &str, selected: &str) -> Option<String> {
    match field_selection(shown, real, selected) {
        FieldSelection::Mapped(piece) if piece != selected => Some(piece),
        _ => None,
    }
}

/// The real text behind `selected`, a selection made somewhere inside `scope` (one message or card
/// of the chat document): every drawn string of `scope` that holds it is asked, a field with a
/// real twin by position ([`field_selection`]) and a field without one as itself. `None` unless
/// all of them agree on one real text that differs from the selection; a selection no single
/// field holds (across fields or formatting) is used as drawn.
///
/// CDXC:ScreenshotMode 2026-12-18 WHY: the first scoped version asked only the fields with a twin,
/// so `~` selected in a reply's plain text mapped through a masked home folder in the same
/// message's thinking and copied `/home/…`. A field that draws the selection unmasked now votes
/// for it as it is, and any disagreement or doubt copies what is on screen.
pub fn real_selection_in_scope(scope: &serde_json::Value, selected: &str) -> Option<String> {
    use crate::transcript::screen_mask::{is_display, is_kept_string_key, real_twin_key};
    use serde_json::Value;
    fn walk<'a>(value: &'a Value, out: &mut Vec<(&'a str, &'a str)>) {
        match value {
            // A text drawn with its hidden characters shown (an approval's command box): a
            // rendition of a field beside it, masked as a whole with no twin of its own, so it
            // leaves the answer to that field.
            Value::Object(entries) if is_display(entries) => {}
            Value::Object(entries) => {
                for (key, entry) in entries {
                    if is_kept_string_key(key) && !entry.is_object() {
                        continue;
                    }
                    match (entry, entries.get(&real_twin_key(key))) {
                        (Value::String(shown), Some(Value::String(real))) => {
                            out.push((shown, real))
                        }
                        (Value::Array(shown), Some(Value::Array(real)))
                            if shown.len() == real.len()
                                && shown.iter().chain(real).all(Value::is_string) =>
                        {
                            out.extend(shown.iter().zip(real).filter_map(|(shown, real)| {
                                Some((shown.as_str()?, real.as_str()?))
                            }));
                        }
                        (Value::String(shown), _) => out.push((shown, shown)),
                        _ => walk(entry, out),
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|item| walk(item, out)),
            Value::String(text) => out.push((text, text)),
            _ => {}
        }
    }
    if selected.is_empty() {
        return None;
    }
    let mut fields = Vec::new();
    walk(scope, &mut fields);
    let mut found: Option<String> = None;
    for (shown, real) in fields {
        match field_selection(shown, real, selected) {
            FieldSelection::Absent => {}
            FieldSelection::Unsure => return None,
            FieldSelection::Mapped(piece) => {
                if found.as_ref().is_some_and(|earlier| *earlier != piece) {
                    return None;
                }
                found = Some(piece);
            }
        }
    }
    found.filter(|piece| piece != selected)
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

/// The real address of link `href` drawn in `shown`, read from the same link of `real` (the field's
/// real twin): the labelled links of both are listed in order by the chat's Markdown parser, and
/// every drawn link with that address must pair with one same real address. A bare address, which
/// is drawn as its own words, maps by position like a selection (`real_selection`). `None` when
/// the two do not have as many labelled links, or the address pairs with different real ones, and
/// the link then opens as drawn.
///
/// CDXC:ScreenshotMode 2026-12-18 WHY: the mask also covers a link's address (it is chat text a
/// renderer may draw), so opening, copying or looking up a link needs its real address, found by
/// position like a code block (`real_code_block`), never by looking the masked address up.
pub fn real_link(shown: &str, real: &str, href: &str) -> Option<String> {
    let drawn = link_urls(shown);
    let twins = link_urls(real);
    // A bare address is drawn as its own words (and a masked one may no longer parse as an
    // address), so it maps by position like a selection.
    if !drawn.iter().any(|url| url == href) {
        return real_selection(shown, real, href);
    }
    if drawn.len() != twins.len() {
        return None;
    }
    let mut found: Option<&String> = None;
    for (drawn, twin) in drawn.iter().zip(&twins) {
        if drawn == href {
            match found {
                Some(seen) if seen != twin => return None,
                _ => found = Some(twin),
            }
        }
    }
    found.cloned()
}

/// The address of every link of `markdown` written with a label (`[label](address)`), in order;
/// bare addresses and autolinks, which draw their address, are left out.
fn link_urls(markdown: &str) -> Vec<String> {
    fn walk(node: &markdown::mdast::Node, out: &mut Vec<String>) {
        if let markdown::mdast::Node::Link(link) = node {
            let bare = matches!(
                link.children.as_slice(),
                [markdown::mdast::Node::Text(label)]
                    if link.url == label.value
                        || link.url == format!("http://{}", label.value)
                        || link.url == format!("mailto:{}", label.value)
            );
            if !bare {
                out.push(link.url.clone());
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
