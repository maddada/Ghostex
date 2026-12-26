//! The bar under an item, in the same place for all of them: Later, Snooze, Reply and the item's own
//! next step. Over it, the last thing done with its Undo.

use ghostex_gx_chat_core::extras::inbox_hints;
use ghostex_gx_core::{InboxRun, InboxRunStep, InboxStepId};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::{ElementExt as _, h_flex};
use serde_json::{Value, json};

use super::ReplyBox;
use super::parts::{Look, RunButton, key_cap, key_of};
use crate::app::helpers::floating_glass_active;
use crate::app::native_chat::card_deck::CARD_WIDTH;
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_inbox::menus::snooze_menu;
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{ROW_TEXT, at};
use crate::app::native_sidebar::menus::{press_position, record_menu_owner};
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    ModalFieldSkin, ModalPalette, hsla, modal_text_area_skinned,
};
use crate::app::window::toast::{StandingUndo, standing_toast, standing_toast_room};

const REPLY_ROWS: usize = 7;
/// How wide the page is at least when its top row also says what was done.
const NOTICE_WORDS_FROM: f32 = 360.0;

impl InboxPage {
    /// The newest thing done, in the room that is always kept for it over the bar. A low page has
    /// it in its top row instead (`run_low_notice`).
    pub(super) fn render_run_done(
        &self,
        run: &InboxRun,
        p: &ModalPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.run_is_low() {
            return div().into_any_element();
        }
        let frosted = floating_glass_active(window);
        let toast = run.last_done().map(|done| {
            let undo = run.undoable().is_some().then(|| {
                let press = cx.listener(|this, _: &(), _, cx| this.undo_run(cx));
                StandingUndo {
                    key: Some(key_of("catchUpUndo"))
                        .filter(|key| !key.is_empty())
                        .map(|key| key_cap(&key, p).into_any_element()),
                    press: Box::new(move |window, cx| press(&(), window, cx)),
                }
            });
            standing_toast("inbox-run-undo", &done.what, &done.title, undo, frosted)
        });
        standing_toast_room(24.0 * chat_scale(), toast).into_any_element()
    }

    /// The newest thing done and its Undo, on a low page's top row.
    pub(in crate::app::native_inbox) fn run_low_notice(
        &self,
        run: &InboxRun,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let done = run.last_done().filter(|_| self.run_is_low())?;
        let what = masked_string(ghostex_i18n::tr_sent(&done.what).to_string());
        let undo = run.undoable().is_some().then(|| {
            RunButton::new("Undo")
                .key(key_of("catchUpUndo"))
                .look(Look::Quiet)
                .draw("inbox-run-undo", p)
                .on_click(cx.listener(|this, _, _, cx| this.undo_run(cx)))
        });
        let notice = h_flex()
            .min_w_0()
            .max_w(at(260.0))
            .gap(at(2.0))
            .text_size(at(ROW_TEXT))
            .text_color(hsla(p.muted))
            // Beside the page's title and Stop there is only room for Undo on a narrow page.
            .when(
                undo.is_none() || self.page_width() >= NOTICE_WORDS_FROM,
                |row| row.child(div().min_w_0().truncate().child(what)),
            )
            .children(undo);
        Some(notice.into_any_element())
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
                .max_w(at(CARD_WIDTH + 48.0))
                .mx_auto()
                .min_h(at(52.0))
                .justify_center()
                .px(at(24.0))
                .pt(at(4.0))
                .pb(at(14.0))
                .gap(at(8.0))
        };
        if run.looking() {
            let entry = step.entry;
            let restores = self.run_restores(run, entry, cx).is_ok();
            let key = entry.key.clone();
            let (label, hint, _) = Self::run_restore_words(entry);
            return bar()
                .child(
                    RunButton::new("Back")
                        .key(key_of(if restores {
                            "catchUpLater"
                        } else {
                            "catchUpRead"
                        }))
                        .look(if restores { Look::Plain } else { Look::Primary })
                        .tip("Go back to where you were")
                        .draw("inbox-run-back", p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run_step(cx, InboxRun::look_back);
                        })),
                )
                .when(restores, |bar| {
                    bar.child(
                        RunButton::new(label)
                            .key(key_of("catchUpRead"))
                            .look(Look::Primary)
                            .tip(hint)
                            .draw("inbox-run-restore", p)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.restore_run_item(key.clone(), cx)
                            })),
                    )
                })
                .into_any_element();
        }
        if gone {
            return bar()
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
                        text_size: ROW_TEXT * chat_scale(),
                    },
                    44.0 * chat_scale(),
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
        let row = step.entry.row.clone();
        if row["busy"] == true {
            return bar()
                .child(
                    div()
                        .text_size(at(ROW_TEXT))
                        .text_color(hsla(p.muted))
                        .child("Sending\u{2026}"),
                )
                .into_any_element();
        }
        let on = step.id.clone();
        let later = on.clone();
        let approves = row["review"]["approve"]["command"].is_object();
        let next = if approves {
            Some("Approve")
        } else if row["finished"] == true {
            Some("Seen")
        } else {
            None
        };
        let snooze = row["snooze"].is_array();
        let snooze_button = self.run_view.snooze_button.clone();
        let (snoozed, snoozed_row) = (on.clone(), row.clone());
        let floats = self.run_floats(cx);
        // Nothing to go on to from a notice that floats alone, and maybe nothing else to do with it.
        if floats && !snooze && next.is_none() && !super::secret::takes_reply(&row) {
            return div().h(at(8.0)).into_any_element();
        }
        bar()
            .when(!floats, |bar| {
                bar.child(
                    RunButton::new("Later")
                        .icon("titlebar/clock.svg")
                        .key(key_of("catchUpLater"))
                        .tip("Go on. It stays in your Inbox")
                        .draw("inbox-run-later", p)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.run_later(later.clone(), cx)),
                        ),
                )
            })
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
            .when(super::secret::takes_reply(&row), |bar| {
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
        let InboxStepId(key) = on;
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
        let InboxStepId(key) = on;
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
        if let Some((_, Some(InboxStepId(key)))) = self.run_view.shown.clone() {
            // A key pasted here by mistake is never kept.
            if words.is_empty() || self.reply_holds_secret(&words, cx) {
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
        if words.is_empty() {
            return;
        }
        if self.run_view.secret.is_some() {
            self.reply_to_run_secret(words, cx);
        } else {
            self.run_send_reply(("text", json!(words)), cx);
        }
    }
}
