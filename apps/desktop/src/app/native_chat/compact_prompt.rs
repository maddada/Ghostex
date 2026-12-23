//! The Ask-on-Enter compact-before-sending card above the chat box.
//!
//! CDXC:SessionChat 2026-11-22 DECISION:
//! User (Q4396, "ask on enter"): when pressing Enter or clicking Send on a long chat whose prompt
//! cache has expired, hold the first Send and show a card above the chat box explaining that
//! compacting first saves usage, with:
//! - Primary: "Compact, then send" (Option + Enter / Alt + Enter)
//! - Secondary: "Send now" (pressing Enter again)
//! - Two "Don't ask again" options: "This chat" (this session only) and "Always" (saves
//!   `offerCompactBeforeSending: false` in Settings), and Settings, which opens its row.
//!
//! Eligibility and card state live in `packages/gx-chat-core/src/composer/compact_prompt.rs` so
//! desktop, web and phone share the exact rule.
//!
//! CDXC:SessionChat 2026-12-22 SEE-ALSO: the card counts down 5 seconds and then runs the user's
//! last pick, shown as "Compacting in 4s" or "Sending in 4s" on the button that will run; the
//! pointer over the card pauses it and any press on the card stops it (the rule and the user's
//! words are in the core's compact_prompt.rs; the phone's card is
//! apps/mobile/app/src/chat/native/cards/CompactPromptCard.tsx).

use std::time::Duration;

use super::tone_card::{ToneButton, ToneCardParts, ToneLook, tone_look};
use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use serde_json::json;

/// How long after the card opens a second Enter is ignored as a held-key repeat.
const SECOND_SEND_AFTER: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct CompactPromptGuard {
    /// When the prompt was opened by Enter/Send, to ignore held-Enter repeats.
    opened_at: Option<web_time::Instant>,
    /// The card opening whose countdown pick this view already ran (`autoRun`).
    auto_ran: Option<u64>,
}

impl NativeChatView {
    /// Whether the Ask-on-Enter compact-before-sending card is currently open.
    pub(super) fn compact_prompt_open(&self) -> bool {
        self.snapshot["compactBeforeSend"]["open"] == true
    }

    /// Holds a plain Send when the chat qualifies for compact-before-sending and the card is not
    /// open yet; a second Send after `SECOND_SEND_AFTER` (or an explicit button click) goes
    /// through.
    pub(super) fn hold_compact_before_send(
        &mut self,
        mode: &str,
        interrupt: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if mode != "send" || interrupt {
            self.compact_prompt.opened_at = None;
            return false;
        }
        if self.draft.trim_start().starts_with('/') {
            return false;
        }
        if !self.snapshot["compactBeforeSend"].is_object() {
            self.compact_prompt.opened_at = None;
            return false;
        }
        if self.compact_prompt_open() {
            let too_soon = self
                .compact_prompt
                .opened_at
                .is_some_and(|at| at.elapsed() < SECOND_SEND_AFTER);
            if too_soon {
                return true;
            }
            self.compact_prompt.opened_at = None;
            return false;
        }
        self.compact_prompt.opened_at = Some(web_time::Instant::now());
        self.invoke(json!({"type": "compactPromptOpen"}), cx);
        true
    }

    /// Closes an open compact-before-sending card (Escape or the card's X).
    pub(super) fn dismiss_compact_prompt(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.compact_prompt_open() {
            return false;
        }
        self.compact_prompt.opened_at = None;
        self.invoke(json!({"type": "compactPromptClose"}), cx);
        true
    }

    /// Runs one of the card's two picks, from its button or from the countdown's end.
    fn run_compact_pick(&mut self, mode: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.compact_prompt.opened_at = None;
        if self.draft.trim().is_empty() && !self.attachments_on_their_way() {
            self.dismiss_compact_prompt(cx);
            return;
        }
        self.submit(mode, window, cx);
    }

    /// Renders the Ask-on-Enter compact-before-sending card above the chat box when open.
    pub(super) fn render_compact_prompt(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let offer = &self.snapshot["compactBeforeSend"];
        if !offer.is_object() || offer["open"] != true {
            return None;
        }
        // The countdown ended with no pick: run the saved one once, as if its button was pressed.
        let choice = if offer["choice"] == "compact" {
            "compact"
        } else {
            "send"
        };
        if let Some(run) = offer["autoRun"].as_u64() {
            if self.compact_prompt.auto_ran != Some(run) {
                self.compact_prompt.auto_ran = Some(run);
                cx.defer_in(window, move |this, window, cx| {
                    this.run_compact_pick(choice, window, cx);
                });
            }
        }
        let countdown = offer["countdownLabel"].as_str().map(str::to_owned);
        let counting = countdown.is_some();
        let label_for = |mode: &str, label: &'static str| -> String {
            match &countdown {
                Some(countdown) if mode == choice => countdown.clone(),
                _ => label.to_string(),
            }
        };
        let s = p.scale;
        let title = text(offer, "title");
        let size = text(offer, "sizeLabel");
        let idle = text(offer, "idleLabel");
        let subtitle = if idle.is_empty() {
            size
        } else {
            format!("{size} · idle {idle}")
        };
        let body_copy = text(offer, "detail");
        let compact_hint = if super::keyboard::chat_mac_keys() {
            "⌥↵"
        } else {
            "Alt+↵"
        };
        let look = ToneLook {
            hue: tone_look("info", p).hue,
            icon: "titlebar/arrows-diagonal-minimize.svg".to_string(),
            icon_on_title: false,
        };
        let link = |id: &'static str, label: &'static str, aria: String, tip: &'static str| {
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(aria)
                .chat_cursor_pointer()
                .px(px(6.0 * s))
                .py(px(3.0 * s))
                .rounded(px(6.0 * s))
                .text_size(px(12.5 * s))
                .line_height(px(16.0 * s))
                .text_color(p.muted)
                .hover(|style| {
                    style
                        .text_color(p.foreground)
                        .bg(p.foreground.opacity(0.08))
                })
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip).build(window, cx)
                })
                .child(label)
        };
        let dismiss_option =
            |id: &'static str, label: &'static str, scope: &'static str, tip: &'static str| {
                link(id, label, format!("Don't ask again: {label}"), tip)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.compact_prompt.opened_at = None;
                        this.invoke(json!({"type": "compactPromptDismiss", "scope": scope}), cx);
                    }))
                    .into_any_element()
            };
        let dot = || {
            div()
                .text_size(px(12.0 * s))
                .text_color(p.muted.opacity(0.5))
                .child("·")
        };
        let settings = link(
            "compact-prompt-settings",
            "Settings",
            "Settings for this card".to_string(),
            "Choose when this card asks",
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.dismiss_compact_prompt(cx);
            this.invoke(
                json!({"type": "openAgentSettings", "search": "Offer to compact before sending"}),
                cx,
            );
        }))
        .into_any_element();
        let dont_ask_controls = div()
            .id("compact-prompt-dont-ask")
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.0 * s))
            .child(
                div()
                    .pr(px(2.0 * s))
                    .text_size(px(12.5 * s))
                    .line_height(px(16.0 * s))
                    .text_color(p.muted)
                    .child("Don't ask again:"),
            )
            .child(dismiss_option(
                "compact-prompt-dismiss-session",
                "This chat",
                "session",
                "Stop asking in this chat",
            ))
            .child(dot())
            .child(dismiss_option(
                "compact-prompt-dismiss-always",
                "Always",
                "always",
                "Never ask in any chat (Settings > Agents > Defaults turns it back on)",
            ))
            .child(dot())
            .child(settings)
            .into_any_element();

        let send_now_label = label_for("send", "Send now");
        let compact_label = label_for("compact", "Compact, then send");
        let send_now = self
            .tone_button(
                "compact-prompt-send-now",
                &send_now_label,
                None,
                ToneButton::Secondary,
                Some("↵".to_string()),
                false,
                p,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.run_compact_pick("send", window, cx);
            }))
            .into_any_element();

        let compact_then_send = self
            .tone_button(
                "compact-prompt-compact-send",
                &compact_label,
                Some("titlebar/arrows-diagonal-minimize.svg"),
                ToneButton::Primary,
                Some(compact_hint.to_string()),
                false,
                p,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.run_compact_pick("compact", window, cx);
            }))
            .into_any_element();

        let close = self
            .tone_icon_button(
                "compact-prompt-close",
                "titlebar/chat-card-x.svg",
                "Close",
                p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.dismiss_compact_prompt(cx);
            }))
            .into_any_element();

        let card = self.tone_card(
            ToneCardParts {
                look,
                title,
                detail: subtitle,
                trailing: vec![close],
                body: vec![
                    div()
                        .id("compact-prompt-body")
                        .line_height(px(19.6 * s))
                        .text_color(p.card_muted)
                        .child(body_copy)
                        .into_any_element(),
                ],
                footer_start: vec![dont_ask_controls],
                footer_note: None,
                footer_end: vec![send_now, compact_then_send],
            },
            None,
            None,
            p,
        );
        // Any press on the card stops the countdown, so it never runs under the user's hand, and
        // the pointer over the card pauses it (CDXC:SessionChat 2026-12-22 in the core's file).
        Some(
            div()
                .id("compact-prompt-card")
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.invoke(json!({"type": "compactPromptHover", "over": *hovered}), cx);
                }))
                .when(counting, |card| {
                    card.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.invoke(json!({"type": "compactPromptHold"}), cx);
                        }),
                    )
                })
                .child(card)
                .into_any_element(),
        )
    }
}
