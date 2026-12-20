//! Drawing the masked copy of a text.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY:
//! Two looks. Labels and chat use a fixed-width mask per kind (`sk-ant-••••••••`, `m•••3@•••••.•••` as Hide emails already draws, `•••.•••.•••.•••`, `~` for the home folder), so the length of a value gives nothing away. Terminals keep every character cell (`MaskStyle::Cells`): changing the width would break the cursor, selection and the boxes agent screens draw.

use std::borrow::Cow;

use super::detect::screen_spans;
use super::span::{MaskKind, MaskSpan};

const BULLET: char = '•';
const FIXED: &str = "••••••••";

/// How a mask is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskStyle {
    /// A fixed mask per kind, whatever the length (labels, chat).
    Fixed,
    /// One bullet per character, so every character cell stays (terminals).
    Cells,
}

/// `text` masked for the screen with fixed-width masks; borrowed when nothing needs masking.
pub fn mask_text(text: &str) -> Cow<'_, str> {
    mask_text_with(text, MaskStyle::Fixed)
}

/// `text` masked keeping one character per original character.
pub fn mask_text_cells(text: &str) -> Cow<'_, str> {
    mask_text_with(text, MaskStyle::Cells)
}

pub fn mask_text_with(text: &str, style: MaskStyle) -> Cow<'_, str> {
    let spans = screen_spans(text);
    if spans.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(apply_spans(text, &spans, style))
    }
}

/// `text` with `spans` (sorted, not overlapping) masked in `style`.
pub fn apply_spans(text: &str, spans: &[MaskSpan], style: MaskStyle) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for span in spans {
        if span.start < cursor || span.end > text.len() {
            continue;
        }
        out.push_str(&text[cursor..span.start]);
        let body = &text[span.start..span.end];
        match style {
            MaskStyle::Fixed => push_fixed(&mut out, body, span),
            MaskStyle::Cells => {
                let keep = clamp_keep(body, span.keep);
                // An address keeps its `@`, dots and colons, so the kind still reads.
                let structural = matches!(
                    span.kind,
                    MaskKind::Email | MaskKind::Target | MaskKind::Ipv4 | MaskKind::Ipv6
                );
                out.push_str(&body[..keep]);
                out.extend(body[keep..].chars().map(|c| match c {
                    '\n' | '\r' => c,
                    '@' | '.' | ':' if structural => c,
                    _ => BULLET,
                }));
            }
        }
        cursor = span.end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn clamp_keep(body: &str, keep: usize) -> usize {
    let mut keep = keep.min(body.len());
    while !body.is_char_boundary(keep) {
        keep -= 1;
    }
    keep
}

fn push_fixed(out: &mut String, body: &str, span: &MaskSpan) {
    match span.kind {
        MaskKind::Email => match body.find('@') {
            // Hide emails' own look (gx-core `mask_account_text`, CDXC:AgentProviders 2026-09-10).
            Some(at) if at > 0 => {
                let local: Vec<char> = body[..at].chars().collect();
                out.push(local[0]);
                out.push_str("•••");
                if local.len() > 1 {
                    out.push(local[local.len() - 1]);
                }
                out.push_str("@•••••.•••");
            }
            _ => out.push_str(FIXED),
        },
        MaskKind::Target => out.push_str("•••@•••"),
        MaskKind::Ipv4 => out.push_str("•••.•••.•••.•••"),
        MaskKind::Ipv6 => out.push_str("••••:••••::••••"),
        MaskKind::HomeFolder => out.push('~'),
        // No line breaks added: the text may be a JSON string inside a chat's visual block.
        MaskKind::PrivateKey => out.push_str(FIXED),
        // The group's number after the mask, so the labels of different groups never read alike
        // and each reference still finds its own definition (`markup.rs`).
        //
        // CDXC:ScreenshotMode 2026-12-19 WHY: one more bullet per group made every label longer than the one before, so 10,000 email reference links (a 494 KB reply) drew 287 MB in 1.7 s (17 Dec review of #1771). A number keeps them apart in at most ten characters.
        MaskKind::Reference(group) => {
            out.push_str(FIXED);
            if group > 0 {
                out.push_str(&group.to_string());
            }
        }
        MaskKind::Key | MaskKind::Jwt | MaskKind::Known | MaskKind::Value => {
            let keep = clamp_keep(body, span.keep);
            out.push_str(&body[..keep]);
            out.push_str(FIXED);
        }
    }
}
