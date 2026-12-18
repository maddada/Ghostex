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

use crate::screen_mask::{apply_spans, command_spans, MaskSpan, MaskStyle};
use crate::transcript::screen_mask::chat_spans;

/// One mask: where it sits in the drawn text and where its secret sits in the real one.
struct Mask {
    shown: Range<usize>,
    real: Range<usize>,
}

/// The masks of `shown` against `real`, or `None` unless masking `real` now draws `shown`
/// exactly (a private value added or removed since, or a different field). A value `shown` draws
/// as it is where `real` holds it is no mask: text the renderer adds to both after masking (an
/// issue reference's link address) reads the same in each.
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: requiring every value to be masked failed the whole message
/// once its `#123` was turned into a GitHub address holding a known value in both texts (tenth
/// review); every other byte must still match exactly.
fn masks_of(shown: &str, real: &str) -> Option<Vec<Mask>> {
    masks_with(shown, real, chat_spans(real))
}

/// [`masks_of`] with `spans` as the masks found on `real` (a shell command's, `command_spans`).
fn masks_with(shown: &str, real: &str, spans: Vec<MaskSpan>) -> Option<Vec<Mask>> {
    let mut masks = Vec::with_capacity(spans.len());
    let mut at = 0;
    let mut cursor = 0;
    for span in &spans {
        let plain = real.get(cursor..span.start)?;
        if !shown.get(at..)?.starts_with(plain) {
            return None;
        }
        at += plain.len();
        let secret = &real[span.start..span.end];
        let alone = MaskSpan {
            start: 0,
            end: secret.len(),
            ..*span
        };
        let masked = apply_spans(secret, &[alone], MaskStyle::Fixed);
        let rest = shown.get(at..)?;
        if rest.starts_with(masked.as_str()) {
            masks.push(Mask {
                shown: at..at + masked.len(),
                real: span.start..span.end,
            });
            at += masked.len();
        } else if rest.starts_with(secret) {
            at += secret.len();
        } else {
            return None;
        }
        cursor = span.end;
    }
    (shown.get(at..)? == real.get(cursor..)?).then_some(masks)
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
    selection_in_field(shown, real, selected, false)
}

/// [`field_selection`] in a field masked as chat or, with `command`, as a shell command.
fn selection_in_field(shown: &str, real: &str, selected: &str, command: bool) -> FieldSelection {
    if selected.is_empty() || !shown.contains(selected) {
        return FieldSelection::Absent;
    }
    if shown == real {
        return FieldSelection::Mapped(selected.to_string());
    }
    let spans = if command {
        command_spans(real)
    } else {
        chat_spans(real)
    };
    let Some(masks) = masks_with(shown, real, spans) else {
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
    use crate::transcript::screen_mask::{
        command_field, holds_command_input, is_display, is_kept_string_key, real_twin_key,
    };
    use serde_json::Value;
    // Each drawn string with its real text and whether it is masked as a shell command.
    fn walk<'a>(value: &'a Value, out: &mut Vec<(&'a str, &'a str, bool)>) {
        match value {
            // A text drawn with its hidden characters shown (an approval's command box): a
            // rendition of a field beside it, masked as a whole with no twin of its own, so it
            // leaves the answer to that field.
            Value::Object(entries) if is_display(entries) => {}
            Value::Object(entries) => {
                let command_input = holds_command_input(entries);
                for (key, entry) in entries {
                    if is_kept_string_key(key) && !entry.is_object() {
                        continue;
                    }
                    let command = command_field(Some(command_input), key);
                    match (entry, entries.get(&real_twin_key(key))) {
                        (Value::String(shown), Some(Value::String(real))) => {
                            out.push((shown, real, command))
                        }
                        (Value::Array(shown), Some(Value::Array(real)))
                            if shown.len() == real.len()
                                && shown.iter().chain(real).all(Value::is_string) =>
                        {
                            out.extend(shown.iter().zip(real).filter_map(|(shown, real)| {
                                Some((shown.as_str()?, real.as_str()?, command))
                            }));
                        }
                        (Value::String(shown), _) => out.push((shown, shown, command)),
                        _ => walk(entry, out),
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|item| walk(item, out)),
            Value::String(text) => out.push((text, text, false)),
            _ => {}
        }
    }
    if selected.is_empty() {
        return None;
    }
    let mut fields = Vec::new();
    walk(scope, &mut fields);
    let mut found: Option<String> = None;
    for (shown, real, command) in fields {
        match selection_in_field(shown, real, selected, command) {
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
    real_block(shown, real, start, code).map(|block| block.code)
}

/// The info string (language and meta, joined by a space) of the code block that starts at byte
/// `start` of `shown` and holds `code`, as the same block reads in `real` (the field's real twin),
/// found as [`real_code_block`] finds it: the fence header the core wrote there, whose `href` (the
/// file Open file opens) is masked in what is drawn. `None` when the block is not found.
pub fn real_code_block_info(shown: &str, real: &str, start: usize, code: &str) -> Option<String> {
    real_block(shown, real, start, code).map(|block| block.info)
}

/// One code block as the chat's Markdown parser reads it.
struct Block {
    start: usize,
    code: String,
    info: String,
}

/// The twin's block at the index of the drawn block that starts at `start` and holds `code`.
fn real_block(shown: &str, real: &str, start: usize, code: &str) -> Option<Block> {
    let drawn = code_blocks(shown);
    let twins = code_blocks(real);
    if drawn.len() != twins.len() {
        return None;
    }
    let index = drawn
        .iter()
        .position(|block| block.start == start && block.code == code)?;
    twins.into_iter().nth(index)
}

/// Every code block of `markdown`, in order: where it starts, its code and its info string.
fn code_blocks(markdown: &str) -> Vec<Block> {
    fn walk(node: &markdown::mdast::Node, out: &mut Vec<Block>) {
        if let markdown::mdast::Node::Code(code) = node {
            if let Some(position) = &code.position {
                let info = [code.lang.as_deref(), code.meta.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ");
                out.push(Block {
                    start: position.start.offset,
                    code: code.value.clone(),
                    info,
                });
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
/// real twin): every link the chat's Markdown parser finds in `shown` with that address (a labelled
/// link, a reference to a definition, an autolink or a bare address) is mapped by its own position
/// to `real`, parsed whole, and the link that sits exactly there gives the address. The answer is
/// that address when every such link gives the same one; `None` (the link then opens as drawn)
/// when one can't be mapped, or two links drawn alike hold different real addresses, since a click
/// names only the address.
///
/// CDXC:ScreenshotMode 2026-12-18 WHY: the mask also covers a link's address (it is chat text a
/// renderer may draw), so opening, copying or looking up a link needs its real address. Pairing
/// links by their order broke when the mask made a label equal its address or stopped a bare
/// address from parsing as a link (ninth review); each link's own position does not move. Parsing
/// the mapped piece on its own lost links wrapped over quoted lines and reference links, whose
/// address sits in a definition elsewhere (tenth review), so both texts are parsed whole.
pub fn real_link(shown: &str, real: &str, href: &str) -> Option<String> {
    RealLinks::new(shown, real).get(href)
}

/// [`real_link`] for every link of one masked field at once: both texts are parsed and masked
/// once, so a reply with many links resolves each by a lookup.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: the chat resolves every link it draws, and parsing and masking the whole reply again for each one took a second for a reply with 256 masked commands (desktop review).
pub struct RealLinks {
    /// Each drawn address with its real one, `None` when a link drawn with it can't be mapped or
    /// two hold different real addresses.
    by_href: std::collections::HashMap<String, Option<String>>,
}

impl RealLinks {
    pub fn new(shown: &str, real: &str) -> Self {
        let mut by_href = std::collections::HashMap::new();
        if shown == real {
            return Self { by_href };
        }
        let drawn = link_spans(shown);
        if drawn.is_empty() {
            return Self { by_href };
        }
        let masks = masks_of(shown, real);
        let twins: std::collections::HashMap<(usize, usize), String> = link_spans(real)
            .into_iter()
            .map(|(range, url)| ((range.start, range.end), url))
            .collect();
        // The shift from drawn to real positions after each mask, for a binary search.
        let mut shifts = Vec::new();
        if let Some(masks) = &masks {
            let mut shift: isize = 0;
            for mask in masks {
                shift += mask.real.len() as isize - mask.shown.len() as isize;
                shifts.push(shift);
            }
        }
        let real_at = |at: usize| -> Option<usize> {
            let masks = masks.as_ref()?;
            let before = masks.partition_point(|mask| mask.shown.start < at);
            if before > 0 && masks[before - 1].shown.end > at {
                return None;
            }
            let shift = if before == 0 { 0 } else { shifts[before - 1] };
            usize::try_from(at as isize + shift).ok()
        };
        for (range, url) in drawn {
            let found = (|| {
                let at = (real_at(range.start)?, real_at(range.end)?);
                twins.get(&at).cloned()
            })();
            let entry = by_href.entry(url).or_insert(found.clone());
            if *entry != found {
                *entry = None;
            }
        }
        Self { by_href }
    }

    /// The real address of link `href` as drawn, or `None` when it is the same or can't be found.
    pub fn get(&self, href: &str) -> Option<String> {
        self.by_href
            .get(href)
            .cloned()
            .flatten()
            .filter(|url| url != href)
    }
}

/// A bare address ends at the wide punctuation the chat view ends it at (`…`, `，`;
/// `transcript::markdown_links::ends_bare_link`), so `https://a.org/?token=abc123…` opens without
/// its ellipsis, as it is drawn: cut and trimmed as the renderer cuts it, and no link at all when
/// the cut would fall inside its host.
fn bare_link_end(
    markdown: &str,
    range: Range<usize>,
    url: String,
) -> Option<(Range<usize>, String)> {
    use crate::transcript::markdown_links::{bare_link_len, ends_bare_link, ends_in_host};
    let Some(source) = markdown.get(range.clone()) else {
        return Some((range, url));
    };
    if source.starts_with(['[', '<']) || !url.ends_with(source) {
        return Some((range, url));
    }
    let Some((cut, end)) = source
        .char_indices()
        .find(|(_, character)| ends_bare_link(*character))
        .filter(|(cut, _)| *cut > 0)
    else {
        return Some((range, url));
    };
    let address = &source[..cut];
    let after = source[cut + end.len_utf8()..].chars().next();
    if ends_in_host(address, end, after) {
        return None;
    }
    let length = bare_link_len(address)?;
    let url_cut = url.len() - (source.len() - length);
    Some((
        range.start..range.start + length,
        url[..url_cut].to_string(),
    ))
}

/// Every link of `markdown` with where its source sits and its address, in order: a reference
/// link (`[label][ref]`) takes the address of the first definition of its identifier, as the text
/// view resolves it, and one without a definition is left out.
fn link_spans(markdown: &str) -> Vec<(Range<usize>, String)> {
    use markdown::mdast::Node;
    use std::collections::HashMap;
    type Found = (Range<usize>, Result<String, String>);
    fn walk(node: &Node, links: &mut Vec<Found>, definitions: &mut HashMap<String, String>) {
        match node {
            Node::Link(link) => {
                if let Some(position) = &link.position {
                    links.push((
                        position.start.offset..position.end.offset,
                        Ok(link.url.clone()),
                    ));
                }
            }
            Node::LinkReference(reference) => {
                if let Some(position) = &reference.position {
                    links.push((
                        position.start.offset..position.end.offset,
                        Err(reference.identifier.clone()),
                    ));
                }
            }
            Node::Definition(definition) => {
                definitions
                    .entry(definition.identifier.clone())
                    .or_insert_with(|| definition.url.clone());
            }
            _ => {}
        }
        for child in node.children().into_iter().flatten() {
            walk(child, links, definitions);
        }
    }
    let mut links = Vec::new();
    let mut definitions = HashMap::new();
    if let Ok(root) = markdown::to_mdast(markdown, &markdown::ParseOptions::gfm()) {
        walk(&root, &mut links, &mut definitions);
    }
    links
        .into_iter()
        .filter_map(|(range, url)| match url {
            Ok(url) => bare_link_end(markdown, range, url),
            Err(identifier) => definitions.get(&identifier).map(|url| (range, url.clone())),
        })
        .collect()
}
