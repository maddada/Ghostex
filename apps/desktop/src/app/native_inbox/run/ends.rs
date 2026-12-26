//! What stands beside the list before the first item and after the last one.

use ghostex_gx_core::InboxRun;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div,
};
use gpui_component::{h_flex, v_flex};

use super::deck::deck_colors;
use super::parts::{Look, RunButton, key_cap};
use crate::app::native_chat::card_deck::CardDeck as _;
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{LOOK_AT_FINISHED, ROW_TEXT, at, finished_to_see, icon_at};
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    ModalPalette, hsla, neutral_button_fills, primary_button_fills_for, ui_focus_ring_inset,
    ui_hover_wash,
};

const START_WIDTH: f32 = 400.0;

impl InboxPage {
    pub(super) fn render_run_start(
        &mut self,
        run: &InboxRun,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ready = run.left() > 0;
        let parts = run.parts();
        let fills = primary_button_fills_for(p.light);
        let ring = p.focus_border;
        let (rest, wash) = (
            ui_hover_wash(p.foreground),
            neutral_button_fills(p.light).rest,
        );
        let ticks = (!self.has_run_list()).then(|| self.run_ticks(run, p, cx));
        let card = v_flex()
            .w_full()
            .items_center()
            .px(at(24.0))
            .pt(at(26.0))
            .pb(at(20.0))
            .child(
                v_flex()
                    .w_full()
                    .max_w(at(START_WIDTH))
                    .child(
                        div()
                            .text_size(at(21.0))
                            .line_height(at(28.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(masked_string(run.start_title())),
                    )
                    .child(
                        div()
                            .pt(at(5.0))
                            .pb(at(18.0))
                            .text_size(at(14.0))
                            .line_height(at(20.0))
                            .text_color(hsla(p.muted))
                            .child(run.start_line()),
                    )
                    .children(
                        ticks
                            .filter(|ticks| !ticks.is_empty())
                            .map(|ticks| v_flex().w_full().pb(at(16.0)).children(ticks)),
                    )
                    .child(
                        h_flex()
                            .id("inbox-run-go")
                            .role(gpui::Role::Button)
                            .aria_label("Start")
                            .flex_shrink_0()
                            .w_full()
                            .h(at(44.0))
                            .gap(at(8.0))
                            .justify_center()
                            .rounded(at(8.0))
                            .bg(hsla(fills.rest))
                            .text_size(at(15.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(icon_at("titlebar/player-play.svg", 15.0, p.foreground))
                            .child("Start")
                            .child(key_cap("\u{21b5}", p))
                            .when(!ready, |go| go.opacity(0.45))
                            .when(ready, |go| {
                                go.tab_index(0)
                                    .focus_visible(move |go| go.shadow(ui_focus_ring_inset(ring)))
                                    .cursor_pointer()
                                    .hover(move |go| go.bg(hsla(fills.hover)))
                                    .active(move |go| go.bg(hsla(fills.pressed)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_step(cx, |run| run.begin(None));
                                    }))
                            }),
                    )
                    .when(!parts.is_empty(), |column| {
                        column.child(
                            div()
                                .pt(at(24.0))
                                .pb(at(6.0))
                                .text_size(at(ROW_TEXT))
                                .text_color(hsla(p.muted))
                                .child("Or just a part"),
                        )
                    })
                    .children(parts.into_iter().enumerate().map(|(index, (part, count))| {
                        let hint = part.hint();
                        h_flex()
                            .id(("inbox-run-part", index))
                            .role(gpui::Role::Button)
                            .aria_label(SharedString::from(format!("{}, {count}", part.label())))
                            .tab_index(0)
                            .focus_visible(move |row| row.shadow(ui_focus_ring_inset(ring)))
                            .flex_shrink_0()
                            .w_full()
                            .min_h(at(44.0))
                            .mb(at(6.0))
                            .px(at(12.0))
                            .py(at(5.0))
                            .gap(at(11.0))
                            .rounded(at(8.0))
                            .bg(hsla(rest))
                            .cursor_pointer()
                            .hover(move |row| row.bg(hsla(wash)))
                            .text_size(at(14.0))
                            .text_color(hsla(p.foreground))
                            .child(key_cap(&(index + 1).to_string(), p))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div().font_weight(FontWeight::MEDIUM).child(part.label()),
                                    )
                                    .when(!hint.is_empty(), |words| {
                                        words.child(
                                            div()
                                                .text_size(at(12.0))
                                                .line_height(at(16.0))
                                                .text_color(hsla(p.muted))
                                                .child(hint),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(hsla(p.muted))
                                    .child(count.to_string()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.run_step(cx, move |run| run.begin(Some(part)));
                            }))
                            .into_any_element()
                    })),
            );
        self.catch_up_deck_card(card.into_any_element(), &deck_colors(p), cx)
    }

    pub(super) fn render_run_end(
        &mut self,
        run: &InboxRun,
        p: &ModalPalette,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, done, kept) = run.end_words();
        let more = run.rest() > 0;
        let finished = self.finished_after(run, cx);
        let offers = finished > 0;
        let line = |words: String| {
            div()
                .text_size(at(14.0))
                .line_height(at(20.0))
                .text_color(hsla(p.muted))
                .child(words)
        };
        let card = v_flex()
            .w_full()
            .items_center()
            .text_center()
            .gap(at(8.0))
            .px(at(24.0))
            .py(at(34.0))
            .child(
                div()
                    .size(at(48.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(hsla(neutral_button_fills(p.light).rest))
                    .child(icon_at("titlebar/circle-check.svg", 22.0, p.foreground)),
            )
            .child(
                div()
                    .pt(at(6.0))
                    .text_size(at(19.0))
                    .line_height(at(26.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(title),
            )
            .when(!done.is_empty(), |column| column.child(line(done)))
            .when(!kept.is_empty(), |column| column.child(line(kept)))
            .when(offers, |column| {
                let words = finished_to_see(finished);
                column.child(line(words).text_color(hsla(p.foreground)))
            })
            .child(
                h_flex()
                    .pt(at(12.0))
                    .gap(at(8.0))
                    .when(more || offers, |buttons| {
                        buttons.child(
                            RunButton::new("Back to the Inbox")
                                .draw("inbox-run-back", p)
                                .on_click(cx.listener(|this, _, _, cx| this.stop_run(cx))),
                        )
                    })
                    .child(
                        RunButton::new(match (more, run.passed_over()) {
                            (_, true) => "Start from the top",
                            (true, _) => "Go on",
                            _ if offers => LOOK_AT_FINISHED,
                            _ => "Back to the Inbox",
                        })
                        .key("\u{21b5}")
                        .look(Look::Primary)
                        .draw("inbox-run-end", p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(run) = this.run(cx) {
                                this.leave_run_end(&run, cx);
                            }
                        })),
                    ),
            );
        v_flex()
            .size_full()
            .child(self.catch_up_deck_card(card.into_any_element(), &deck_colors(p), cx))
            .child(self.render_run_done(run, p, window, cx))
            .into_any_element()
    }
}
