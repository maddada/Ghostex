//! A chat menu row's hint: a row that carries a `tooltip` (the Inbox row's ⋯ and right-click
//! menu, work_cards/row_parts.rs `row_menu`) shows it in a small card beside the menu
//! once the pointer has rested on the row for the app's tooltip delay, and the card goes when the
//! pointer leaves the row.
//!
//! CDXC:Coordinators 2026-12-18 DECISION: User, of the Inbox row's menu (Unsnooze, Show in chat,
//! Mark answered, Dismiss, Copy as Markdown, Copy reference, Reference in chat): "please give me a
//! tooltip on each of these so i know what it does". Each says what happens when it is picked.
//!
//! CDXC:Coordinators 2026-12-18 WHY: A card beside the menu, not a GPUI tooltip on the row: a
//! tooltip stays inside the menu's own window on Linux and the web, where it covered the rows
//! under the pointer (and the hovered row itself on the last rows). The Switch modes card beside
//! the same menu does this for the same reason (switch_modes.rs).

use super::geometry::MenuMetrics;
use super::window::ChatOptionMenuPanel;
use gpui::{
    Context, Font, Hsla, ParentElement, Styled, TextRun, Window, WindowTextSystem, div, px,
};
use serde_json::json;
use std::time::Duration;

/// The card's width, unscaled.
const ROW_HINT_WIDTH: f32 = 260.0;
const HINT_PAD_X: f32 = 6.0;
const HINT_PAD_Y: f32 = 4.0;
const HINT_TEXT: f32 = 12.0;
const HINT_LINE: f32 = 17.0;
/// gpui's own tooltip delay (`DEFAULT_TOOLTIP_SHOW_DELAY`), so the card waits as every tooltip does.
const HINT_DELAY: Duration = Duration::from_millis(500);

/// The card's text, wrapped to the card.
pub(super) fn row_hint_body(text: &str, color: Hsla, scale: f32) -> gpui::Div {
    div()
        .px(px(HINT_PAD_X * scale))
        .py(px(HINT_PAD_Y * scale))
        .text_size(px(HINT_TEXT * scale))
        .line_height(px(HINT_LINE * scale))
        .text_color(color)
        .child(text.to_owned())
}

/// The card's content height (unscaled) at the panel `width`: every wrapped line of its text.
pub(super) fn row_hint_height(
    text: &str,
    width: f32,
    metrics: MenuMetrics,
    font: &Font,
    text_system: &WindowTextSystem,
    scale: f32,
) -> anyhow::Result<f32> {
    let room = (width - metrics.chrome() - HINT_PAD_X * 2.0).max(1.0) * scale;
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        ..Default::default()
    };
    let lines = text_system.shape_text(
        text.to_owned().into(),
        px(HINT_TEXT * scale),
        &[run],
        Some(px(room)),
        None,
    )?;
    let height: f32 = lines
        .iter()
        .map(|line| f32::from(line.size(px(HINT_LINE * scale)).height) / scale)
        .sum();
    Ok(height + HINT_PAD_Y * 2.0)
}

/// The words behind a row's "i" when they open in the card beside the menu (an ask's answers,
/// answers_menu.rs).
fn beside_info(row: &serde_json::Value) -> Option<&str> {
    row["info"].as_str().filter(|_| row["infoCard"] == "beside")
}

impl ChatOptionMenuPanel {
    /// The pointer came to the row `index` or left it, which shows or hides its hotkey.
    pub(super) fn hover_row_key(&mut self, index: usize, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            self.hovered = Some(index);
        } else if self.hovered == Some(index) {
            self.hovered = None;
        }
        cx.notify();
    }

    /// The arrow keys reached row `index`: the words behind its "i" show beside the menu at once,
    /// since the keyboard has no pointer to rest on it.
    pub(super) fn key_row_hint(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.row_hint_wait = None;
        self.row_hint = None;
        if self.rows.get(index).and_then(beside_info).is_some() {
            self.show_row_hint(index, window, cx);
        }
    }

    /// The pointer went onto (or off) row `index`, which has a `tooltip`: its card opens beside
    /// the menu after the tooltip delay, and closes when the pointer leaves the row. A submenu a
    /// press opened stays, and no card opens while it is up.
    pub(super) fn hover_row_hint(
        &mut self,
        index: usize,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !hovered {
            if self
                .row_hint_wait
                .as_ref()
                .is_some_and(|(waiting, _)| *waiting == index)
            {
                self.row_hint_wait = None;
            }
            if self.row_hint == Some(index) {
                self.row_hint = None;
                if self.child.is_none() && !self.switch_modes_open {
                    let depth = self.depth;
                    self.menu
                        .update(cx, |menu, cx| menu.truncate(depth + 1, false, cx));
                }
            }
            return;
        }
        if self.child.is_some() || self.switch_modes_open {
            return;
        }
        let wait = cx.spawn_in(window, async move |panel, cx| {
            cx.background_executor().timer(HINT_DELAY).await;
            let _ = panel.update_in(cx, |panel, window, cx| {
                panel.row_hint_wait = None;
                panel.show_row_hint(index, window, cx);
            });
        });
        self.row_hint_wait = Some((index, wait));
    }

    fn show_row_hint(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.child.is_some() || self.switch_modes_open || self.depth != 0 {
            return;
        }
        let Some(text) = self
            .rows
            .get(index)
            .and_then(|row| row["tooltip"].as_str().or_else(|| beside_info(row)))
            .map(str::to_owned)
        else {
            return;
        };
        let Some(row_height) = self.heights.get(index).copied() else {
            return;
        };
        let menu = self.menu.read(cx);
        let scale = menu.appearance.scale;
        let m = menu.metrics();
        // Level with the row, as a submenu opens level with its parent row (`activate`).
        let panel = window.bounds();
        let mut anchor = panel;
        anchor.origin.y += px((m.chrome() / 2.0
            + self.heights[..index].iter().sum::<f32>()
            + index as f32 * m.gap)
            * scale)
            + self.scroll.offset().y
            - px(m.padding * scale);
        anchor.size.height = px(row_height * scale);
        self.row_hint = Some(index);
        self.menu.update(cx, |menu, cx| {
            menu.open_row_hint(
                vec![json!({ "rowHint": { "text": text } })],
                anchor,
                panel,
                ROW_HINT_WIDTH,
                cx,
            );
        });
    }
}
