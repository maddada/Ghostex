//! The Chat Resources modal: a question form (or chart) the reader clicked in the list, floating
//! over the chat so it can be answered, or its answer read, without scrolling to it. It is a chat
//! menu window (option_menu/pill_menu.rs) like the other floating panels, opened once the core says
//! the modal is open (`resourceModal` on the document, gx-chat-core questions/resource_modal.rs) and
//! closed with Escape or a click outside, which tells the core. The form is the chat card's own
//! (`question_form`), so picking, Other, the notes, Send, For later and Remove are the card's
//! actions on the card's draft: closing it half-filled loses nothing. "Go to chat" scrolls the chat
//! to the form, loading earlier messages first when it is older than the loaded rows.
//!
//! The user's words are on gx-chat-core's questions/resource_modal.rs. The phone shows the same in a
//! sheet (apps/mobile/app/src/chat/native/cards/ResourceSheet.tsx).

use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use serde_json::json;

/// The modal's id among the pill menus, and its trigger's (chat_pills.rs).
pub(super) const RESOURCE_MODAL_MENU: &str = "resourceModal";
pub(super) const RESOURCE_MODAL_TRIGGER: &str = "chat-resource-modal";

/// Wide enough for a form's choices to read, narrow enough to stay a card over the chat, and never
/// taller than this (unscaled px); a longer form scrolls inside.
///
/// CDXC:SessionChat 2026-11-01 DECISION: User: "also make it's height more by 20% please". The modal is sized to its whole form, footer buttons included, and its cap went from 560 to 672, so a question form shows in full before it scrolls; this supersedes a flat 20% on the old estimate, which still left the footer below the fold and would only add blank space under a right-sized form.
pub(super) const RESOURCE_MODAL_WIDTH: f32 = 540.0;
const MAX_HEIGHT: f32 = 672.0;
const HEADER_HEIGHT: f32 = 36.0;
const GAP: f32 = 8.0;

/// The form card's measures (question_form.rs, ask_card.rs), unscaled: the card's head down to
/// the first question, and from the last question to the card's bottom past the footer buttons.
const CARD_HEAD: f32 = 60.0;
const CARD_FOOT: f32 = 68.0;
/// The gap between a question's parts, and the rule and padding that set off each later question
/// and the form's own notes box.
const ITEM_GAP: f32 = 8.0;
const QUESTION_RULE: f32 = 33.0;
const TITLE_LINE: f32 = 22.0;
const DETAIL_LINE: f32 = 19.0;
/// A choice row with one label line, and a note box with one line.
const CHOICE_ROW: f32 = 40.0;
const NOTE_BOX: f32 = 34.0;
/// The widths the card's texts wrap in, and their average character widths, slightly generous so
/// a long line is counted as wrapping rather than cut off.
const TITLE_WIDTH: f32 = 430.0;
const TEXT_WIDTH: f32 = 490.0;
const CHOICE_WIDTH: f32 = 400.0;
const TITLE_CHAR: f32 = 7.4;
const DETAIL_CHAR: f32 = 6.4;

/// How many lines `text` takes at `char_width` per character in `width`.
fn lines(text: &str, char_width: f32, width: f32) -> f32 {
    text.split('\n')
        .map(|line| {
            (line.chars().count() as f32 * char_width / width)
                .ceil()
                .max(1.0)
        })
        .sum()
}

/// The question form's card height (unscaled px), counted from what the card draws: each
/// question's wrapped title and detail, its choices with their details, the Other row and the note
/// box, the rules between questions, the form's notes box, and the card's head and footer.
fn form_height(form: &serde_json::Value) -> f32 {
    let open = form["state"] == "open";
    let questions: f32 = form["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, question)| {
            let mut height = if index > 0 { QUESTION_RULE } else { 0.0 };
            height += TITLE_LINE * lines(&text(question, "title"), TITLE_CHAR, TITLE_WIDTH);
            let detail = text(question, "detail");
            if !detail.is_empty() {
                height += ITEM_GAP + DETAIL_LINE * lines(&detail, DETAIL_CHAR, TEXT_WIDTH);
            }
            if question["text"] != true {
                if question["multiple"] == true {
                    height += ITEM_GAP + DETAIL_LINE;
                }
                for choice in question["choices"].as_array().into_iter().flatten() {
                    let detail = text(choice, "detail");
                    height += ITEM_GAP + CHOICE_ROW;
                    if !detail.is_empty() {
                        height += DETAIL_LINE * lines(&detail, DETAIL_CHAR, CHOICE_WIDTH);
                    }
                }
            }
            if open {
                height += ITEM_GAP + NOTE_BOX;
            }
            height
        })
        .sum();
    let notes = if open && form["takesNotes"] == true {
        QUESTION_RULE + NOTE_BOX
    } else {
        0.0
    };
    CARD_HEAD + questions + notes + CARD_FOOT
}

/// The modal's content height (unscaled px), so the window opens the size of its form; a form
/// taller than the cap scrolls inside.
fn estimated_height(modal: &serde_json::Value, form: &serde_json::Value) -> f32 {
    let body = if modal["loading"] == true || !text(modal, "missing").is_empty() {
        90.0
    } else if modal["kind"] == "chart" {
        360.0
    } else {
        form_height(form)
    };
    (HEADER_HEIGHT + GAP + body).clamp(160.0, MAX_HEIGHT)
}

impl NativeChatView {
    /// Opens the floating window once the core says the modal is open, and not again while a close
    /// the reader made is on its way to the core.
    pub(super) fn sync_resource_modal_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.snapshot["resourceModal"].is_object();
        if !open {
            self.resource_modal_closing = false;
            self.resource_modal_sent = None;
            return;
        }
        self.settle_resource_modal_send(cx);
        let shown = self
            .option_menu
            .as_ref()
            .is_some_and(|menu| menu.read(cx).pill() == Some(RESOURCE_MODAL_TRIGGER));
        if shown || self.resource_modal_pending || self.resource_modal_closing {
            return;
        }
        self.resource_modal_pending = true;
        cx.defer_in(window, |this, window, cx| {
            this.resource_modal_pending = false;
            this.open_resource_modal_menu(window, cx);
        });
    }

    /// The reader sent the modal's own form (Send, Skip all or their keys): watch its call.
    pub(super) fn note_resource_modal_send(&mut self, action: &serde_json::Value) {
        if !matches!(action["type"].as_str(), Some("formSend" | "formSkipAll")) {
            return;
        }
        let form = text(action, "form");
        let modal = &self.snapshot["resourceModal"];
        if !form.is_empty() && modal.is_object() && text(modal, "id") == form {
            self.resource_modal_sent = Some((form, false));
        }
    }

    /// The modal's form went out: the modal fades out and closes at once, without waiting for the
    /// answers' call to settle.
    ///
    /// CDXC:SessionChat 2026-11-26 DECISION:
    /// User: "I wanted it to be gone as soon as I answer." The question form popup closes with its
    /// short fade the moment its answers go out, as the Ghostex page popup does, instead of when the
    /// send's call settles. A send that then fails comes back as the chat's failed message card with
    /// the reason and Retry (server/src/session_chat_send/send_http.rs), not as the popup kept open.
    /// Supersedes the 2026-11-12 decision ("once the answers are sent the popup should close
    /// itself, with a short fade, and stay open with the answers if the send fails").
    fn settle_resource_modal_send(&mut self, cx: &mut Context<Self>) {
        let Some((id, _)) = self.resource_modal_sent.clone() else {
            return;
        };
        if text(&self.snapshot["resourceModal"], "id") != id {
            self.resource_modal_sent = None;
            return;
        }
        let form = &self.snapshot["questionForms"][id.as_str()];
        if form["sendInFlight"] != true && form["state"] == "open" {
            // Not dispatched yet.
            return;
        }
        self.resource_modal_sent = None;
        let Some(menu) = self
            .option_menu
            .clone()
            .filter(|menu| menu.read(cx).pill() == Some(RESOURCE_MODAL_TRIGGER))
        else {
            return;
        };
        cx.defer(move |cx| menu.update(cx, |menu, cx| menu.fade_out_then_close(cx)));
    }

    /// Centred over the chat box, as wide as a form needs.
    fn open_resource_modal_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer_bounds.get();
        let scale = ChatAppearance::current(&self.snapshot).scale;
        let Some(height) = self.pill_menu_height(RESOURCE_MODAL_MENU) else {
            return;
        };
        if composer.size.width <= px(0.0) {
            return;
        }
        let width = px(RESOURCE_MODAL_WIDTH * scale);
        let centre = composer.origin.x + composer.size.width / 2.0;
        let trigger = gpui::Bounds::new(
            gpui::point(centre - width / 2.0, composer.origin.y),
            gpui::size(width, px(0.0)),
        );
        self.menu_side = Some(super::option_menu::MenuSide::Right);
        self.show_chat_menu(
            vec![json!({"pillMenu": {"id": RESOURCE_MODAL_MENU, "height": height}})],
            trigger,
            RESOURCE_MODAL_WIDTH,
            window,
            cx,
        );
        if let Some(menu) = &self.option_menu {
            menu.update(cx, |menu, _| menu.set_pill(RESOURCE_MODAL_TRIGGER));
        }
    }

    /// The modal's window went away (Escape, a click outside, or the core closed it): the core
    /// forgets it, and the modal's text boxes go with the window. The picks stay in the card's
    /// draft, so a half-filled answer is not lost.
    pub(super) fn resource_modal_closed(&mut self, cx: &mut Context<Self>) {
        self.modal_form_inputs.clear();
        if self.snapshot["resourceModal"].is_object() {
            self.resource_modal_closing = true;
            self.invoke(json!({"type": "closeResource"}), cx);
        }
    }

    /// The modal's content height (unscaled), or `None` once the core closed it.
    pub(super) fn resource_modal_height(&self) -> Option<f32> {
        let modal = &self.snapshot["resourceModal"];
        if !modal.is_object() {
            return None;
        }
        Some(estimated_height(
            modal,
            &self.snapshot["questionForms"][text(modal, "id")],
        ))
    }

    /// The modal: its title and the Go to chat button, then the form (or chart) under it.
    pub(super) fn resource_modal_body(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let modal = self.snapshot["resourceModal"].clone();
        if !modal.is_object() {
            return None;
        }
        // The form sits on the popup's frosted menu tone, not on the chat: it takes the light
        // washes it takes over window glass, since the chat's own solid card fills draw it as a
        // black slab (as the Session details cards, session_details/mod.rs).
        let p = &p.clone().on_window_glass(true);
        let s = p.scale;
        let id = text(&modal, "id");
        let kind = text(&modal, "kind");
        let title = text(&modal, "title");
        let missing = text(&modal, "missing");
        let loading = modal["loading"] == true;
        // No "Go to chat": nothing the reader clicks scrolls the chat to a question any more
        // (gx-chat-core questions/open_questions.rs `show`).
        let header = div()
            .flex_shrink_0()
            .h(px(HEADER_HEIGHT * s))
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .px(px(4.0 * s))
            .child(
                svg()
                    .path(if kind == "chart" {
                        "titlebar/chart-bar.svg"
                    } else {
                        "titlebar/list-check.svg"
                    })
                    .size(px(14.0 * s))
                    .flex_shrink_0()
                    .text_color(p.muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.0 * s))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(if title.is_empty() {
                        "Resource".to_string()
                    } else {
                        title
                    }),
            );
        let content = if loading {
            self.modal_note("Reading it from the chat…", p)
        } else if !missing.is_empty() {
            self.modal_note(&missing, p)
        } else if kind == "chart" {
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
            self.sync_modal_form_inputs(&id, window, cx);
            self.form_in_modal.set(true);
            let card = self.question_form(&id, "", None, p, cx);
            self.form_in_modal.set(false);
            card
        };
        Some(
            div()
                .id("chat-resource-modal")
                .role(gpui::Role::Dialog)
                .aria_label("Resource")
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(GAP * s))
                .child(header)
                .child(
                    div()
                        .id("chat-resource-modal-content")
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.modal_form_scroll)
                        .child(content),
                )
                .into_any_element(),
        )
    }

    fn modal_note(&self, note: &str, p: &ChatAppearance) -> AnyElement {
        div()
            .px(px(4.0 * p.scale))
            .py(px(8.0 * p.scale))
            .text_size(px(12.5 * p.scale))
            .text_color(p.card_muted)
            .child(note.to_string())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_modal_is_sized_to_its_form_and_never_taller_than_the_cap() {
        let loading = json!({"loading": true});
        assert!(estimated_height(&loading, &json!(null)) < 200.0);
        let short = json!({"questions": [{"choices": [{}, {}]}]});
        let long = json!({"questions": (0..12).map(|_| json!({"choices": [{}, {}, {}]})).collect::<Vec<_>>()});
        let short_h = estimated_height(&json!({"kind": "form"}), &short);
        assert!(short_h > 200.0 && short_h < MAX_HEIGHT, "{short_h}");
        assert_eq!(
            estimated_height(&json!({"kind": "form"}), &long),
            MAX_HEIGHT
        );
        assert!(estimated_height(&json!({"kind": "chart"}), &json!(null)) <= MAX_HEIGHT);
    }
}
