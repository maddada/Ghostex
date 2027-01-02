//! A secret request in Catch up on the Inbox page: the private field, how long to keep it, and its
//! two answers. gx_store/inbox/secret.rs sends them.
//!
//! The value lives in the masked field alone: the field is kept while its request waits, so what was
//! typed is there when the card is opened again, and is dropped with the request. It is in no draft,
//! and nothing but Save reads it.

use ghostex_gx_chat_core::extras::secret_requests::{UNSUPPORTED_KEEP, keep_label, keep_rejected};
use ghostex_gx_core::InboxStepId;
use ghostex_i18n::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

use super::parts::{Look, RunButton};
use crate::app::gx_store::{InboxItemRef, InboxWrite};
use crate::app::native_chat::appearance::ChatAppearance;
use crate::app::native_chat::card_deck::CARD_WIDTH;
use crate::app::native_chat::floating_card::card_button;
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{ROW_TEXT, at, icon_at};
use crate::app::native_inbox::rows::text;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    ModalPalette, ModalSegmentedItem, hsla, modal_segmented_control,
};

pub(super) struct SecretBox {
    /// The item it is for.
    key: String,
    input: Entity<InputState>,
    keep: Option<String>,
    busy: bool,
    error: String,
    _events: Subscription,
}

fn keeps(row: &Value) -> &[Value] {
    row["secret"]["keepChoices"]
        .as_array()
        .or_else(|| row["secret"]["keeps"].as_array())
        .map_or(&[][..], Vec::as_slice)
}

/// Whether `row` can be written back about, which a request can without an Inbox reply of its own.
pub(super) fn takes_reply(row: &Value) -> bool {
    row["reply"].is_object() || row["secret"]["canReply"] == true
}

impl InboxPage {
    /// The field of the item now on screen, with the keyboard in it.
    pub(super) fn open_run_secret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.put_secret_aside(cx);
        let item = self.run(cx).and_then(|run| self.run_item(&run));
        let Some((InboxStepId(key), row)) = item else {
            return;
        };
        let secret = &row["secret"];
        if !secret.is_object() {
            return;
        }
        let aside = &mut self.run_view.secrets_aside;
        if let Some(place) = aside.iter().position(|own| own.key == key) {
            let own = aside.remove(place);
            own.input.update(cx, |input, cx| input.focus(window, cx));
            self.run_view.secret = Some(own);
            cx.notify();
            return;
        }
        let placeholder = text(secret, "placeholder").to_string();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(placeholder)
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } if !this.too_soon() => this.save_run_secret(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.run_view.secret = Some(SecretBox {
            key,
            input,
            keep: None,
            busy: false,
            error: String::new(),
            _events: events,
        });
        cx.notify();
    }

    /// Keeps the field of the item that leaves the screen, and drops those whose request is over.
    pub(super) fn put_secret_aside(&mut self, cx: &gpui::App) {
        let own = self.run_view.secret.take();
        if own.is_none() && self.run_view.secrets_aside.is_empty() {
            return;
        }
        let list = self.list(cx);
        let waits = |own: &SecretBox| {
            list.projects.iter().any(|project| {
                (project.pings.iter()).any(|row| {
                    row["kind"] == "secret"
                        && crate::app::native_inbox::page::row_key(project, row) == own.key
                })
            })
        };
        let aside = &mut self.run_view.secrets_aside;
        aside.extend(own);
        aside.retain(waits);
    }

    pub(super) fn secret_has_keyboard(&self, window: &Window, cx: &gpui::App) -> bool {
        self.run_view.secret.as_ref().is_some_and(|secret| {
            gpui::Focusable::focus_handle(secret.input.read(cx), cx).is_focused(window)
        })
    }

    /// Whether `words` of a reply to a request hold its key, typed in the field or not.
    pub(super) fn reply_holds_secret(&self, words: &str, cx: &gpui::App) -> bool {
        let Some(secret) = &self.run_view.secret else {
            return false;
        };
        let typed = secret.input.read(cx).value();
        let typed = typed.trim();
        ghostex_gx_chat_core::extras::secret_requests::reply_holds_key(words)
            || (typed.chars().count() >= 4 && words.contains(typed))
    }

    fn save_run_secret(&mut self, cx: &mut Context<Self>) {
        let item = self.run(cx).and_then(|run| self.run_item(&run));
        let (Some(secret), Some((_, row))) = (&self.run_view.secret, item) else {
            return;
        };
        let value = secret.input.read(cx).value().to_string();
        if value.trim().is_empty() {
            return;
        }
        let mut answer = json!({ "type": "save", "secret": value });
        if let Some(selected) = &secret.keep
            && !keeps(&row)
                .iter()
                .any(|keep| text(keep, "value") == selected)
        {
            return;
        }
        if let Some(keep) = secret
            .keep
            .as_deref()
            .or_else(|| keeps(&row).first().map(|k| text(k, "value")))
        {
            answer["keep"] = json!(keep);
        }
        self.send_run_secret(answer, cx);
    }

    /// Saving or declining closes the request; a reply leaves it open.
    fn send_run_secret(&mut self, answer: Value, cx: &mut Context<Self>) {
        let settles = answer["type"] != "reply";
        let replied = text(&answer, "text").to_string();
        let Some(run) = self.run(cx) else { return };
        let Some((on, row)) = self.run_item(&run) else {
            return;
        };
        let (InboxStepId(key), Some(app)) = (&on, self.app.upgrade()) else {
            return;
        };
        let Some(session) = run.entry(key).and_then(|entry| run.session(entry)) else {
            return;
        };
        let Some(secret) = self.run_view.secret.as_mut().filter(|own| own.key == *key) else {
            return;
        };
        if secret.busy {
            return;
        }
        secret.busy = true;
        secret.error.clear();
        cx.notify();
        let item = InboxItemRef {
            session,
            item: text(&row, "id").to_string(),
        };
        let request = text(&row["secret"], "requestId").to_string();
        let sent = app.update(cx, |app, cx| {
            app.gx_store_answer_inbox_secret(item, request, answer, cx)
        });
        let key = key.clone();
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            let _ = this.update(cx, |this, cx| {
                let own = (this.run_view.secret.as_mut()).filter(|secret| secret.key == key);
                match (sent, own) {
                    (Ok(()), _) if settles => {
                        this.with_app(cx, move |app, cx| app.inbox_run_secret_settled(&key, cx));
                    }
                    (Ok(()), Some(secret)) => {
                        secret.busy = false;
                        // Words written since then stay.
                        let sent = |words: &str| words.trim() == replied;
                        let draft = (key.clone(), InboxWrite::Reply);
                        if (this.run_view.drafts.get(&draft)).is_some_and(|own| sent(own)) {
                            this.run_view.drafts.remove(&draft);
                        }
                        let open = this.run_view.reply.as_ref();
                        if open.is_some_and(|reply| sent(&reply.input.read(cx).value())) {
                            this.run_view.reply = None;
                        }
                    }
                    (Err(words), Some(secret)) => {
                        secret.busy = false;
                        secret.error = if keep_rejected(&words) {
                            UNSUPPORTED_KEEP.to_owned()
                        } else {
                            words
                        };
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Sends the reply box's words to the agent that asked. Words that hold a key stay in the box.
    pub(super) fn reply_to_run_secret(&mut self, words: String, cx: &mut Context<Self>) {
        if self.reply_holds_secret(&words, cx) {
            let item = self.run(cx).and_then(|run| self.run_item(&run));
            if let (Some(secret), Some((_, row))) = (&mut self.run_view.secret, item) {
                secret.error = text(&row["secret"], "refuseKeys").to_string();
            }
            cx.notify();
            return;
        }
        self.send_run_secret(json!({ "type": "reply", "text": words }), cx);
    }

    /// The form under the request's own words, with its two answers.
    pub(super) fn run_secret(
        &self,
        row: &Value,
        p: &ModalPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (busy, ready) = self.run_secret_state(cx)?;
        let field =
            self.run_secret_field(row, p, crate::app::window::MODAL_RADIUS_CONTROL, window, cx)?;
        let form = v_flex()
            .w_full()
            .max_w(at(CARD_WIDTH))
            .mx_auto()
            .gap(at(10.0))
            .child(field)
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(at(8.0))
                    .child(div().flex_1())
                    .child(
                        RunButton::new("Decline")
                            .draw("inbox-run-secret-decline", p)
                            .when(busy, |button| button.opacity(0.45))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.send_run_secret(json!({ "type": "decline" }), cx)
                            })),
                    )
                    .child(
                        RunButton::new("Save privately")
                            .icon("titlebar/lock.svg")
                            .key("\u{21b5}")
                            .look(Look::Primary)
                            .draw("inbox-run-secret-save", p)
                            .when(!ready, |button| button.opacity(0.45))
                            .when(ready, |button| {
                                button.on_click(
                                    cx.listener(|this, _, _, cx| this.save_run_secret(cx)),
                                )
                            }),
                    ),
            );
        Some(
            div()
                .flex_shrink_0()
                .w_full()
                .px(at(24.0))
                .pb(at(super::bar::ANSWERS_FOOT))
                .child(form)
                .into_any_element(),
        )
    }

    /// Whether the open request is being answered, and whether it can be saved.
    fn run_secret_state(&self, cx: &gpui::App) -> Option<(bool, bool)> {
        let own = self.run_view.secret.as_ref()?;
        let available = own.keep.as_ref().is_none_or(|selected| {
            self.run(cx)
                .and_then(|run| self.run_item(&run))
                .is_some_and(|(_, row)| {
                    keeps(&row)
                        .iter()
                        .any(|keep| text(keep, "value") == selected)
                })
        });
        let ready = available && !own.busy && !own.input.read(cx).value().trim().is_empty();
        Some((own.busy, ready))
    }

    /// Decline and Save in the foot of the floating card (floating.rs). A press meant for what was
    /// there before the card came up answers nothing.
    pub(super) fn run_secret_buttons(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some((busy, ready)) = self.run_secret_state(cx) else {
            return Vec::new();
        };
        let (decline, save) = ("inbox-run-secret-decline", "inbox-run-secret-save");
        let key = "\u{21b5}".to_string();
        let lock = Some("titlebar/lock.svg");
        vec![
            card_button(decline, "Decline", None, String::new(), false, busy, p)
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.press_counts() {
                        this.send_run_secret(json!({ "type": "decline" }), cx)
                    }
                }))
                .into_any_element(),
            card_button(save, "Save privately", lock, key, false, !ready, p)
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.press_counts() {
                        this.save_run_secret(cx)
                    }
                }))
                .into_any_element(),
        ]
    }

    /// The private field, what is said about it, and how long it is kept.
    pub(super) fn run_secret_field(
        &self,
        row: &Value,
        p: &ModalPalette,
        corners: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let own = self.run_view.secret.as_ref()?;
        let secret = &row["secret"];
        let keeps = keeps(row);
        let selected = own.keep.as_deref().unwrap_or("always");
        let picked = keeps.iter().find(|keep| text(keep, "value") == selected);
        let unavailable = own.keep.is_some() && picked.is_none();
        let note = picked.map_or_else(|| text(secret, "note"), |keep| text(keep, "note"));
        let words = |words: String, color: gpui::Rgba| {
            div()
                .w_full()
                .text_size(at(12.5))
                .line_height(at(17.0))
                .text_color(hsla(color))
                .child(words)
        };
        let choices: Vec<_> = keeps
            .iter()
            .filter_map(|keep| {
                let value = text(keep, "value");
                Some((value, keep_label(value)?))
            })
            .collect();
        let replied = text(secret, "replied");
        let focused = self.secret_has_keyboard(window, cx);
        let form = v_flex()
            .w_full()
            .gap(at(10.0))
            .child(
                div()
                    .w_full()
                    .px(at(10.0))
                    .py(at(4.0))
                    .rounded(at(corners))
                    .border_1()
                    .border_color(hsla(if focused { p.muted } else { p.hairline }))
                    .bg(hsla(p.raised))
                    .child(
                        Input::new(&own.input)
                            .mask_toggle()
                            .disabled(own.busy)
                            .appearance(false)
                            .bordered(false)
                            .focus_bordered(false)
                            .caret_color(hsla(p.foreground))
                            .w_full()
                            .px(at(0.0))
                            .text_size(at(14.0)),
                    ),
            )
            .when(unavailable || !own.error.is_empty(), |form| {
                let error = if unavailable {
                    UNSUPPORTED_KEEP
                } else {
                    &own.error
                };
                form.child(words(tr(error).to_owned(), p.destructive))
            })
            .when(!replied.is_empty(), |form| {
                form.child(words(masked_string(replied), p.muted))
            })
            .when(!unavailable, |form| {
                form.child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap(at(6.0))
                        .child(div().flex_shrink_0().pt(at(2.0)).child(icon_at(
                            "titlebar/shield-check.svg",
                            13.0,
                            p.muted,
                        )))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(words(tr(note).to_owned(), p.muted)),
                        ),
                )
            })
            .when(choices.len() > 1, |form| {
                form.child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap(at(8.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(at(ROW_TEXT))
                                .text_color(hsla(p.muted))
                                .child(tr(text(secret, "keepLabel")).to_owned()),
                        )
                        .child(v_flex().flex_1().gap(at(4.0)).children(
                            choices.chunks(3).enumerate().map(|(row, chunk)| {
                                let id = if row == 0 {
                                    "inbox-run-secret-keep"
                                } else {
                                    "inbox-run-secret-keep-more"
                                };
                                let items: Vec<_> = chunk
                                    .iter()
                                    .map(|&(_, label)| ModalSegmentedItem { icon: None, label })
                                    .collect();
                                let values: Vec<_> =
                                    chunk.iter().map(|&(value, _)| value.to_owned()).collect();
                                let index = values
                                    .iter()
                                    .position(|value| value == selected)
                                    .unwrap_or(usize::MAX);
                                modal_segmented_control(
                                    p,
                                    id,
                                    &items,
                                    index,
                                    move |this: &mut Self, keep, _, cx| {
                                        if let Some(own) = &mut this.run_view.secret
                                            && !own.busy
                                        {
                                            own.keep = Some(values[keep].clone());
                                            own.error.clear();
                                            cx.notify();
                                        }
                                    },
                                    cx,
                                )
                            }),
                        )),
                )
            });
        Some(form.into_any_element())
    }
}
