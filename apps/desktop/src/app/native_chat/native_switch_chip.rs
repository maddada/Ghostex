//! The "Switch to Native" pill chip in the chat box's pill strip (`Q4768`, `Q4770`, `Q4771`).
//!
//! Shown beside the Where pill on Terminal chats (including coordinators) of Antigravity, Claude
//! Code, and Codex for chat-first users until the chat is actually Native or dismissed per agent.
//! Clicking mid-reply queues the switch and shifts the chip to a cancelable "Switching to Native"
//! state with an info icon; its tooltip says what the switch waits on (gx-chat-core's
//! `queuedTooltip`, CDXC:AgentProviders 2026-11-25 in native_switch.rs).
//!
//! CDXC:AgentProviders 2026-11-24 SEE-ALSO:
//! packages/gx-chat-core/src/extras/native_switch.rs (visibility rules),
//! apps/mobile/app/src/chat/native/cards/NativeSwitchPill.tsx (phone counterpart).

use super::{appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, svg,
};
use serde_json::{Value, json};

impl NativeChatView {
    pub(super) fn native_switch_offer(&self) -> Option<&Value> {
        let offer = &self.snapshot["nativeSwitch"];
        offer.is_object().then_some(offer)
    }

    pub(super) fn native_switch_chip_shown(&self) -> bool {
        self.native_switch_offer()
            .is_some_and(|offer| offer["showChip"] == true)
    }

    /// Renders the "Switch to Native" (or queued "Switching to Native (i)") pill chip for the strip.
    pub(super) fn native_switch_chip(
        &self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let offer = self.native_switch_offer()?;
        if offer["showChip"] != true {
            return None;
        }
        let s = p.scale;
        let family = offer["family"].as_str().unwrap_or_default().to_string();
        let agent_name = offer["agentName"]
            .as_str()
            .unwrap_or("this agent")
            .to_string();
        let queued = offer["queued"] == true;
        let native_default = offer["nativeDefault"] == true;
        let working = self.snapshot["working"] == true;

        let (icon_path, label, tooltip_text, aria_label) = if queued {
            let tooltip = offer["queuedTooltip"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            (
                "titlebar/clock.svg",
                "Switching to Native".to_string(),
                tooltip.clone(),
                format!(
                    "Switching {agent_name} to Native. {}",
                    tooltip.replace('\n', " ")
                ),
            )
        } else {
            (
                "titlebar/bolt.svg",
                "Switch to Native".to_string(),
                format!(
                    "Ghostex talks to {agent_name} directly, so it's more stable. Same conversation."
                ),
                format!("Switch {agent_name} to Native mode"),
            )
        };

        let click_family = family.clone();
        let click_agent_name = agent_name.clone();
        let dismiss_family = family.clone();
        let dismiss_aria = if queued {
            "Cancel Switch to Native".to_string()
        } else {
            format!("Hide Switch to Native for {agent_name}")
        };

        let shown_label = self.band_label(
            super::pills_strip::SQUEEZE_CHIPS,
            &label,
            FontWeight::MEDIUM,
            12.5,
            p,
            cx,
        );
        // Without its label a tooltip names it.
        let unnamed = shown_label.is_none() && !queued;

        Some(
            div()
                .id("chat-native-switch-chip")
                .role(gpui::Role::Button)
                .aria_label(aria_label)
                .flex()
                .items_center()
                .flex_shrink_0()
                .h(px(super::chat_pills::PILL_HEIGHT * s))
                .gap(px(5.0 * s))
                .pl(px(8.0 * s))
                .pr(px(5.0 * s))
                .rounded(px(super::chat_pills::PILL_RADIUS * s))
                .border(px(s))
                .border_color(p.foreground.opacity(0.1))
                .text_size(px(12.5 * s))
                .line_height(px(19.0 * s))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(p.foreground)
                .chat_cursor_pointer()
                .hover(|style| style.bg(p.foreground.opacity(0.06)))
                // Queued, the whole chip says what the switch waits on. Otherwise only its (i)
                // has a tooltip, the modes card (CDXC:AgentProviders 2026-12-09 in gx-chat-core
                // extras/native_switch.rs).
                .when(queued, |chip| {
                    chip.tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(tooltip_text.clone()).build(window, cx)
                    })
                })
                .when(unnamed, |chip| {
                    chip.tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(label.clone()).build(window, cx)
                    })
                })
                .child(
                    svg()
                        .path(icon_path)
                        .size(px(13.0 * s))
                        .flex_shrink_0()
                        .text_color(p.foreground.opacity(0.9)),
                )
                .children(shown_label)
                .when(queued, |chip| {
                    chip.child(
                        svg()
                            .path("titlebar/info-circle.svg")
                            .size(px(13.0 * s))
                            .flex_shrink_0()
                            .text_color(p.foreground.opacity(0.9)),
                    )
                })
                .when(!queued, |chip| {
                    let info = ghostex_gx_chat_core::extras::native_switch::SWITCH_MODES_INFO;
                    chip.child(
                        div()
                            .id("chat-native-switch-chip-info")
                            .role(gpui::Role::Button)
                            .aria_label(info.replace('\n', " "))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(18.0 * s))
                            .rounded_full()
                            .hover(|style| style.bg(p.foreground.opacity(0.14)))
                            .child(
                                svg()
                                    .path(crate::app::consts::TITLEBAR_ICON_INFO)
                                    .size(px(13.0 * s))
                                    .text_color(p.foreground.opacity(0.65)),
                            )
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .tooltip_stays_on_press()
                            .tooltip(|window, cx| switch_modes_card(window, cx)),
                    )
                })
                .child(
                    div()
                        .id("chat-native-switch-chip-dismiss")
                        .role(gpui::Role::Button)
                        .aria_label(dismiss_aria)
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(18.0 * s))
                        .rounded_full()
                        .text_color(p.foreground.opacity(0.65))
                        .hover(|style| {
                            style
                                .bg(p.foreground.opacity(0.14))
                                .text_color(p.foreground)
                        })
                        .child(
                            svg()
                                .path("titlebar/x.svg")
                                .size(px(11.0 * s))
                                .text_color(p.foreground.opacity(0.65)),
                        )
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if queued {
                                this.host("cancelSwitchToNative", json!({}), cx);
                            } else {
                                this.invoke(
                                    json!({
                                        "type": "dismissNativeSwitchOffer",
                                        "family": dismiss_family,
                                    }),
                                    cx,
                                );
                                this.host(
                                    "dismissNativeSwitchOffer",
                                    json!({ "family": dismiss_family }),
                                    cx,
                                );
                            }
                        })),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if queued {
                        this.host("cancelSwitchToNative", json!({}), cx);
                    } else {
                        this.host(
                            "switchToNative",
                            json!({
                                "family": click_family,
                                "agentName": click_agent_name,
                                "nativeDefault": native_default,
                                "working": working,
                                "source": "pill",
                            }),
                            cx,
                        );
                    }
                }))
                .into_any_element(),
        )
    }
}

/// Width of the modes card, its padding included.
const SWITCH_MODES_CARD_WIDTH: f32 = 290.0;
/// Width of the modes card's panel beside the chat menu.
pub(crate) const SWITCH_MODES_PANEL_WIDTH: f32 = 290.0;
/// The card's own side padding plus a line's icon and gap: what a line's text loses of the width.
pub(crate) const SWITCH_MODES_TEXT_INSET: f32 = 2.0 * BODY_PAD + ICON_BOX + ICON_GAP;
const BODY_PAD: f32 = 6.0;
const ICON_BOX: f32 = 20.0;
const ICON_GAP: f32 = 8.0;
const TITLE_LINE: f32 = 17.0;
const TEXT_LINE: f32 = 16.0;
const TEXT_SIZE: f32 = 12.0;
const LINE_GAP: f32 = 8.0;
const FOOTER_LINE: f32 = 15.0;

/// The modes card's lines: an icon row per mode saying who it is for, then "Same conversation
/// either way." (CDXC:AgentProviders 2026-12-09 in gx-chat-core extras/native_switch.rs; the
/// phone's words are apps/mobile/app/src/chat/native/composer/switchInfo.ts). Drawn in the
/// chip's tooltip and in the panel beside the chat menu.
pub(crate) fn switch_modes_body(
    foreground: gpui::Hsla,
    secondary: gpui::Hsla,
    scale: f32,
) -> gpui::Div {
    use ghostex_gx_chat_core::extras::native_switch::{
        SWITCH_MODES_FOOTER, SWITCH_MODES_NATIVE, SWITCH_MODES_TERMINAL,
    };
    let s = scale;
    let mode = |icon: &'static str, tint: u32, title: &'static str, text: &'static str| {
        div()
            .flex()
            .items_start()
            .gap(px(ICON_GAP * s))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(ICON_BOX * s))
                    .rounded(px(5.0 * s))
                    .bg(foreground.opacity(0.08))
                    .child(
                        svg()
                            .path(icon)
                            .size(px(13.0 * s))
                            .text_color(gpui::Hsla::from(gpui::rgb(tint))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.5 * s))
                            .line_height(px(TITLE_LINE * s))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(foreground)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(TEXT_SIZE * s))
                            .line_height(px(TEXT_LINE * s))
                            .text_color(secondary)
                            .child(text),
                    ),
            )
    };
    div()
        .flex()
        .flex_col()
        .gap(px(LINE_GAP * s))
        .px(px(BODY_PAD * s))
        .py(px(BODY_PAD * s))
        .child(mode(
            "titlebar/bolt.svg",
            0xf2c14e,
            "Native",
            SWITCH_MODES_NATIVE,
        ))
        .child(mode(
            "titlebar/terminal-2.svg",
            0x9ab4ff,
            "Terminal-based",
            SWITCH_MODES_TERMINAL,
        ))
        .child(
            div()
                .text_size(px(11.5 * s))
                .line_height(px(FOOTER_LINE * s))
                .text_color(secondary)
                .child(SWITCH_MODES_FOOTER),
        )
}

/// The height [`switch_modes_body`] takes at scale 1 when its text may be `text_room` wide.
pub(crate) fn switch_modes_body_height(window: &gpui::Window, font: String, text_room: f32) -> f32 {
    use ghostex_gx_chat_core::extras::native_switch::{SWITCH_MODES_NATIVE, SWITCH_MODES_TERMINAL};
    let lines = |text: &str| {
        let run = gpui::TextRun {
            len: text.len(),
            font: gpui::font(font.clone()),
            ..Default::default()
        };
        let width = f32::from(
            window
                .text_system()
                .shape_line(text.to_owned().into(), px(TEXT_SIZE), &[run], None)
                .width,
        );
        // A word that does not fit moves whole to the next line, so leave a little slack.
        (width / (text_room * 0.92).max(1.0)).ceil().max(1.0)
    };
    2.0 * BODY_PAD
        + 2.0 * TITLE_LINE
        + TEXT_LINE * (lines(SWITCH_MODES_NATIVE) + lines(SWITCH_MODES_TERMINAL))
        + 2.0 * LINE_GAP
        + FOOTER_LINE
}

/// The card behind the (i) of the Switch to Native chip: [`switch_modes_body`] in the app's
/// frosted tooltip bubble.
pub(crate) fn switch_modes_card(window: &mut gpui::Window, cx: &mut gpui::App) -> gpui::AnyView {
    crate::app::native_sidebar::tooltips::frosted_element_tooltip(
        move |ink, _, _| {
            switch_modes_body(ink.foreground, ink.secondary, 1.0)
                .px_0()
                .py_0()
        },
        SWITCH_MODES_CARD_WIDTH,
        window,
        cx,
    )
}
