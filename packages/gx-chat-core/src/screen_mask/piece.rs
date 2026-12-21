//! Masking one piece of a text that is drawn in pieces.
//!
//! CDXC:ScreenshotMode 2026-12-17 WHY: an approval's command is drawn as runs (text, a marker for a
//! hidden character, the start and end of a long command around a gap). Masking each run on its
//! own misses a key the run boundary cuts in two (the end of `sk-ant-…` alone reads as nothing).
//! The masks are found once on the whole text and each run takes its part of them.

use std::borrow::Cow;

use super::render::{apply_spans, MaskStyle};
use super::span::MaskSpan;

/// `piece`, which sits at byte `at` of a text whose masks are `spans` (sorted, from
/// `screen_spans` on that whole text), masked as its part of that text: every mask that reaches
/// into it, cut to it. Borrowed when no mask reaches it.
pub fn mask_piece<'a>(
    spans: &[MaskSpan],
    at: usize,
    piece: &'a str,
    style: MaskStyle,
) -> Cow<'a, str> {
    let end = at + piece.len();
    let local: Vec<MaskSpan> = spans
        .iter()
        .filter(|span| span.start < end && span.end > at)
        .map(|span| {
            let start = span.start.max(at);
            let stop = span.end.min(end);
            MaskSpan {
                start: start - at,
                end: stop - at,
                keep: (span.start + span.keep)
                    .saturating_sub(start)
                    .min(stop - start),
                kind: span.kind,
            }
        })
        .collect();
    if local.is_empty() {
        Cow::Borrowed(piece)
    } else {
        Cow::Owned(apply_spans(piece, &local, style))
    }
}
