//! The card above the chat box after a safety check stopped Claude (`safetyStop` in the chat core's
//! questions/model_switch.rs): what happened, and a button per way out. The stopped message waits in
//! the box under it.
//! SEE-ALSO: apps/mobile/app/src/chat/native/cards/SafetyStopCard.tsx.

use super::tone_card::{ToneButton, ToneCardParts, tone_look};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use ghostex_i18n::{tr_args, tr_sent};
use gpui::{AnyElement, Context, IntoElement as _, StatefulInteractiveElement as _};
use serde_json::json;

impl NativeChatView {
    pub(super) fn render_safety_stop(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let card = &self.snapshot["safetyStop"];
        if !card.is_object() {
            return None;
        }
        let busy = card["busy"] == true;
        let buttons = card["options"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, option)| {
                let button = self.tone_button(
                    ("safety-stop-option", index),
                    &option_label(&text(option, "label")),
                    None,
                    if option["primary"] == true {
                        ToneButton::Primary
                    } else {
                        ToneButton::Secondary
                    },
                    None,
                    busy,
                    p,
                );
                if busy {
                    return button.into_any_element();
                }
                button
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.invoke(json!({"type":"questionOption","index":index}), cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let body = if card["reconnecting"] == true {
            vec![super::question::reconnecting_note(p)]
        } else {
            Vec::new()
        };
        Some(self.tone_card(
            ToneCardParts {
                look: tone_look("warning", p),
                title: tr_sent(&text(card, "title")),
                detail: tr_sent(&text(card, "text")),
                trailing: Vec::new(),
                body,
                footer_start: Vec::new(),
                footer_note: None,
                footer_end: buttons,
            },
            None,
            None,
            p,
        ))
    }
}

/// A way out's words. Not one of `tr_sent`'s sentences: "Use {model}" would take every message that
/// starts with "Use" for this one.
fn option_label(label: &str) -> String {
    match label.strip_prefix("Use ") {
        Some(model) => tr_args("Use {model}", &[("model", model)]),
        None => tr_sent(label),
    }
}
