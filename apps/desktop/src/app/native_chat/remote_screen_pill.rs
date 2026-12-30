//! The Remote screen button at the left of the chat box's pill strip, right after the where pill
//! (pills_strip.rs): a monitor icon with no words that opens the screen of the computer the session
//! runs on, in the window the rail's Remote screen menu opens.
//!
//! CDXC:RemoteScreen 2026-12-17 DECISION:
//! User: "i want to see a button on the pills bar that looks like a screen that i can click to
//! access the screen of the machine that i'm in the session with. it has to be on the left side
//! though to the right of the machine and branch and just be showing an icon not showing any text.
//! but we need tooltip for it", and of the tooltip's words: "Control <machine> screen". It stays while that computer has Remote screen off or can't share:
//! the window it opens says why and what to do. A session on the computer you are at, in a Cloud Box
//! or in a box has no other screen to open, so it has no button, and neither does the web page, which
//! opens no remote screen. A pane too narrow for it beside the pills that never fold leaves it out
//! (pills_strip.rs `remote_screen_fits`); the rail's menu still opens the screen. The phone draws the same button in PillsStrip.tsx.

use super::{appearance::ChatAppearance, cursor::ChatCursor as _, state::NativeChatView};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use serde_json::json;

/// The button's measures (unscaled), a panel pill's without its label (chat_pills.rs `chat_pill`).
const PAD: f32 = 7.0;
const ICON: f32 = 14.0;
const BORDER: f32 = 1.0;

/// The button's border box width (unscaled), for the strip's fit.
const WIDTH: f32 = 2.0 * (BORDER + PAD) + ICON;

impl NativeChatView {
    /// The name of the other computer this session runs on, while its screen can be asked for.
    pub(super) fn remote_screen_computer(&self) -> Option<String> {
        if cfg!(ghostex_web) || self.config.machine_id == crate::app::gx_chat::LOCAL_MACHINE_ID {
            return None;
        }
        let machine = &self.snapshot["wherePill"]["machine"];
        (machine["kind"] == "remote")
            .then(|| machine["name"].as_str().unwrap_or_default().to_string())
    }

    /// What the button adds to the where pill's width in the strip's fit (unscaled), its gap
    /// included; 0 without one.
    pub(super) fn remote_screen_pill_room(&self) -> f32 {
        if self.remote_screen_computer().is_some() {
            super::pills_strip::PILL_GAP + WIDTH
        } else {
            0.0
        }
    }

    pub(super) fn remote_screen_pill(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let computer = self.remote_screen_computer()?;
        let s = p.scale;
        let label = format!("Control {computer} screen");
        let tooltip = label.clone();
        Some(
            div()
                .id("chat-pill-remote-screen")
                .role(gpui::Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .flex_shrink_0()
                .h(px(super::chat_pills::PILL_HEIGHT * s))
                .px(px(PAD * s))
                .rounded(px(super::chat_pills::PILL_RADIUS * s))
                .border(px(BORDER * s))
                .border_color(p.foreground.opacity(0.1))
                .chat_cursor_pointer()
                .hover(|style| style.bg(p.foreground.opacity(0.06)))
                .child(
                    svg()
                        .path("titlebar/device-desktop.svg")
                        .size(px(ICON * s))
                        .flex_shrink_0()
                        .text_color(p.card_muted),
                )
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    let machine_id = this.config.machine_id.clone();
                    this.host("openRemoteScreen", json!({ "machineId": machine_id }), cx);
                }))
                .into_any_element(),
        )
    }
}
