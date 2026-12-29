//! The run's items as a deck of cards on the Live pages' blurred background, drawn by what a chat's
//! Catch up draws them with (native_chat/inbox_catch_up/look.rs, which has the user's decisions on
//! how the cards look and move).
//!
//! CDXC:Inbox 2026-12-24 DECISION:
//! User, of going through every project: "also we need the newer style we agreed on", the cards picked for a chat's Catch up the same day. So both Catch ups share one deck. A Live page here has no card around it once it is open (top_row.rs has why), and can take the whole window (full_page.rs).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use super::NO_LIST;
use super::parts::RunButton;
use crate::app::native_chat::appearance::ChatAppearance;
use crate::app::native_chat::card_deck::{CardDeck, CatchUpLook, PageCard};
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{at, icon_at};
use crate::app::window::native_modal_kit::{ModalPalette, hsla, neutral_button_fills};

/// The page's own colours, as the deck takes them.
pub(in crate::app::native_inbox) fn deck_colors(p: &ModalPalette) -> ChatAppearance {
    let mut colors = ChatAppearance::current(&Value::Null);
    colors.light = p.light;
    colors.foreground = hsla(p.foreground);
    colors.card_muted = hsla(p.muted);
    colors
}

impl CardDeck for InboxPage {
    fn look(&self) -> &CatchUpLook {
        &self.deck
    }

    fn look_mut(&mut self) -> &mut CatchUpLook {
        &mut self.deck
    }

    fn deck_is_open(&self, cx: &gpui::App) -> bool {
        self.run_drawn(cx).is_some()
    }

    fn cards_to_come(&self, cx: &gpui::App) -> usize {
        self.run_drawn(cx).map_or(0, |run| run.to_come())
    }

    fn deck_list_width(&self) -> f32 {
        self.run_list_width()
    }

    fn redraw_deck(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn page_stand_in(
        &mut self,
        page: &PageCard<'_>,
        _: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette(cx);
        let failed = self.live_page_failed();
        let session = self.run_drawn(cx).and_then(|run| {
            let step = run.step()?;
            run.session(step.entry)
        });
        let url = page.url.to_string();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(at(12.0))
            .text_size(at(14.0))
            .text_color(hsla(p.muted))
            .child(if failed {
                "This page can't be shown here."
            } else {
                "Opening the page\u{2026}"
            })
            .when_some(session.filter(|_| failed), |column, session| {
                column.child(
                    RunButton::new("Open page")
                        .draw("inbox-run-open-page", &p)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_page(session.clone(), url.clone(), cx)
                        })),
                )
            })
            .into_any_element()
    }

    #[cfg(not(ghostex_web))]
    fn page_behind(&mut self) -> &mut crate::app::native_chat::card_deck::PageBehind {
        self.run_view.live.behind()
    }

    #[cfg(not(ghostex_web))]
    fn page_surface(&self) -> Option<gpui::Entity<crate::app::element::CefSurface>> {
        self.run_view.live.surface()
    }

    #[cfg(not(ghostex_web))]
    fn page_load_url(&self) -> &str {
        self.run_view.live.load_url()
    }
}

impl InboxPage {
    /// Whether the list has room beside the item.
    pub(super) fn has_run_list(&self) -> bool {
        self.page_width() >= NO_LIST
    }

    /// The whole page's background while a run is on, first in the page, as far as it is `shown`.
    /// Where Flow's page steps around the window's lights it starts under the top row: the step's
    /// own tab is see-through.
    pub(in crate::app::native_inbox) fn run_backdrop(
        &self,
        shown: f32,
        p: &ModalPalette,
    ) -> AnyElement {
        let steps =
            !self.look().is_bare() && self.in_flow.is_some_and(|flow| flow.past_lights > 0.0);
        let whole = div()
            .absolute()
            .inset_0()
            .when(steps, |whole| whole.top(self.top_height()));
        self.catch_up_backed(whole, 0.0, &deck_colors(p), shown)
            .into_any_element()
    }
}

/// The item was answered, or taken back, somewhere else.
pub(super) const GONE: &str = "This was answered somewhere else.";

/// A quiet line over an item that is not to be answered any more.
pub(super) fn gone_note(words: impl Into<SharedString>, p: &ModalPalette) -> AnyElement {
    let words = words.into();
    h_flex()
        .id("inbox-run-gone")
        .role(gpui::Role::Status)
        .aria_label(words.clone())
        .flex_shrink_0()
        .w_full()
        .px(at(12.0))
        .py(at(9.0))
        .gap(at(9.0))
        .rounded(at(8.0))
        .bg(hsla(neutral_button_fills(p.light).rest))
        .text_size(at(14.0))
        .text_color(hsla(p.foreground))
        .child(icon_at("titlebar/check.svg", 15.0, p.muted))
        .child(div().flex_1().min_w_0().child(words))
        .into_any_element()
}
