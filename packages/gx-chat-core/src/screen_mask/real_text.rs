//! The real text behind what Broadcast mode masked, for the actions that must use it.
//!
//! CDXC:ScreenshotMode 2026-12-17 WHY: masking is display only (OrcDev: Copy copies the real text,
//! agents get the real text), but a renderer acts on pieces it cut out of the masked text it
//! draws: a reply's code block or inline command (Copy, Paste in terminal, Run in terminal), a
//! table's source or CSV, a visual's or a formula's source. Running or pasting dots would even run
//! the wrong command. So every masking of a chat string is remembered here with the real string
//! and where each mask sits, and [`real_text_of`] turns any piece of a masked string back into the
//! same piece of the real one: a position outside the masks moves by the length the masks before
//! it changed, and an end inside a mask moves to that mask's end. The desktop and the web build run
//! the core in their own process and call it directly; the phone's chat core WebView answers it
//! through `gx_real_text_of` (packages/gx-chat-wasm). Whole fields also carry their real text as
//! `real<Field>` twins (transcript/screen_mask.rs), which need no lookup.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use super::{apply_spans, screen_spans, MaskStyle};

/// How many masked strings are remembered; the oldest are forgotten first.
const REMEMBERED: usize = 4096;

/// One masked string: the real string and, per mask, `(masked start, masked end, real start, real
/// end)` in bytes.
struct Masked {
    real: String,
    masks: Vec<(usize, usize, usize, usize)>,
}

#[derive(Default)]
struct Registry {
    by_masked: HashMap<String, Masked>,
    order: VecDeque<String>,
}

static REGISTRY: Mutex<Option<Registry>> = Mutex::new(None);

/// `text` masked as labels and chat draw it (fixed-width masks), remembered for [`real_text_of`].
/// Borrowed when nothing is masked.
pub fn mask_text_remembered(text: &str) -> std::borrow::Cow<'_, str> {
    let spans = screen_spans(text);
    if spans.is_empty() {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut masked = String::with_capacity(text.len());
    let mut masks = Vec::with_capacity(spans.len());
    let mut cursor = 0;
    for span in &spans {
        if span.start < cursor || span.end > text.len() {
            continue;
        }
        masked.push_str(&text[cursor..span.start]);
        let start = masked.len();
        let piece = super::MaskSpan {
            start: 0,
            end: span.end - span.start,
            ..*span
        };
        masked.push_str(&apply_spans(
            &text[span.start..span.end],
            &[piece],
            MaskStyle::Fixed,
        ));
        masks.push((start, masked.len(), span.start, span.end));
        cursor = span.end;
    }
    masked.push_str(&text[cursor..]);
    remember(&masked, text, masks);
    std::borrow::Cow::Owned(masked)
}

fn remember(masked: &str, real: &str, masks: Vec<(usize, usize, usize, usize)>) {
    let mut registry = REGISTRY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let registry = registry.get_or_insert_with(Registry::default);
    if registry
        .by_masked
        .insert(
            masked.to_string(),
            Masked {
                real: real.to_string(),
                masks,
            },
        )
        .is_none()
    {
        registry.order.push_back(masked.to_string());
    }
    while registry.order.len() > REMEMBERED {
        if let Some(oldest) = registry.order.pop_front() {
            registry.by_masked.remove(&oldest);
        }
    }
}

/// The real text of `shown`, a masked string or any piece of one, or `None` when `shown` holds
/// no mask Ghostex made (it is already the real text). When the same masked piece stands in
/// several strings, the one masked last answers.
pub fn real_text_of(shown: &str) -> Option<String> {
    if !shown.contains('•') && !shown.contains('~') {
        return None;
    }
    let registry = REGISTRY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let registry = registry.as_ref()?;
    if let Some(found) = registry.by_masked.get(shown) {
        return Some(found.real.clone());
    }
    for masked in registry.order.iter().rev() {
        let Some(at) = masked.find(shown) else {
            continue;
        };
        let found = &registry.by_masked[masked];
        let start = real_position(found, at, false);
        let end = real_position(found, at + shown.len(), true);
        return found.real.get(start..end).map(str::to_string);
    }
    None
}

/// Where byte `at` of the masked string falls in the real one: moved by every mask before it, and
/// to a mask's start (`end` false) or end (`end` true) when it falls inside one.
fn real_position(found: &Masked, at: usize, end: bool) -> usize {
    let mut shift: isize = 0;
    for &(masked_start, masked_end, real_start, real_end) in &found.masks {
        if at <= masked_start {
            break;
        }
        if at < masked_end {
            return if end { real_end } else { real_start };
        }
        shift += (real_end - real_start) as isize - (masked_end - masked_start) as isize;
    }
    (at as isize + shift).max(0) as usize
}
