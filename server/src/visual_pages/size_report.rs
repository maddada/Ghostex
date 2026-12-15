//! What makes a Live page as large as it is, biggest first, for `ghostex visual check` and the
//! too-large refusal of `ghostex show`.
//!
//! CDXC:SessionChat 2026-12-15 DECISION:
//! User approved "Size, biggest first" (Q1611): the check reports the finished page's size, the space left under the 8 MiB limit (which stays) and the largest embedded items first (each local image by the path the page writes, inline scripts, styles and written-in images, what Ghostex adds), so an author knows what to shrink before publishing fails.

use std::path::Path;

use super::{builtin::current_block, prepare::embedded_image_sizes, store::VISUAL_PAGE_MAX_BYTES};

/// Items smaller than this are folded into "the rest of your HTML".
const SMALL_ITEM_BYTES: usize = 16 * 1024;
/// How many items the report names.
const LISTED_ITEMS: usize = 6;

pub(crate) struct SizeReport {
    /// The finished page in bytes: measured when it was prepared, estimated otherwise.
    pub(crate) total: usize,
    /// What makes it up, biggest first; the last ones are what Ghostex adds and the rest.
    pub(crate) items: Vec<(String, usize)>,
}

/// The report for `source` (the HTML as written) whose images resolve against `base_dir`.
/// `prepared` is the finished page's size when preparing it worked.
pub(crate) fn size_report(source: &str, base_dir: &Path, prepared: Option<usize>) -> SizeReport {
    let mut items: Vec<(String, usize)> = embedded_image_sizes(source, base_dir)
        .into_iter()
        .map(|(written, size)| {
            let shown = Path::new(&written)
                .strip_prefix(base_dir)
                .map(|relative| relative.display().to_string())
                .unwrap_or(written);
            (shown, size)
        })
        .collect();
    let images: usize = items.iter().map(|(_, size)| size).sum();
    items.extend(inline_blocks(source));
    let ghostex = current_block().len();
    let total = prepared.unwrap_or(source.len() + images + ghostex);
    items.push((
        "added by Ghostex (look, picks and send bar)".to_string(),
        ghostex,
    ));
    let named: usize = items
        .iter()
        .filter(|(_, size)| *size >= SMALL_ITEM_BYTES)
        .map(|(_, size)| size)
        .sum();
    items.retain(|(_, size)| *size >= SMALL_ITEM_BYTES);
    items.push((
        "the rest of your HTML".to_string(),
        total.saturating_sub(named),
    ));
    items.sort_by(|a, b| b.1.cmp(&a.1));
    items.truncate(LISTED_ITEMS);
    SizeReport { total, items }
}

impl SizeReport {
    /// "Size: 0.61 MiB of 8 MiB, 7.39 MiB left" and one line per item.
    pub(crate) fn lines(&self) -> Vec<String> {
        let left = VISUAL_PAGE_MAX_BYTES as i64 - self.total as i64;
        let mut lines = vec![if left >= 0 {
            format!(
                "Size: {} of 8 MiB, {} left",
                mib(self.total),
                mib(left as usize)
            )
        } else {
            format!(
                "Size: {} of 8 MiB, {} over the limit",
                mib(self.total),
                mib(left.unsigned_abs() as usize)
            )
        }];
        for (label, size) in &self.items {
            lines.push(format!("  {:>9}  {label}", mib(*size)));
        }
        lines
    }
}

fn mib(bytes: usize) -> String {
    if bytes < 100 * 1024 {
        format!("{} KiB", bytes.div_ceil(1024))
    } else {
        format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Inline `<script>` and `<style>` blocks and images written into the page as `data:` URIs, each
/// with the line it starts on.
fn inline_blocks(source: &str) -> Vec<(String, usize)> {
    let lower = source.to_ascii_lowercase();
    let line_of = |at: usize| source[..at].bytes().filter(|b| *b == b'\n').count() + 1;
    let mut out = Vec::new();
    for (tag, label) in [("script", "inline script"), ("style", "inline style")] {
        let open = format!("<{tag}");
        let close = format!("</{tag}");
        let mut index = 0;
        while let Some(offset) = lower[index..].find(&open) {
            let at = index + offset;
            let Some(head_end) = lower[at..].find('>').map(|end| at + end + 1) else {
                break;
            };
            let end = lower[head_end..]
                .find(&close)
                .map_or(source.len(), |end| head_end + end);
            let is_tag = lower[at + open.len()..]
                .chars()
                .next()
                .is_some_and(|c| c == '>' || c.is_ascii_whitespace());
            if is_tag && !lower[at..head_end].contains(" src=") {
                out.push((format!("{label} at line {}", line_of(at)), end - head_end));
            }
            index = end.max(at + 1);
        }
    }
    let mut index = 0;
    while let Some(offset) = lower[index..].find("data:image/") {
        let at = index + offset;
        let end = source[at..]
            .find(|c: char| matches!(c, '"' | '\'' | ')' | ' ' | '\n'))
            .map_or(source.len(), |end| at + end);
        out.push((
            format!("image written into the page at line {}", line_of(at)),
            end - at,
        ));
        index = end;
    }
    out
}
