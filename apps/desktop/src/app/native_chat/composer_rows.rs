//! The chat box's shape: always the text on top and the model and buttons on a row below it, and how
//! many lines of text it shows.
//! The numbers are the chat core's (`packages/gx-chat-core/src/composer/layout.rs`, which also has
//! the user's decision).

use super::{appearance::ChatAppearance, state::NativeChatView};
use ghostex_gx_chat_core::composer::layout::{
    EXPAND_SHOWS_FROM_LINES, INBOX_FOLDS_PAST_LINES, composer_max_lines, composer_min_lines,
};
use gpui::{Context, Window, px};

/// The box's corners, the same as the Inbox card's above it (work_cards/).
pub(super) const COMPOSER_RADIUS: f32 = 12.0;
/// The round buttons of the box's row.
pub(super) const BUTTON_SIZE: f32 = 30.0;
/// The space between those buttons.
pub(super) const BUTTON_GAP: f32 = 6.0;
/// The box's inner edge to its controls.
pub(super) const PAD: f32 = 8.0;
/// What the text adds to `PAD` on either side.
pub(super) const TEXT_INSET: f32 = 6.0;
/// The room above the first thing in the box.
pub(super) const PAD_TOP: f32 = 10.0;
/// The space between the text and the controls below it. The text's line box and the buttons' round
/// shape already leave air there, so it is tighter than the gap between the box's other parts.
pub(super) const CONTROLS_GAP: f32 = 4.0;
/// The space between the options and the buttons.
pub(super) const ROW_GAP: f32 = 8.0;
/// CDXC:SessionChat 2026-12-25 DECISION: User, of the scroll bar standing left of the expand button's column: "Why is the scroll bar in the wrong spot here? It used to be always on the very right. Now it's being pushed. This is wrong." The text field always reaches this close to the box's right edge, and whatever stands at the text's top right takes its room from the field's own right padding, which the field's scroll bar ignores (the expand button did until 2026-12-31, when it moved to the row, toolbar.rs). Never put a sibling beside the field to make that room: it narrows the field and moves the bar.
pub(super) const SCROLLBAR_EDGE: f32 = 3.0;
/// The field's right padding: with `SCROLLBAR_EDGE` it ends the text where the box's other parts
/// end, 2px in.
pub(super) const FIELD_PAD_RIGHT: f32 = PAD + TEXT_INSET - SCROLLBAR_EDGE + 2.0;
/// The room under the box, to the pane's bottom. The maximized box stands on it too (maximized.rs).
pub(super) const BOX_BOTTOM: f32 = 12.0;
/// The text's own size, unscaled.
const TEXT_SIZE: f32 = 14.0;
/// Room the field keeps right of its text: the scrollbar's 2px and the caret.
const FIELD_SLACK: f32 = 10.0;
/// How much of a draft is measured. Past it only its line breaks count: any visible text this long
/// already has `MAX_COUNTED_LINES` lines, but characters without a width have none.
const MEASURED_BYTES: usize = 4_000;
const MAX_COUNTED_LINES: usize = EXPAND_SHOWS_FROM_LINES;

/// The box's shape this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ComposerRows {
    /// The text's lines at the box's full width, counted no further than `MAX_COUNTED_LINES`.
    pub(super) lines: usize,
    /// How many lines the box shows however short its text.
    pub(super) min_lines: usize,
    /// How many lines the box shows before its text scrolls.
    pub(super) max_lines: usize,
}

impl Default for ComposerRows {
    fn default() -> Self {
        Self {
            lines: 1,
            min_lines: 1,
            max_lines: 7,
        }
    }
}

impl NativeChatView {
    /// Counts the lines from the text and the room alone, never from what was drawn last.
    pub(super) fn sync_composer_rows(
        &mut self,
        p: &ChatAppearance,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let s = p.scale;
        let draft = self
            .input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let text = self.composer_text_as_drawn(&draft);
        let width = self.composer_bounds.get().size.width.as_f32();
        let inner = (width - 2.0 - PAD * 2.0 * s).max(0.0);
        let full = (inner - (TEXT_INSET * 2.0 + FIELD_SLACK) * s).max(1.0);
        // Before the first paint there is no width to wrap at.
        let lines = if width > 0.0 {
            composer_lines(&text, full, p, window)
        } else {
            1 + text.matches('\n').count().min(MAX_COUNTED_LINES - 1)
        };
        let pane = self.bounds.get().size.height.as_f32();
        let pane = if pane > 0.0 {
            pane
        } else {
            window.viewport_size().height.as_f32()
        };
        let max_lines = composer_max_lines(
            (pane / s) as f64,
            super::composer_animation::METRICS.line_height_px as f64,
        );
        // A Live page's "Ask for changes" box and Gx Air's small one keep their own size.
        let min_lines = if self.is_page_box() || self.in_gx_air {
            1
        } else {
            composer_min_lines(min_lines_setting(), max_lines)
        };
        // The field scrolls past its own row count, so the cap has to be the field's too: held to
        // the box's height alone, a longer text spilled out over the strip and the buttons.
        if (min_lines, max_lines) != (self.composer_rows.min_lines, self.composer_rows.max_lines)
            && let Some(input) = self.input.clone()
        {
            input.update(cx, |input, cx| {
                input.set_auto_grow(min_lines, max_lines, cx)
            });
        }
        self.composer_rows = ComposerRows {
            lines,
            min_lines,
            max_lines,
        };
    }

    /// Whether the box shows the button that fills the chat with it: with a long text, unless
    /// Settings keeps it in More actions.
    pub(super) fn composer_expand_shown(&self) -> bool {
        self.maximized_window.is_none()
            && self.composer_maximize_has_place()
            && self.composer_rows.lines >= EXPAND_SHOWS_FROM_LINES
    }

    /// Whether the row counts the button's width, shown or not: what folds into More actions must
    /// not change when a text gets long, or the buttons beside it would move.
    pub(super) fn composer_maximize_has_place(&self) -> bool {
        self.maximized_window.is_some()
            || (!self.collab_guest()
                && !self.is_page_box()
                && !self.composer_control_folded("maximize"))
    }

    /// Whether the text needs the room the Inbox over the box takes.
    pub(super) fn composer_wants_inbox_room(&self) -> bool {
        self.composer_rows.lines > INBOX_FOLDS_PAST_LINES
    }

    /// The draft as the field draws it: a reference takes its pill's width, not its link's.
    fn composer_text_as_drawn(&self, draft: &str) -> String {
        // The limit counts what is drawn: a long quote's reference is one short pill, and the lines typed after it still count.
        let push = |text: &mut String, part: &str| {
            let mut end = part.len().min(MEASURED_BYTES.saturating_sub(text.len()));
            while !part.is_char_boundary(end) {
                end -= 1;
            }
            text.push_str(&part[..end]);
            let breaks = part[end..].matches('\n').take(MAX_COUNTED_LINES).count();
            text.extend(std::iter::repeat_n('\n', breaks));
        };
        let mut pills: Vec<_> = self
            .composer_references
            .iter()
            .filter(|reference| !reference.revealed)
            .map(|reference| (reference.range.clone(), reference.pill.as_str()))
            .collect();
        pills.sort_by_key(|(range, _)| range.start);
        let mut text = String::new();
        let mut from = 0;
        for (range, pill) in pills {
            if range.start < from {
                continue;
            }
            let Some(before) = draft.get(from..range.start) else {
                continue;
            };
            push(&mut text, before);
            push(&mut text, pill);
            from = range.end;
        }
        push(&mut text, draft.get(from..).unwrap_or_default());
        text
    }
}

/// Settings > Chat Box > Lines in the chat box (`chatComposerMinLines`).
fn min_lines_setting() -> f64 {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get("chatComposerMinLines")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(ghostex_settings_catalog::DEFAULT_CHAT_COMPOSER_MIN_LINES)
        .clamp(
            ghostex_settings_catalog::DEFAULT_CHAT_COMPOSER_MIN_LINES,
            ghostex_settings_catalog::MAX_CHAT_COMPOSER_MIN_LINES,
        )
}

fn text_run(text: &str, p: &ChatAppearance, window: &Window) -> gpui::TextRun {
    let mut style = window.text_style();
    style.font_family = p.font.clone().into();
    style.to_run(text.len())
}

fn composer_lines(text: &str, width: f32, p: &ChatAppearance, window: &Window) -> usize {
    let mut lines = 0;
    for line in text.split('\n') {
        lines += if line.is_empty() {
            1
        } else {
            window
                .text_system()
                .shape_text(
                    line.to_owned().into(),
                    px(TEXT_SIZE * p.scale),
                    &[text_run(line, p, window)],
                    Some(px(width)),
                    None,
                )
                .map_or(1, |shaped| {
                    shaped
                        .iter()
                        .map(|line| line.wrap_boundaries().len() + 1)
                        .sum()
                })
        };
        if lines >= MAX_COUNTED_LINES {
            return MAX_COUNTED_LINES;
        }
    }
    lines.max(1)
}
