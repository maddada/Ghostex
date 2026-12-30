//! A workspace's connection to a service's own MCP server (Linear, Notion, or any server by its
//! address) as a row of the app's view: its name and state, Sign in again and Remove. New ones
//! come from the Connect dialog (connect_dialog.rs).
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, settings_button, settings_list_item,
};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{flag, text};
use super::widgets::detail;
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, px};
use gpui_component::h_flex;
use serde_json::Value;

impl ConnectorsTab {
    pub(super) fn server_row(
        &mut self,
        p: &SettingsPalette,
        workspace: &str,
        connection: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = workspace.to_string();
        let offline = !self.rpc_available(cx);
        let connection_id = text(connection, "id");
        let name = text(connection, "name");
        let signed_in = flag(connection, "signedIn");
        let error = text(connection, "error");
        let line = if !signed_in {
            "Needs a new sign-in".to_string()
        } else if !error.is_empty() {
            ghostex_i18n::tr_args("Couldn't list its tools: {error}", &[("error", &error)])
        } else {
            match connection.get("toolCount").and_then(Value::as_u64) {
                Some(count) => ghostex_i18n::tr_args(
                    "{count} tools · {address}",
                    &[
                        ("count", &count.to_string()),
                        ("address", &text(connection, "url")),
                    ],
                ),
                None => text(connection, "url"),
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
                move |page: &mut Self, _window, cx| page.server_sign_in(&workspace, &reference, cx),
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
        settings_list_item(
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
        )
    }
}
