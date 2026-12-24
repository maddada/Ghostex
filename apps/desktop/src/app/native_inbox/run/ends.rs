//! What stands beside the list before the first item and after the last one.

use ghostex_gx_core::InboxRun;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

use super::NO_LIST;
use super::parts::{Look, RunButton, key_cap};
use crate::app::native_inbox::page::InboxPage;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    ModalPalette, hsla, modal_icon, neutral_button_fills, primary_button_fills_for,
    ui_focus_ring_inset, ui_hover_wash,
};

const START_WIDTH: f32 = 400.0;

impl InboxPage {
    pub(super) fn render_run_start(
        &self,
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
        let ticks = (self.page_width() < NO_LIST).then(|| self.run_ticks(run, p, cx));
        v_flex()
            .id("inbox-run-start")
            .size_full()
            .overflow_y_scroll()
            .items_center()
            .px(px(20.0))
            .py(px(20.0))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(START_WIDTH))
                    .my_auto()
                    .child(
                        div()
                            .text_size(px(21.0))
                            .line_height(px(28.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(masked_string(run.start_title())),
                    )
                    .child(
                        div()
                            .pt(px(5.0))
                            .pb(px(18.0))
                            .text_size(px(14.0))
                            .line_height(px(20.0))
                            .text_color(hsla(p.muted))
                            .child(run.start_line()),
                    )
                    .children(
                        ticks
                            .filter(|ticks| !ticks.is_empty())
                            .map(|ticks| v_flex().w_full().pb(px(16.0)).children(ticks)),
                    )
                    .child(
                        h_flex()
                            .id("inbox-run-go")
                            .role(gpui::Role::Button)
                            .aria_label("Start")
                            .flex_shrink_0()
                            .w_full()
                            .h(px(44.0))
                            .gap(px(8.0))
                            .justify_center()
                            .rounded(px(8.0))
                            .bg(hsla(fills.rest))
                            .text_size(px(15.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(modal_icon("titlebar/player-play.svg", 15.0, p.foreground))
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
                                .pt(px(24.0))
                                .pb(px(6.0))
                                .text_size(px(13.0))
                                .text_color(hsla(p.muted))
                                .child("Or just a part"),
                        )
                    })
                    .children(parts.into_iter().enumerate().map(|(at, (part, count))| {
                        let hint = part.hint();
                        h_flex()
                            .id(("inbox-run-part", at))
                            .role(gpui::Role::Button)
                            .aria_label(SharedString::from(format!("{}, {count}", part.label())))
                            .tab_index(0)
                            .focus_visible(move |row| row.shadow(ui_focus_ring_inset(ring)))
                            .flex_shrink_0()
                            .w_full()
                            .min_h(px(44.0))
                            .mb(px(6.0))
                            .px(px(12.0))
                            .py(px(5.0))
                            .gap(px(11.0))
                            .rounded(px(8.0))
                            .bg(hsla(rest))
                            .cursor_pointer()
                            .hover(move |row| row.bg(hsla(wash)))
                            .text_size(px(14.0))
                            .text_color(hsla(p.foreground))
                            .child(key_cap(&(at + 1).to_string(), p))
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
                                                .text_size(px(12.0))
                                                .line_height(px(16.0))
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
            )
            .into_any_element()
    }

    pub(super) fn render_run_end(
        &self,
        run: &InboxRun,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, done, kept) = run.end_words();
        let more = run.rest() > 0;
        let line = |words: String| {
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(hsla(p.muted))
                .child(words)
        };
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .text_center()
                    .gap(px(8.0))
                    .p(px(20.0))
                    .child(
                        div()
                            .size(px(48.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(hsla(neutral_button_fills(p.light).rest))
                            .child(modal_icon("titlebar/circle-check.svg", 22.0, p.foreground)),
                    )
                    .child(
                        div()
                            .pt(px(6.0))
                            .text_size(px(19.0))
                            .line_height(px(26.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(title),
                    )
                    .when(!done.is_empty(), |column| column.child(line(done)))
                    .when(!kept.is_empty(), |column| column.child(line(kept)))
                    .child(
                        h_flex()
                            .pt(px(12.0))
                            .gap(px(8.0))
                            .when(more, |buttons| {
                                buttons.child(
                                    RunButton::new("Back to the Inbox")
                                        .draw("inbox-run-back", p)
                                        .on_click(cx.listener(|this, _, _, cx| this.stop_run(cx))),
                                )
                            })
                            .child(
                                RunButton::new(if more { "Go on" } else { "Back to the Inbox" })
                                    .key("\u{21b5}")
                                    .look(Look::Primary)
                                    .draw("inbox-run-end", p)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(run) = this.run(cx) {
                                            this.leave_run_end(&run, cx);
                                        }
                                    })),
                            ),
                    ),
            )
            .children(self.render_run_undo(run, p, cx))
            .into_any_element()
    }
}
