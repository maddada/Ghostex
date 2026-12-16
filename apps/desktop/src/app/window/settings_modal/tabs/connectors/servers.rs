//! Services: a workspace's connections to services' own MCP servers (Linear, Notion, or any
//! server by its address), each by its name, with Sign in again and Remove, and the Connect a
//! service… button that opens the Connect dialog (connect_dialog.rs).
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, settings_button, settings_list_item, settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{busy_key, flag, list, text};
use super::widgets::{detail, note_row};
use gpui::{
    AnyElement, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, px,
};
use gpui_component::h_flex;
use serde_json::Value;

impl ConnectorsTab {
    pub(super) fn servers_section(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        title: String,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let servers = workspace.get("servers")?;
        let id = text(workspace, "workspaceId");
        let offline = !self.rpc_available(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        for connection in list(servers, "connections") {
            let connection_id = text(&connection, "id");
            let name = text(&connection, "name");
            let signed_in = flag(&connection, "signedIn");
            let error = text(&connection, "error");
            let line = if !signed_in {
                "Needs a sign-in".to_string()
            } else if !error.is_empty() {
                format!("Couldn't list its tools: {error}")
            } else {
                match connection.get("toolCount").and_then(Value::as_u64) {
                    Some(count) => format!("{count} tools · {}", text(&connection, "url")),
                    None => text(&connection, "url"),
                }
            };
            let mut controls = h_flex().items_center().gap(px(8.0));
            if !signed_in {
                let busy = self.is_busy(&id, &format!("server-sign-in-{connection_id}"));
                let (workspace, reference) = (id.clone(), connection_id.clone());
                controls = controls.child(settings_button(
                    p,
                    SharedString::from(format!("connectors-{id}-server-sign-in-{connection_id}")),
                    if busy { "Opening…" } else { "Sign in again" },
                    None,
                    ButtonVariant::Outline,
                    offline || busy,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.server_sign_in(&workspace, &reference, cx)
                    },
                    cx,
                ));
            }
            let removing = self.is_busy(&id, &format!("server-remove-{connection_id}"));
            let (workspace, reference) = (id.clone(), connection_id.clone());
            controls = controls.child(settings_button(
                p,
                SharedString::from(format!("connectors-{id}-server-remove-{connection_id}")),
                if removing { "Removing…" } else { "Remove" },
                None,
                ButtonVariant::Outline,
                offline || removing,
                None,
                move |page: &mut Self, _window, cx| page.server_remove(&workspace, &reference, cx),
                cx,
            ));
            rows.push(settings_list_item(
                p,
                Some(if !signed_in || !error.is_empty() {
                    ListItemStatus::Warning
                } else {
                    ListItemStatus::Success
                }),
                None,
                crate::app::screenshot_mode::masked_string(name),
                Some(detail(line)),
                Some(controls.into_any_element()),
            ));
        }
        if rows.is_empty() {
            rows.push(settings_list_item(
                p,
                Some(ListItemStatus::Neutral),
                None,
                "No services connected here yet",
                Some(detail(
                    "Linear, Notion, Atlassian, Sentry and more, signed in once for every agent.",
                )),
                None,
            ));
        }
        if let Some(note) = self.notes.get(&busy_key(&id, "servers")) {
            rows.push(note_row(p, note));
        }
        rows.extend(self.sign_in_panel(p, &id, "servers", cx));
        let workspace_id = id.clone();
        let connect = settings_button(
            p,
            SharedString::from(format!("connectors-{id}-connect-service")),
            "Connect a service…",
            None,
            ButtonVariant::Outline,
            offline,
            None,
            move |page: &mut Self, window, cx| {
                page.open_connect_dialog(&workspace_id, None, window, cx)
            },
            cx,
        );
        settings_section(
            p,
            title,
            Some("Services connected on the hub with their own sign-in. Every agent in this workspace finds their tools.".into()),
            Some(connect),
            rows,
        )
    }
}
