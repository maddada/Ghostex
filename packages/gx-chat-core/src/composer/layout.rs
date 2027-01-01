//! Composer geometry: how tall the box grows, and which of its controls fit their row.
//!
//! `fit_composer_controls` is the port of
//! `packages/shared/session-chat-presentation/composer-layout.ts`.

use serde::{Deserialize, Serialize};

/// The tallest share of the pane the box takes before its text scrolls inside it.
///
/// CDXC:SessionChat 2026-12-23 DECISION:
/// User: "how can i make this not appear to the left of my text when i type in the chat box and it's 1 line?", then picked "always two rows" (option H), "Move the mode into the model list" and "No, change it for everyone": the text is always on top at the box's left edge and the model with its effort and the buttons are always the row below, even for one word, so the box only grows by lines of text; it has no permission mode button (since 2026-12-30 it has one in a chat that asks: `shows_mode_button` in menus/options.rs), and no setting brings either back. Supersedes the 48px row (layout I) of 2026-12-22 and keeps the rest of that day's picks ("Chat box: lots of options", Q2273 to Q2281, after "i don't like it's default height" and "i want to take away the animation where i scroll up and the chat box expands/collapses"): the pills stay on top; the box grows to a third of the chat, then scrolls inside; the button that fills the chat shows from four lines; past three lines the Inbox folds to its bar, never away; 12px corners, round grey buttons, a thin border. Scrolling the chat never changes the box, so the one-line collapse (2026-09-21 to 2026-12-22), its animation and its "While scrolling, the chat box" setting are gone; do not bring them back.
/// CDXC:SessionChat 2026-12-23 SEE-ALSO: `apps/desktop/src/app/native_chat/composer_rows.rs` draws it on the computer; `apps/mobile/app/src/chat/native/composer/composerRows.ts` holds the phone's copy of these numbers.
pub const COMPOSER_PANE_SHARE: f64 = 0.34;
/// What the box holds besides its text, taken off that share.
const COMPOSER_CHROME_PX: f64 = 60.0;
/// The box always shows this many lines of a long text, however short the pane.
const COMPOSER_MIN_GROWN_LINES: usize = 3;
/// The text may cover this many lines before the Inbox above the box folds to its bar.
pub const INBOX_FOLDS_PAST_LINES: usize = 3;
/// The button that fills the chat with the box shows from this many lines.
pub const EXPAND_SHOWS_FROM_LINES: usize = 4;

/// How many lines of text the box shows before it scrolls, in a pane this tall (unscaled px).
pub fn composer_max_lines(pane_height_px: f64, line_height_px: f64) -> usize {
    let room = pane_height_px * COMPOSER_PANE_SHARE - COMPOSER_CHROME_PX;
    ((room / line_height_px.max(1.0)).floor().max(0.0) as usize).max(COMPOSER_MIN_GROWN_LINES)
}

/// How many lines of text the box shows while it is empty or holds less, from Settings > Chat Box >
/// Lines in the chat box (`chatComposerMinLines`). Never more than the box may grow to in this pane.
///
/// CDXC:SessionChat 2026-12-29 DECISION:
/// User, picked on the triage page for GitHub #2261 ("Build both for 14.4.0, on the computer and the phone"): a setting for how tall the chat box is while empty, one line of text by default, and one that lets Tab indent, off by default. The row of the model and the buttons stays under the text and the box still grows to a third of the chat; it can't be resized by dragging. Only the text counts for `INBOX_FOLDS_PAST_LINES` and `EXPAND_SHOWS_FROM_LINES`: a tall empty box neither folds the Inbox nor shows the button.
/// CDXC:SessionChat 2026-12-29 SEE-ALSO: `tab_indents` in apps/desktop/src/app/native_chat/keyboard.rs; the phone's own setting in apps/mobile/app/src/chat/native/composer/composerRows.ts.
pub fn composer_min_lines(setting: f64, max_lines: usize) -> usize {
    (setting.round().max(1.0) as usize).min(max_lines.max(1))
}

/// What the renderer measured about its own toolbar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerMeasurements {
    pub available: f64,
    pub options: f64,
    pub actions: f64,
    pub footer_gap: f64,
    pub action_gap: f64,
    pub clearance: f64,
    pub has_overflow_options: bool,
    pub controls: Vec<ComposerControl>,
}

/// One measured toolbar control.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerControl {
    pub id: String,
    pub width: f64,
}

/// Which controls moved into More actions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerFit {
    pub overflowed: Vec<String>,
    pub options_overflowed: bool,
}

/// CDXC:SessionChat 2026-09-17 DECISION:
/// User: GPUI and React chat must stay visually in sync. Both renderers measure their controls and
/// move them into More actions in the same order.
pub fn fit_composer_controls(measurements: &ComposerMeasurements) -> ComposerFit {
    let mut required = measurements.options
        + measurements.actions
        + measurements.footer_gap
        + measurements.clearance;
    let mut overflowed = Vec::new();
    for control in &measurements.controls {
        if required <= measurements.available {
            break;
        }
        overflowed.push(control.id.clone());
        required -= control.width + measurements.action_gap;
    }
    ComposerFit {
        overflowed,
        options_overflowed: required > measurements.available && measurements.has_overflow_options,
    }
}
