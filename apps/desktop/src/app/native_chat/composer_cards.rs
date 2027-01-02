//! The cards above the chat box the chat core makes itself (`composerCards`, decided in
//! packages/gx-chat-core/src/extras/composer_cards.rs): Agent not responding with Keep waiting and
//! Force stop, and Branch changed with Switch back and a close button. Each is the notices' tone
//! card (tone_card.rs).
//!
//! CDXC:SessionChat 2026-11-28 SEE-ALSO:
//! The phone draws the same cards in apps/mobile/app/src/chat/native/cards/ComposerCards.tsx.

use super::{
    appearance::ChatAppearance,
    state::NativeChatView,
    tone_card::{ToneButton, ToneCardParts, ToneLook, tone_look},
    transcript::text,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;

impl NativeChatView {
    /// The core's cards with this tone group: `warning` ones join the error banners at the top of
    /// the stack, the others come after them, above the Inbox.
    pub(super) fn render_composer_cards(
        &self,
        warnings: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let cards: Vec<Value> = self.snapshot["composerCards"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|card| (card["tone"] == "warning") == warnings)
            .cloned()
            .collect();
        if cards.is_empty() {
            return None;
        }
        let s = p.scale;
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0 * s))
                .w_full()
                .children(cards.iter().map(|card| self.composer_card(card, p, cx)))
                .into_any_element(),
        )
    }

    fn composer_card(&self, card: &Value, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let s = p.scale;
        let id = text(card, "id");
        let busy = card["busy"] == true;
        let mut look = tone_look(&text(card, "tone"), p);
        if let Some(icon) = card["icon"].as_str() {
            look = ToneLook {
                icon: format!("titlebar/{icon}.svg"),
                ..look
            };
        }
        let mut body = vec![
            div()
                .text_size(px(13.0 * s))
                .line_height(px(19.0 * s))
                .text_color(p.card_muted)
                .child(text(card, "body"))
                .into_any_element(),
        ];
        let error = text(card, "error");
        if !error.is_empty() {
            // A calm sentence beside a small error mark, as the phone's `ErrorLine` draws it.
            body.push(
                div()
                    .id(gpui::SharedString::from(format!(
                        "composer-card-error:{id}"
                    )))
                    .role(gpui::Role::Alert)
                    .flex()
                    .items_start()
                    .gap(px(6.0 * s))
                    .text_size(px(13.0 * s))
                    .line_height(px(19.0 * s))
                    .text_color(p.foreground)
                    .child(
                        gpui::svg()
                            .path("titlebar/alert-circle.svg")
                            .size(px(14.0 * s))
                            .mt(px(2.5 * s))
                            .flex_shrink_0()
                            .text_color(p.error()),
                    )
                    .child(div().flex_1().min_w_0().child(error))
                    .into_any_element(),
            );
        }
        let footer_end = card["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|action| {
                let command = action["command"].clone();
                self.tone_button(
                    gpui::SharedString::from(format!("composer-card:{id}:{}", text(action, "id"))),
                    &text(action, "label"),
                    None,
                    if action["primary"] == true {
                        ToneButton::Primary
                    } else if action["danger"] == true {
                        ToneButton::Danger
                    } else {
                        ToneButton::Secondary
                    },
                    None,
                    busy,
                    p,
                )
                .when(!busy, |button| {
                    button.on_click(
                        cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)),
                    )
                })
                .into_any_element()
            })
            .collect();
        let trailing = card["close"]
            .is_object()
            .then(|| {
                let command = card["close"]["command"].clone();
                self.tone_icon_button(
                    gpui::SharedString::from(format!("composer-card-close:{id}")),
                    "titlebar/x.svg",
                    "Close",
                    p,
                )
                .when(!busy, |button| {
                    button.on_click(
                        cx.listener(move |this, _, _, cx| this.invoke(command.clone(), cx)),
                    )
                })
                .into_any_element()
            })
            .into_iter()
            .collect();
        self.tone_card(
            ToneCardParts {
                look,
                title: text(card, "title"),
                detail: String::new(),
                trailing,
                body,
                footer_start: Vec::new(),
                footer_note: None,
                footer_end,
            },
            None,
            None,
            p,
        )
    }
}
