//! The header's Session details button: the focused chat's context ring with its percentage, which
//! opens and closes that chat's Session details panel.
//!
//! CDXC:SessionDetails 2026-10-25 DECISION:
//! User (Q4): the button is "a small context ring with the %", so the context use shows even with the panel closed. It shows while the focused session is a chat, of any agent since Q555 (it was Claude's alone before), and the button is pinned (header_pins.rs; the panel is no longer an extension that can be off, 2026-11-27); it sits before the ⋯ menu so a narrow column never scrolls it away. Its hover adds the context's tokens ("250k / 1m") since the chat box's ring left the computer (2026-11-27).
//! SEE-ALSO: apps/desktop/src/app/session_chat/session_details.rs (the switch), apps/gpui-web/src/shell.rs (the web header's copy).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::ElementExt as _;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::header_pins_look::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::native_chat::session_details::{session_details_ring, session_details_ring_label};
use crate::app::window::agent_update_password_modal::*;
use crate::app::window::hey_ghostex_setup_modal::*;
use crate::prelude::*;

impl GhostexGpuiApp {
    pub(crate) fn render_workarea_header_session_details_button(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        self.render_session_details_button(self.session_details_target_session()?, cx)
    }

    /// The button for the chat of `session`, which is the one in front.
    pub(crate) fn render_session_details_button(
        &self,
        session: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let chat = self.native_chat_view_for_shell_session(session)?;
        let open = self.session_details_open(session);
        let (percent, label, tokens) = {
            let chat = chat.read(cx);
            if !chat.session_details_available() {
                return None;
            }
            let (percent, label) = chat.session_details_ring();
            (percent, label, chat.context_tokens_label())
        };
        let action = if open {
            "Hide session details"
        } else {
            "Show session details"
        };
        // The context's tokens, which the chat box's ring showed on hover before it left the
        // computer's chat box (CDXC:SessionDetails 2026-11-27 on `context_tokens_label`).
        let tooltip: gpui::SharedString = match tokens {
            Some(tokens) => format!("{action} \u{b7} {tokens}").into(),
            None => action.into(),
        };
        let bounds = self.session_details.button_bounds.clone();
        let text = titlebar_active_text_color();
        Some(
            div()
                .id("ghostex-gpui-workarea-header-session-details")
                .role(gpui::Role::Button)
                .aria_label("Session Details")
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(5.0))
                .h(px(TITLEBAR_CONTROL_HEIGHT))
                .px(px(TITLEBAR_BUTTON_HORIZONTAL_PADDING))
                .rounded(px(TITLEBAR_BUTTON_RADIUS))
                .cursor_default()
                .when(cfg!(target_os = "windows"), |this| this.occlude())
                .when(open, |this| this.bg(titlebar_button_hover_color()))
                .hover(|this| this.bg(titlebar_button_hover_color()))
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .size(px(super::header_pins::HEADER_ICON_BOX))
                        .items_center()
                        .justify_center()
                        .child(session_details_ring(
                            percent.unwrap_or(0.0) as f32,
                            text.opacity(0.18),
                            text,
                            14.0,
                        )),
                )
                .child(session_details_ring_label(label, text))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
                })
                // A pane's bar in Flow always has it (islands/bar_buttons.rs), so nothing to unpin.
                .when(!self.islands_on(), |this| {
                    this.on_mouse_down(
                        MouseButton::Right,
                        super::header_pins::header_slot_right_click(
                            super::header_pins::HeaderSlot::SessionDetails,
                            cx,
                        ),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.toggle_session_details(cx);
                    }),
                )
                .on_prepaint(move |painted, _, _| bounds.set(painted))
                .into_any_element(),
        )
    }
}
