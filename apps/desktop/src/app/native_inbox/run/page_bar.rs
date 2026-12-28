//! The page's own Ask for changes and Submit in the row under it, and its count in the top row. The
//! buttons in the page stay the real ones: it hands over what they say (catch_up_bar.js) and a
//! press here presses its own. The browser build's page draws them itself.
//! SEE-ALSO: server/src/visual_pages/kit/send_bar.js (`sends`, and the user's decision).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement as _, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, div,
};
use gpui_component::h_flex;
use serde_json::Value;

use ghostex_gx_core::InboxStepId;

use super::item::answer_key;
use super::parts::{Look, RunButton};
use crate::app::native_chat::fonts::label_width;
use crate::app::native_chat::seats::SEATS_GAP;
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{ROW_TEXT, at};
use crate::app::native_inbox::rows::approve_word;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{ModalPalette, hsla, ui_focus_ring_inset};

/// The room at the right end of the row for the two buttons, on every item, so the seats beside it
/// stand in the same place on all of them.
pub(super) const OWN_ROOM: f32 = 228.0;
/// What of a button is not its words.
const AROUND_LABEL: f32 = 22.0;
/// The same of the count.
const AROUND_COUNT: f32 = 20.0;

/// One thing of a page's bar, in the page's words.
#[derive(Clone, Default, PartialEq)]
pub(super) struct PageItem {
    /// What the page presses for it.
    pub(super) id: &'static str,
    pub(super) label: String,
    /// The label where the whole one has no room.
    pub(super) short: String,
    pub(super) tip: String,
    pub(super) good: bool,
    pub(super) bad: bool,
    pub(super) presses: bool,
    pub(super) disabled: bool,
    /// The Tab key is on it, in the page.
    pub(super) focused: bool,
}

/// What a page says in Catch up's own rows.
#[derive(Clone, Default, PartialEq)]
pub(super) struct PageBar {
    /// How much of it is answered, or what became of a send.
    pub(super) count: Option<PageItem>,
    pub(super) ask: Option<PageItem>,
    pub(super) send: Option<PageItem>,
}

impl InboxPage {
    /// Whether a page for review has its Approve in the row, where another page has Submit. Without
    /// the room, or with a refusal to show, it stands over the row like any other answer.
    pub(super) fn approves_in_row(&self, row: &Value, gone: bool, p: &ModalPalette) -> bool {
        !gone
            && row["review"]["approve"]["command"].is_object()
            && self.row_takes_page_buttons()
            && self.run_refused(row, false, p).is_none()
    }

    /// Ask for changes and Submit or Approve, at the right end of the row.
    pub(super) fn page_buttons(
        &self,
        on: &InboxStepId,
        row: &Value,
        gone: bool,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.row_takes_page_buttons() {
            return None;
        }
        // Approve, or Merge on work that waits for it.
        let approve =
            (self.approves_in_row(row, gone, p)).then(|| approve_word(&row["review"]["approve"]));
        let bar = self.page_bar().unwrap_or_default();
        let items: Vec<_> = [(bar.ask, Look::Plain), (bar.send, Look::Primary)]
            .into_iter()
            .filter_map(|(item, look)| Some((item?, look)))
            .collect();
        if items.is_empty() && approve.is_none() {
            return None;
        }
        let wide = |words: &str| {
            let words = masked_string(words);
            let size = ROW_TEXT * chat_scale();
            let font = crate::ui_fonts::UI_FONT;
            label_width(&words, font, FontWeight::MEDIUM, size, cx) / chat_scale() + AROUND_LABEL
        };
        let mut widths: Vec<f32> = items.iter().map(|(item, _)| wide(&item.label)).collect();
        widths.extend(approve.map(wide));
        let gaps = SEATS_GAP * (widths.len() - 1) as f32;
        let short = widths.iter().sum::<f32>() + gaps > OWN_ROOM;
        let ring = p.focus_border;
        // Letters as large as the five beside them.
        let roomy = self.run_seat_sizes().roomy;
        let buttons = items.into_iter().map(|(item, look)| {
            let words = match short {
                true => &item.short,
                false => &item.label,
            };
            let button = RunButton::new(masked_string(words)).look(look);
            let button = match item.disabled {
                true => button.off(),
                false => button.tip(masked_string(&item.tip)),
            };
            let id = item.id;
            button
                .draw(id, p)
                .when(!roomy, |button| button.text_size(at(12.0)))
                .when(item.disabled, |button| button.opacity(0.45))
                .when(item.focused, |button| {
                    button.shadow(ui_focus_ring_inset(ring))
                })
                .when(!item.disabled, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| this.press_page(id, cx)))
                })
        });
        let buttons = h_flex().gap(at(SEATS_GAP)).children(buttons);
        let approve = approve.map(|word| {
            let (on, row) = (on.clone(), row.clone());
            let tip = match answer_key(0) {
                key if key.is_empty() => format!("{word} it and go on"),
                key => format!("{word} it and go on ({key})"),
            };
            RunButton::new(word)
                .look(Look::Primary)
                .tip(tip)
                .draw("inbox-run-approve", p)
                .when(!roomy, |button| button.text_size(at(12.0)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick_run_answer(on.clone(), &row, 0, window, cx);
                }))
        });
        Some(buttons.children(approve).into_any_element())
    }

    /// The page's count, and how wide it is. The page opens the questions it still waits for when it
    /// is pressed.
    pub(super) fn page_count(
        &self,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, Pixels)> {
        let item = self.page_bar()?.count?;
        let words = masked_string(&item.short);
        let size = 12.0 * chat_scale();
        let font = crate::ui_fonts::UI_FONT;
        let wide = label_width(&words, font, FontWeight::MEDIUM, size, cx);
        let ink = match (item.good, item.bad) {
            (true, _) => p.success,
            (_, true) => p.destructive,
            _ => p.muted,
        };
        let id = item.id;
        // The whole words, or the sentence the page has for them.
        let tip = match item.tip.is_empty() && item.short != item.label {
            true => &item.label,
            false => &item.tip,
        };
        let pill = RunButton::new(words).tip(masked_string(tip));
        let pill = match item.presses {
            true => pill,
            false => pill.look(Look::Quiet),
        };
        let ring = p.focus_border;
        let pill = pill
            .draw(id, p)
            .h(at(22.0))
            .px(at(9.0))
            .rounded_full()
            .text_size(at(12.0))
            .text_color(hsla(ink))
            .when(item.focused, |pill| pill.shadow(ui_focus_ring_inset(ring)))
            .when(!item.presses, |pill| pill.cursor_default())
            .when(item.presses, |pill| {
                pill.on_click(cx.listener(move |this, _, _, cx| this.press_page(id, cx)))
            });
        let pill = div().flex_shrink_0().child(pill).into_any_element();
        Some((pill, gpui::px(wide) + at(AROUND_COUNT)))
    }
}
