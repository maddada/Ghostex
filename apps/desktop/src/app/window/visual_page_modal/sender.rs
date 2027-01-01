//! Who sent a Live page, first in its window's ⋯ menu (`more_menu_panel.rs`): the agent's logo and
//! "Go to" with the chat's name, as in the Inbox's menus. A click opens that chat where the page was
//! sent.
//!
//! CDXC:LivePages 2026-12-29 DECISION:
//! User, of the sender's name in the bar: "please move the name of the agent in the titlebar of the live page to instead be top of this menu here". So the bar never names the sender, in the page's own window or beside a chat, and the name leads the menu, above every heading. A page whose sender is gone has no such row. Supersedes the 2026-12-28 decisions that put the name in the bar, at its outer end.
//! Of the name itself, 2026-12-28: "we added on the card which worker agent sent the card, but can we add same thing on the titlebar of live pages please? also clicking should take me to that worker". It is the worker when a coordinator passed the page on, else the chat that made it.
//! SEE-ALSO: server/src/visual_pages/source.rs (`sender`), app/gx_store/chat_follow.rs (`open_page_sender`), app/native_inbox/sender.rs (`menu_row`, the same words).

use std::rc::Rc;

use gpui::Context;
use serde_json::Value;

use super::more_menu_panel::MenuRow;
use super::{GpuiVisualPageModalWindow, VisualPageModalCommand};
use crate::app::screenshot_mode::{masked_string, tooltip};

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

    /// Puts the name and the logo on the menu's row.
    pub(super) fn name_row(&self, row: &mut MenuRow, light: bool) {
        let name = masked_string(self.title.clone());
        row.label = format!("Go to {name}").into();
        if let Some(logo) = crate::app::helpers::workspace_tab_agent_icon_path(&self.agent) {
            row.icon = Some(logo);
            row.icon_color = Some(logo_color(&self.agent, light).into());
        }
        let tip = format!("Open the chat: {name}");
        row.tip = Some(Rc::new(move |window, cx| {
            tooltip(tip.clone()).build(window, cx)
        }));
    }
}

/// The logo's own colour; a white one is dark on a light page, as in the chat (`agent_accent`).
fn logo_color(agent: &str, light: bool) -> gpui::Rgba {
    match crate::app::helpers::workspace_tab_agent_icon_accent_color(agent) {
        0xffffff | 0xedecec if light => gpui::rgb(0x27272a),
        color => gpui::rgb(color),
    }
}

impl GpuiVisualPageModalWindow {
    /// Opens the sender's chat, `beside` the one on screen with Option or Alt held.
    pub(super) fn open_sender(&mut self, beside: bool, cx: &mut Context<Self>) {
        self.close_more_menu(cx);
        let Some(sender) = self.sender.clone() else {
            return;
        };
        (self.host)(
            VisualPageModalCommand::OpenSender {
                project_id: sender.project_id,
                session_id: sender.session_id,
                open: sender.open,
                beside,
            },
            cx,
        )
    }
}
