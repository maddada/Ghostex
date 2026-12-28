//! Who sent a Live page, at the left of its window's bar: the agent's logo and the chat's name; a
//! click opens that chat where the page was sent.
//!
//! CDXC:SessionChat 2026-12-28 DECISION:
//! User: "we added on the card which worker agent sent the card, but can we add same thing on the titlebar of live pages please? also clicking should take me to that worker". So every Live page names its sender in its bar, in its own window and beside a chat: the worker when a coordinator passed the page on, else the chat that made it. In a narrow window the name shortens, then only the logo stays. A page someone else opens from a share link has no such bar and doesn't say it.
//! SEE-ALSO: server/src/visual_pages/source.rs (`sender`), app/gx_store/chat_follow.rs (`open_page_sender`).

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

/// The button's logo with its padding, and what the name takes beside it.
const LOGO: f32 = 14.0;
const PAD: f32 = 8.0;
const GAP: f32 = 6.0;
/// A name with less room than this would be a letter or two, so only the logo stays.
const NAME_LEAST: f32 = 56.0;
const NAME_MAX: f32 = 260.0;
/// Before the button, and left after it to move the window by.
const BESIDE: f32 = 12.0 + 24.0;

/// The logo's own colour; a white one is dark on a light page, as in the chat (`agent_accent`).
fn logo_color(agent: &str, light: bool) -> gpui::Rgba {
    match crate::app::helpers::workspace_tab_agent_icon_accent_color(agent) {
        0xffffff | 0xedecec if light => gpui::rgb(0x27272a),
        color => gpui::rgb(color),
    }
}

impl GpuiVisualPageModalWindow {
    /// What the send bar leaves for the sender: at least its logo.
    pub(super) fn sender_least_room(&self) -> f32 {
        self.sender.as_ref().map_or(0.0, |_| LOGO + 2.0 * PAD)
    }

    /// Measures the part of the bar the sender is in, which the page's buttons share.
    pub(super) fn sender_room_probe(&self, cx: &Context<Self>) -> impl gpui::IntoElement + use<> {
        let (room, view) = (self.sender_room.clone(), cx.weak_entity());
        gpui::canvas(
            move |bounds, _, cx| {
                let width = f32::from(bounds.size.width);
                if room.get().is_none_or(|known| (known - width).abs() > 0.5) {
                    room.set(Some(width));
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    pub(super) fn sender_button(
        &self,
        glass: ControlGlass,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sender = self.sender.clone()?;
        let band = (self.sender_room.get())
            .unwrap_or_else(|| f32::from(self.page_area(window).size.width) / 2.0);
        // A notice stands after it in the same place.
        let band = if self.notice.is_some() {
            band / 2.0
        } else {
            band
        };
        let name_room = band - BESIDE - self.sender_least_room() - GAP;
        let name = crate::app::screenshot_mode::masked_string(sender.title.clone());
        let tip = format!("Open the chat: {name}");
        let (icon, icon_color) =
            match crate::app::helpers::workspace_tab_agent_icon_path(&sender.agent) {
                Some(logo) => (logo, logo_color(&sender.agent, self.glass.light).into()),
                None => ("titlebar/message.svg", glass.icon),
            };
        let hover = glass.text.opacity(0.08);
        Some(
            div()
                .id("visual-page-sender")
                .role(gpui::Role::Button)
                .aria_label(tip.clone())
                .flex()
                .items_center()
                .gap(px(GAP))
                .flex_shrink_0()
                .h(px(28.0))
                .px(px(PAD))
                .rounded(px(8.0))
                .cursor_pointer()
                .text_size(px(13.0))
                .text_color(glass.text)
                .hover(move |style| style.bg(hover))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                })
                // The bar behind it moves the window, and a double click there resizes it.
                .occlude()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    svg()
                        .path(icon)
                        .flex_none()
                        .size(px(LOGO))
                        .text_color(icon_color),
                )
                .when(name_room >= NAME_LEAST, |button| {
                    let most = px(name_room.min(NAME_MAX));
                    button.child(div().max_w(most).truncate().child(name))
                })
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
