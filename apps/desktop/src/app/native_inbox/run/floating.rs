//! A notice opened from its row in the list: its whole card, floating over the app. It is an item's
//! card and bar with nothing of a run around it, as a chat's is
//! (native_chat/inbox_catch_up/solo.rs). Escape, the × and a click beside it close it without an
//! answer; its answer closes it (gx_store/inbox/run.rs `let_go_of_answered_notice`).

use super::deck::deck_colors;
use super::*;
use crate::app::native_chat::card_deck::CARD_WIDTH;
use crate::app::native_inbox::parts::icon_button;

impl InboxPage {
    /// Whether what is open is one notice that floats over the list.
    pub(in crate::app::native_inbox) fn run_floats(&self, cx: &gpui::App) -> bool {
        (self.app.upgrade()).is_some_and(|app| app.read(cx).inbox_run_floats())
    }

    pub(in crate::app::native_inbox) fn render_floating_notice(
        &mut self,
        run: &Rc<InboxRun>,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.note_run_step(run, window, cx);
        let Some(step) = run.step() else {
            return div().into_any_element();
        };
        let row = &step.entry.row;
        let head = self.run_item_head(run, &step, false, p, cx);
        let words = self.run_words(run, step.entry, p, cx);
        let answers = if row["secret"].is_object() {
            self.run_secret(row, p, window, cx)
        } else if row["busy"] != true {
            Some(self.run_answers(step.entry, p, cx))
        } else {
            None
        };
        let bar = self.render_run_bar(run, &step, false, p, window, cx);
        let size = window.viewport_size();
        let margin = at(28.0);
        let card = v_flex()
            .relative()
            .w(at(CARD_WIDTH + 48.0).min(size.width - margin * 2.0))
            .max_h((size.height - margin * 2.0).max(px(0.0)));
        let card = self
            .catch_up_backed(card, at(14.0).as_f32(), &deck_colors(p), 1.0)
            .id("inbox-notice")
            .role(gpui::Role::Dialog)
            .border_1()
            .border_color(hsla(p.hairline))
            .overflow_hidden()
            .shadow_lg()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .flex_shrink_0()
                    .w_full()
                    .pt(at(10.0))
                    .pl(at(22.0))
                    .pr(at(12.0))
                    .gap(at(4.0))
                    .child(head)
                    .child(
                        icon_button("inbox-notice-close", "titlebar/x.svg", "Close", p)
                            .on_click(cx.listener(|this, _, _, cx| this.stop_run(cx))),
                    ),
            )
            .child(
                div()
                    .id("inbox-notice-words")
                    .w_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(words),
            )
            .children(answers)
            .child(bar);
        gpui::deferred(
            gpui::anchored()
                .position_mode(gpui::AnchoredPositionMode::Window)
                .position(gpui::point(px(0.0), px(0.0)))
                .child(
                    h_flex()
                        .id("inbox-notice-backdrop")
                        .relative()
                        .w(size.width)
                        .h(size.height)
                        .justify_center()
                        .bg(gpui::black().opacity(if p.light { 0.22 } else { 0.45 }))
                        .occlude()
                        .child(crate::app::element::page_cover())
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                                // The click that only brings the window back closes nothing.
                                if !event.first_mouse {
                                    this.stop_run(cx);
                                }
                            }),
                        )
                        .child(card),
                ),
        )
        .with_priority(2)
        .into_any_element()
    }
}
