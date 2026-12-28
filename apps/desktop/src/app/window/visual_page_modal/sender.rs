//! Who sent a Live page, at the left of its window's bar: the agent's logo and the chat's name; a
//! click opens that chat where the page was sent (CDXC:Coordinators 2026-12-28 DECISION in
//! gx-chat-core extras/inbox_sender.rs).

use gpui::{AnyElement, Context, div, prelude::*, px, svg};
use serde_json::Value;

use super::{ControlGlass, GpuiVisualPageModalWindow, VisualPageModalCommand};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PageSender {
    project_id: String,
    session_id: String,
    title: String,
    agent: String,
    /// What opens its chat: the worker's when a coordinator's chat got the page from one, and when it
    /// was sent.
    open: Value,
}

impl PageSender {
    /// Who sent it, from an answer of `readVisualPageSource`; `None` when that chat is gone.
    pub(super) fn of(status: &Value) -> Option<Self> {
        let text = |value: &Value| {
            value
                .as_str()
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let sender = Self {
            project_id: text(&status["projectId"]),
            session_id: text(&status["sessionId"]),
            title: text(&status["sender"]["title"]),
            agent: text(&status["sender"]["agent"]),
            open: serde_json::json!({
                "serverId": status["sender"]["serverId"],
                "projectId": status["sender"]["projectId"],
                "sessionId": status["sender"]["sessionId"],
                "at": status["createdAtMs"],
            }),
        };
        (!sender.title.is_empty() && !sender.project_id.is_empty() && !sender.session_id.is_empty())
            .then_some(sender)
    }
}

impl GpuiVisualPageModalWindow {
    pub(super) fn sender_button(
        &self,
        glass: ControlGlass,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sender = self.sender.clone()?;
        let name = crate::app::screenshot_mode::masked_string(sender.title.clone());
        let tip = format!("Open the chat: {name}");
        let icon = crate::app::helpers::workspace_tab_agent_icon_path(&sender.agent)
            .unwrap_or("titlebar/message.svg");
        let hover = glass.text.opacity(0.08);
        Some(
            div()
                .id("visual-page-sender")
                .role(gpui::Role::Button)
                .aria_label(tip.clone())
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .max_w(px(280.0))
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .text_size(px(13.0))
                .text_color(glass.text)
                .hover(move |style| style.bg(hover))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                })
                // The band behind it moves the window.
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    svg()
                        .path(icon)
                        .flex_none()
                        .size(px(14.0))
                        .text_color(glass.icon),
                )
                .child(div().min_w_0().truncate().child(name))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    this.close_more_menu(cx);
                    (this.host)(
                        VisualPageModalCommand::OpenSender {
                            project_id: sender.project_id.clone(),
                            session_id: sender.session_id.clone(),
                            open: sender.open.clone(),
                            beside: event.modifiers().alt,
                        },
                        cx,
                    )
                }))
                .into_any_element(),
        )
    }
}
