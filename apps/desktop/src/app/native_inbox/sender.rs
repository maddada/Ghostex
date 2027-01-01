//! Who sent an item of the Inbox of every project: the agent's logo and the chat's name, first in its
//! menu and on its card. A click opens that chat where the item was sent (CDXC:Coordinators 2026-12-28 DECISION in gx-chat-core extras/inbox_sender.rs).

use gpui::{AnyElement, Context, SharedString, div, prelude::*};
use serde_json::{Value, json};

use ghostex_gx_core::SessionKey;

use super::page::InboxPage;
use super::parts::{ROW_TEXT, at, icon_at};
use super::rows::text;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{ModalPalette, hsla, ui_hover_wash};

const NAME_MAX: f32 = 180.0;

/// The chat that sent `row` as the app opens it: the worker whose question a coordinator's chat
/// lists, else the chat that lists it. `null` for an item of Ghostex's own.
pub(super) fn open_of(row: &Value) -> Value {
    if row["openThread"].is_object() {
        return row["openThread"].clone();
    }
    // A worker that was deleted can't be opened, and the chat that lists its item isn't it.
    let gone = row["sender"]["own"] == false;
    if gone || text(row, "chat").is_empty() || row["approvalRequest"].is_object() {
        return Value::Null;
    }
    json!({ "at": row["sentAt"] })
}

fn named(row: &Value) -> (&str, &str) {
    let sender = &row["sender"];
    match sender["title"].as_str() {
        Some(title) => (title, sender["agent"].as_str().unwrap_or_default()),
        None => (text(row, "chat"), text(row, "agent")),
    }
}

/// The logo's own colour; a white one is dark on light, as in the chat (`agent_accent`).
fn agent_color(agent: &str, light: bool) -> gpui::Rgba {
    match crate::app::helpers::workspace_tab_agent_icon_accent_color(agent) {
        0xffffff | 0xedecec if light => gpui::rgb(0x27272a),
        color => gpui::rgb(color),
    }
}

/// The first row of the item's menu.
pub(super) fn menu_row(row: &Value, command: Value) -> Value {
    let (name, agent) = named(row);
    let mut item = json!({
        "label": format!("Go to {}", masked_string(name)),
        "letter": "g",
        "tooltip": "Open the chat that sent this, where it was sent. Its agent isn't started.",
        "command": command,
    });
    match crate::app::helpers::workspace_tab_agent_icon_path(agent) {
        Some(logo) => {
            let color = crate::app::helpers::workspace_tab_agent_icon_accent_color(agent);
            item["iconPath"] = json!(logo);
            item["iconColor"] = json!(format!("#{color:06x}"));
        }
        None => item["iconPath"] = json!("titlebar/message.svg"),
    }
    item
}

impl InboxPage {
    pub(super) fn sender(
        &self,
        id: SharedString,
        session: &SessionKey,
        row: &Value,
        key: &str,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = open_of(row);
        if !open.is_object() {
            return None;
        }
        let (name, agent) = named(row);
        let name = masked_string(name);
        let tip = format!("Open the chat: {name}");
        let (icon, color) = match crate::app::helpers::workspace_tab_agent_icon_path(agent) {
            Some(logo) => (logo, agent_color(agent, p.light)),
            None => ("titlebar/message.svg", p.muted),
        };
        let wash = ui_hover_wash(p.foreground);
        let (session, key) = (session.clone(), key.to_string());
        Some(
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(tip.clone())
                .tab_index(0)
                .flex()
                .items_center()
                .flex_shrink_0()
                .h(at(28.0))
                .px(at(8.0))
                .gap(at(6.0))
                .rounded(at(6.0))
                .cursor_pointer()
                .text_size(at(ROW_TEXT))
                .text_color(hsla(p.muted))
                .hover(move |chip| chip.bg(hsla(wash)))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                })
                .child(icon_at(icon, 14.0, color))
                .child(div().max_w(at(NAME_MAX)).truncate().child(name))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let (session, key, open) = (session.clone(), key.clone(), open.clone());
                    let beside = event.modifiers().alt;
                    this.with_app(cx, move |app, cx| {
                        app.open_inbox_sender(session, open, Some(key), beside, cx)
                    });
                }))
                .into_any_element(),
        )
    }
}
