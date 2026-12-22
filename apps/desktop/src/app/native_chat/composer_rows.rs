//! The chat box's shape: one row (model, words, buttons) while the text fits beside its controls,
//! else the text on top and the controls on a row of their own, and how many lines it shows.
//! The numbers are the chat core's (`packages/gx-chat-core/src/composer/layout.rs`, which also has
//! the user's decision).

use super::{appearance::ChatAppearance, option_pills::PillFit, state::NativeChatView};
use ghostex_gx_chat_core::composer::layout::{
    EXPAND_SHOWS_FROM_LINES, INBOX_FOLDS_PAST_LINES, ONE_ROW_MIN_TEXT_ROOM_PX,
    ONE_ROW_TEXT_ROOM_PX, composer_max_lines,
};
use gpui::{Context, Window, px};

/// The box's corners, the same as the Inbox card's above it (work_cards.rs).
pub(super) const COMPOSER_RADIUS: f32 = 12.0;
/// The round buttons of the box's row.
pub(super) const BUTTON_SIZE: f32 = 30.0;
/// The space between those buttons.
pub(super) const BUTTON_GAP: f32 = 6.0;
/// The box's inner edge to its controls: a 30px button centred in the 46px under the pills strip.
pub(super) const PAD: f32 = 8.0;
/// What the text adds to `PAD` on either side when it has the box's width to itself.
pub(super) const TEXT_INSET: f32 = 6.0;
/// The room above the first thing in the box when that is not the one row.
pub(super) const PAD_TOP: f32 = 11.0;
/// The space between the options, the text and the buttons on one row.
pub(super) const ROW_GAP: f32 = 8.0;
/// The text's own size, unscaled.
const TEXT_SIZE: f32 = 14.0;
/// Room the field keeps right of its text: the scrollbar's 2px and the caret.
const FIELD_SLACK: f32 = 10.0;
/// More of a draft than this never changes how many lines are counted (`MAX_COUNTED_LINES`).
const MEASURED_BYTES: usize = 4_000;
const MAX_COUNTED_LINES: usize = EXPAND_SHOWS_FROM_LINES;

/// The box's shape this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ComposerRows {
    pub(super) one_row: bool,
    /// The text's lines at the box's full width, counted no further than `MAX_COUNTED_LINES`.
    pub(super) lines: usize,
    /// How many lines the box shows before its text scrolls.
    pub(super) max_lines: usize,
    /// How short the model's name is drawn so the one row keeps room for text.
    pub(super) pills: PillFit,
}

impl Default for ComposerRows {
    fn default() -> Self {
        Self {
            one_row: true,
            lines: 1,
            max_lines: 7,
            pills: PillFit::Full,
        }
    }
}

impl NativeChatView {
    /// Decides the shape from the text and the room alone, never from the shape drawn last, so a
    /// text at the edge cannot flip between the two.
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
        let two_rows_only = self.maximized_window.is_some() || self.collab_guest();
        let width = self.composer_bounds.get().size.width.as_f32();
        let inner = (width - 2.0 - PAD * 2.0 * s).max(0.0);
        let full = (inner - (TEXT_INSET * 2.0 + FIELD_SLACK) * s).max(1.0);
        // Before the first paint there is no width to fit: the box starts as its usual one row.
        let known = width > 0.0;
        let controls = self.composer_toolbar_width(p) + ROW_GAP * 2.0 * s;
        let room = |fit| inner - controls - self.option_pills_width(fit, true, p, window);
        let wanted = ONE_ROW_TEXT_ROOM_PX as f32 * s;
        let pills = [PillFit::Full, PillFit::Name, PillFit::Icon]
            .into_iter()
            .find(|fit| !known || room(*fit) >= wanted)
            .unwrap_or(PillFit::Icon);
        let lines = if known {
            composer_lines(&text, full, p, window)
        } else {
            1 + text.matches('\n').count().min(MAX_COUNTED_LINES - 1)
        };
        let one_row = !two_rows_only
            && !text.contains('\n')
            && lines == 1
            && (!known || {
                let room = room(pills);
                room >= ONE_ROW_MIN_TEXT_ROOM_PX as f32 * s
                    && line_width(&text, p, window) + FIELD_SLACK * s <= room
            });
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
        // The field scrolls past its own row count, so the cap has to be the field's too: held to
        // the box's height alone, a longer text spilled out over the strip and the buttons.
        if max_lines != self.composer_rows.max_lines
            && let Some(input) = self.input.clone()
        {
            input.update(cx, |input, cx| input.set_auto_grow(1, max_lines, cx));
        }
        self.composer_rows = ComposerRows {
            one_row,
            lines,
            max_lines,
            pills: if one_row { pills } else { PillFit::Full },
        };
    }

    /// Whether the box shows the button that fills the chat with it: beside a long text, unless
    /// Settings keeps it in More actions.
    pub(super) fn composer_expand_shown(&self) -> bool {
        self.maximized_window.is_none()
            && !self.collab_guest()
            && self.composer_rows.lines >= EXPAND_SHOWS_FROM_LINES
            && !self.composer_control_folded("maximize")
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
            end == part.len()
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
            if !push(&mut text, before) || !push(&mut text, pill) {
                return text;
            }
            from = range.end;
        }
        push(&mut text, draft.get(from..).unwrap_or_default());
        text
    }
}

fn text_run(text: &str, p: &ChatAppearance, window: &Window) -> gpui::TextRun {
    let mut style = window.text_style();
    style.font_family = p.font.clone().into();
    style.to_run(text.len())
}

fn line_width(line: &str, p: &ChatAppearance, window: &Window) -> f32 {
    window
        .text_system()
        .shape_line(
            line.to_owned().into(),
            px(TEXT_SIZE * p.scale),
            &[text_run(line, p, window)],
            None,
        )
        .width
        .as_f32()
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
