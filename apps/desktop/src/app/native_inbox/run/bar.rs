//! The bar under an item, in the same place for all of them: Later and Snooze at the left, Reply
//! and the item's own next step at the right. Over it, the last answer with its Undo.

use ghostex_gx_core::{InboxRun, InboxRunStep, InboxStepId};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::{ElementExt as _, h_flex};
use serde_json::{Value, json};

use super::ReplyBox;
use super::parts::{Look, RunButton, key_of};
use crate::app::native_inbox::menus::snooze_menu;
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_sidebar::menus::{press_position, record_menu_owner};
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    ModalFieldSkin, ModalPalette, hsla, modal_icon, modal_text_area_skinned,
};

const REPLY_ROWS: usize = 7;

impl InboxPage {
    pub(super) fn render_run_undo(
        &self,
        run: &InboxRun,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let undo = run.undoable()?;
        Some(
            h_flex()
                .flex_shrink_0()
                .w_full()
                .h(px(38.0))
                .pl(px(16.0))
                .pr(px(10.0))
                .gap(px(8.0))
                .border_t_1()
                .border_color(hsla(p.hairline))
                .text_size(px(13.0))
                .text_color(hsla(p.muted))
                .child(modal_icon("titlebar/check.svg", 14.0, p.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(masked_string(undo.words.clone())),
                )
                .child(
                    RunButton::new("Undo")
                        .key(key_of("catchUpUndo"))
                        .look(Look::Quiet)
                        .draw("inbox-run-undo", p)
                        .on_click(cx.listener(|this, _, _, cx| this.undo_run(cx))),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_run_bar(
        &self,
        run: &InboxRun,
        step: &InboxRunStep<'_>,
        gone: bool,
        p: &ModalPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bar = || {
            h_flex()
                .flex_shrink_0()
                .w_full()
                .min_h(px(52.0))
                .px(px(14.0))
                .py(px(10.0))
                .gap(px(8.0))
                .border_t_1()
                .border_color(hsla(p.hairline))
        };
        if gone {
            return bar()
                .child(div().flex_1())
                .child(
                    RunButton::new("Next")
                        .key(key_of("catchUpRead"))
                        .look(Look::Primary)
                        .draw("inbox-run-next", p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(run) = this.run(cx) {
                                this.run_next(&run, cx);
                            }
                        })),
                )
                .into_any_element();
        }
        if let Some(reply) = self.run_view.reply.as_ref() {
            return bar()
                .items_end()
                .child(div().flex_1().min_w_0().child(modal_text_area_skinned(
                    p,
                    &reply.input,
                    ModalFieldSkin {
                        background: p.raised,
                        border: p.hairline,
                        focus_border: p.muted,
                        text_size: 14.0,
                    },
                    44.0,
                    false,
                    None,
                    window,
                    cx,
                )))
                .child(
                    RunButton::new("Cancel")
                        .look(Look::Quiet)
                        .draw("inbox-run-reply-cancel", p)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_run_reply(cx);
                            this.take_keyboard(window, cx);
                            cx.notify();
                        })),
                )
                .child(
                    RunButton::new("Send")
                        .key("\u{21b5}")
                        .look(Look::Primary)
                        .draw("inbox-run-reply-send", p)
                        .on_click(cx.listener(|this, _, _, cx| this.send_run_reply(cx))),
                )
                .into_any_element();
        }
        let single = match step.entries.as_slice() {
            [only] => Some(*only),
            _ => None,
        };
        let row = single.map_or(Value::Null, |entry| entry.row.clone());
        if row["busy"] == true {
            return bar()
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(p.muted))
                        .child("Sending\u{2026}"),
                )
                .into_any_element();
        }
        let on = step.id.clone();
        let later = on.clone();
        let approves = row["review"]["approve"]["command"].is_object();
        let finished = step
            .entries
            .iter()
            .all(|entry| entry.row["finished"] == true);
        let next = if approves {
            Some("Approve")
        } else if finished && single.is_none() {
            Some("Mark all seen")
        } else if finished {
            Some("Seen")
        } else {
            None
        };
        let snooze = row["snooze"].is_array();
        let snooze_button = self.run_view.snooze_button.clone();
        let (snoozed, snoozed_row) = (on.clone(), row.clone());
        bar()
            .child(
                RunButton::new("Later")
                    .icon("titlebar/clock.svg")
                    .key(key_of("catchUpLater"))
                    .tip("Go on. It stays in your Inbox")
                    .draw("inbox-run-later", p)
                    .on_click(cx.listener(move |this, _, _, cx| this.run_later(later.clone(), cx))),
            )
            .when(snooze, |bar| {
                bar.child(
                    RunButton::new("Snooze")
                        .menu()
                        .tip("Hide it, then bring it back later")
                        .draw("inbox-run-snooze", p)
                        .on_prepaint(record_menu_owner(&snooze_button))
                        .on_click(cx.listener(
                            move |this, event: &gpui::ClickEvent, window, cx| {
                                let press = press_position(event);
                                this.show_run_snooze(&snoozed, &snoozed_row, press, window, cx);
                            },
                        )),
                )
            })
            .child(div().flex_1().min_w_0().when(
                row["page"].is_object() && next.is_none() && !self.is_narrow(),
                |room| {
                    room.truncate()
                        .text_right()
                        .text_size(px(12.5))
                        .text_color(hsla(p.muted))
                        .child("Answer on the page to move on")
                },
            ))
            .when(row["reply"].is_object(), |bar| {
                bar.child(
                    RunButton::new("Reply")
                        .icon("titlebar/arrow-back-up.svg")
                        .key(key_of("catchUpReply"))
                        .draw("inbox-run-reply", p)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_run_reply(&on, window, cx)
                        })),
                )
            })
            .when_some(next, |bar, next| {
                bar.child(
                    RunButton::new(next)
                        .key(key_of("catchUpRead"))
                        .look(Look::Primary)
                        .draw("inbox-run-next", p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(run) = this.run(cx) {
                                this.run_next(&run, cx);
                            }
                        })),
                )
            })
            .into_any_element()
    }

    pub(super) fn show_run_snooze(
        &self,
        on: &InboxStepId,
        row: &Value,
        press: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let InboxStepId::One(key) = on else { return };
        let Some(button) = self.run_view.snooze_button.get() else {
            return;
        };
        self.show_menu(
            "inbox-run-snooze".to_string(),
            snooze_menu(row, key),
            button,
            press,
            window,
            cx,
        );
    }

    pub(super) fn reply_has_keyboard(&self, window: &Window, cx: &gpui::App) -> bool {
        self.run_view.reply.as_ref().is_some_and(|reply| {
            gpui::Focusable::focus_handle(reply.input.read(cx), cx).is_focused(window)
        })
    }

    pub(super) fn open_run_reply(
        &mut self,
        on: &InboxStepId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let InboxStepId::One(key) = on else { return };
        let words = self.run_view.drafts.get(key).cloned().unwrap_or_default();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, REPLY_ROWS)
                .submit_on_enter(true)
                .placeholder("Write a reply")
                .default_value(words)
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.send_run_reply(cx);
                }
            },
        );
        super::live_page::reclaim_keyboard(window);
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            let end = input.value().len();
            input.set_selected_range(end..end, cx);
        });
        self.run_view.reply = Some(ReplyBox {
            input,
            _events: events,
        });
        cx.notify();
    }

    /// Puts the reply box away and keeps what was written for its item.
    pub(super) fn close_run_reply(&mut self, cx: &mut Context<Self>) {
        let Some(reply) = self.run_view.reply.take() else {
            return;
        };
        let words = reply.input.read(cx).value().trim().to_string();
        if let Some((_, Some(InboxStepId::One(key)))) = self.run_view.shown.clone() {
            if words.is_empty() {
                self.run_view.drafts.remove(&key);
            } else {
                self.run_view.drafts.insert(key, words);
            }
        }
    }

    fn send_run_reply(&mut self, cx: &mut Context<Self>) {
        let Some(reply) = &self.run_view.reply else {
            return;
        };
        let words = reply.input.read(cx).value().trim().to_string();
        if !words.is_empty() {
            self.run_send_reply(("text", json!(words)), cx);
        }
    }
}
