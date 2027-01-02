//! A question form (or chart) the reader clicked in the Inbox, a list or the chat, on the card every
//! row of the Inbox opens (dock_ask_modal.rs, floating_card.rs), so it can be answered, or its
//! answer read, without scrolling to it. The core says when it is open (`resourceModal` on the
//! document, gx-chat-core questions/resource_modal.rs); closing the card tells it. The questions,
//! notes and buttons are the chat card's own (`question_form.rs` `form_parts`), so picking, Other,
//! Send, For later and Snooze are the card's actions on the card's draft: closing it half-filled
//! loses nothing.
//!
//! The user's words are on gx-chat-core's questions/resource_modal.rs. The phone shows the same in a
//! sheet (apps/mobile/app/src/chat/native/cards/ResourceSheet.tsx).
//!
//! CDXC:SessionChat 2026-11-01 DECISION: User: "also make it's height more by 20% please". The card is sized to its whole form, buttons included, up to most of the window (`CARD_MAX_SHARE`), so a form shows in full before it scrolls, and its buttons stay in view when it does.
//!
//! CDXC:AppModal 2026-11-13 DECISION: User: "please let's not close the settings or the inline html or the ghostex form pop up when i open another app's window like we do now. it should stay on screen so i can paste from my clipboard app's window." The card is a window of its own that only Escape, its X and an answer close.

use super::chat_text_look::{PROSE_LINE_HEIGHT, PROSE_SIZE};
use super::floating_card::{
    CARD_PAD_X, CARD_TITLE_LINE, CARD_TITLE_SIZE, CARD_TITLE_WEIGHT, CardFrame, CardHeights,
};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::{
    AnyElement, Context, Focusable as _, FontWeight, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, px,
};
use serde_json::json;

/// What stands before a form's or chart's id in the card's key (`board.dock_modal`).
pub(super) const RESOURCE_PREFIX: &str = "resource:";

impl NativeChatView {
    /// The form or chart the core says is open, unless its card was closed here a moment ago.
    pub(super) fn open_resource(&self) -> Option<String> {
        let modal = &self.snapshot["resourceModal"];
        let id = modal.is_object().then(|| text(modal, "id"))?;
        (self.resource_modal_closing.as_ref() != Some(&id)).then_some(id)
    }

    /// After each new document: opens the card once the core says a form or chart is open, and
    /// closes it when that is over.
    pub(super) fn sync_resource_card(&mut self, cx: &mut Context<Self>) {
        let modal = &self.snapshot["resourceModal"];
        let id = modal.is_object().then(|| text(modal, "id"));
        if self.resource_modal_closing.is_some() && self.resource_modal_closing != id {
            self.resource_modal_closing = None;
        }
        let shown =
            (self.board.dock_modal.as_deref()).is_some_and(|key| key.starts_with(RESOURCE_PREFIX));
        let Some(id) = self.open_resource() else {
            self.resource_modal_sent = None;
            if shown {
                self.close_dock_ask_modal(cx);
            }
            return;
        };
        if self.resource_was_sent(&id) {
            self.close_dock_ask_modal(cx);
            return;
        }
        // Its card goes with the pane.
        let key = format!("{RESOURCE_PREFIX}{id}");
        if !self.pane_hidden && self.board.dock_modal.as_ref() != Some(&key) {
            self.open_dock_ask_panel(&key, cx);
        }
    }

    /// The reader sent the card's own form (Send or its key): watch its call.
    pub(super) fn note_resource_modal_send(&mut self, action: &serde_json::Value) {
        if action["type"].as_str() != Some("formSend") {
            return;
        }
        let form = text(action, "form");
        if !form.is_empty() && self.open_resource().as_ref() == Some(&form) {
            self.resource_modal_sent = Some(form);
        }
    }

    /// Whether the card's form went out: it closes at once, without waiting for the answers' call
    /// to settle.
    ///
    /// CDXC:SessionChat 2026-11-26 DECISION:
    /// User: "I wanted it to be gone as soon as I answer." The question form popup closes the
    /// moment its answers go out, as the Ghostex page popup does, instead of when the send's call
    /// settles. A send that then fails comes back as the chat's failed message card with the reason
    /// and Retry (server/src/session_chat_send/send_http.rs), not as the popup kept open.
    /// Supersedes the 2026-11-12 decision ("once the answers are sent the popup should close
    /// itself, with a short fade, and stay open with the answers if the send fails").
    fn resource_was_sent(&mut self, id: &str) -> bool {
        let sent = self.resource_modal_sent.as_deref() == Some(id);
        let form = &self.snapshot["questionForms"][id];
        // Until then it is not dispatched yet.
        // With tapped answers going into the chat box, that is where they went.
        let in_box = form["toChatBox"] == true && form["inBox"].is_string();
        let out = sent && (form["sendInFlight"] == true || form["state"] != "open" || in_box);
        if out || !sent {
            self.resource_modal_sent = None;
        }
        out
    }

    /// The card closed or shows something else now: the core forgets the form, and the card's text
    /// boxes go with it. The picks stay in the form's draft, so a half-filled answer is not lost.
    pub(super) fn leave_resource(&mut self, cx: &mut Context<Self>) {
        self.modal_form_inputs.clear();
        if let Some(id) = self.open_resource() {
            self.resource_modal_closing = Some(id);
            self.invoke(json!({"type": "closeResource"}), cx);
        }
    }

    /// The form's (or chart's) card, drawn in its window. `None` closes it.
    pub(super) fn resource_card(
        &mut self,
        id: &str,
        p: &ChatAppearance,
        heights: CardHeights,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.open_resource().as_deref() != Some(id) {
            return None;
        }
        let modal = self.snapshot["resourceModal"].clone();
        // The questions sit on the card's glass, not on the chat: they take the light washes they
        // take over window glass, since the chat's own solid card fills draw as a black slab.
        let p = &p.clone().on_window_glass(true);
        let s = p.scale;
        let missing = text(&modal, "missing");
        let mut title = text(&modal, "title");
        let mut mark = ("titlebar/list-check.svg", p.muted, String::new());
        let mut lead = Vec::new();
        let mut buttons = Vec::new();
        let mut state = None;
        let mut sends = false;
        let body = if modal["loading"] == true {
            self.modal_note("Reading it from the chat…", p)
        } else if !missing.is_empty() {
            self.modal_note(&missing, p)
        } else if modal["kind"] == "chart" {
            mark.0 = "titlebar/chart-bar.svg";
            let source = text(&modal, "source");
            let fence = format!("```visual\n{source}\n```");
            // Its Copy takes the real source while Broadcast mode masks the drawn one.
            let real = modal["realSource"]
                .as_str()
                .map(|real| format!("```visual\n{real}\n```"));
            self.visual_card(
                format!("resource-modal-chart:{id}"),
                &fence,
                real.as_deref(),
                p,
                cx,
            )
        } else {
            self.sync_modal_form_inputs(id, window, cx);
            let focused = self.modal_form_inputs.iter().find_map(|(key, entry)| {
                let field = entry.input.read(cx).focus_handle(cx);
                field.is_focused(window).then(|| key.clone())
            });
            *self.modal_form_focused.borrow_mut() = focused;
            self.form_in_modal.set(true);
            let parts = self.form_parts(id, p, cx);
            self.form_in_modal.set(false);
            match parts {
                Some(parts) => {
                    title = parts.title;
                    mark.1 = super::ask_card::ask_color(p);
                    mark.2 = parts.detail;
                    state = Some(parts.state);
                    lead.extend(parts.status);
                    buttons = parts.buttons;
                    sends = true;
                    parts.body
                }
                // Not in the document any more.
                None => self.modal_note("These questions are gone from the chat.", p),
            }
        };
        let mark = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(8.0 * s))
            .child(Self::panel_mark(mark.0, mark.1, "", p))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(PROSE_SIZE * s))
                    .text_color(p.muted)
                    .child(mark.2),
            )
            .children(state)
            .into_any_element();
        let band = self.panel_band(Some(mark), String::new(), None, p, cx);
        let title = if title.is_empty() {
            "Resource".to_string()
        } else {
            title
        };
        let head = div()
            .flex_shrink_0()
            .px(px(CARD_PAD_X * s))
            .pb(px(10.0 * s))
            .text_size(px(CARD_TITLE_SIZE * s))
            .line_height(px(CARD_TITLE_LINE * s))
            .font_weight(CARD_TITLE_WEIGHT)
            .text_color(p.strengthened(p.prose))
            .child(title.clone());
        // For later, Snooze and Send take most of a small card's width.
        let narrow = f32::from(window.bounds().size.width) / s < 440.0;
        let frame = CardFrame::new("resource-card", title, band, head)
            .body(body)
            .track_scroll(self.modal_form_scroll.clone())
            .on_text_menu(cx.listener(Self::panel_text_menu))
            .foot(lead, buttons, narrow);
        let card = frame.draw(Some(heights), p);
        Some(if sends {
            self.with_form_send_key(id, card, cx).into_any_element()
        } else {
            card.into_any_element()
        })
    }

    fn modal_note(&self, note: &str, p: &ChatAppearance) -> AnyElement {
        div()
            .text_color(p.card_muted)
            .child(note.to_string())
            .into_any_element()
    }
}
