//! The Connect app dialog (the Connectors page's Connect app): the services Ghostex knows, each
//! with the way it recommends connecting it and "Added" once it is shared, then that way for the one picked: a browser sign-in to the
//! service's own server under a name the user chooses, the GitHub CLI sign-in, Composio, Slack's
//! two ways, or any server by its address. The list and each way come from gxserver
//! (`serverCatalog` in `/api/readConnectors`, server/src/connectors/servers/catalog.rs).
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Connectors Hub, Q1099) on Slack: "we just tell the user to connect their codex/antigravity/claude to their company using the slack connector from there. composio could also be a good option that's shared among many tools in case the user is able to install it on that slack workspace (if they are admin or can ask admin to accept for example and if they dont want to configure the slack connector multiple times)". So Slack's page shows exactly those two ways and no Ghostex Slack app.
use super::super::super::fields::{
    ButtonVariant, SettingsDialogSpec, dialog_footer, settings_button, settings_dialog,
    settings_list_item_wrapped_with_icon, settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{flag, list, text};
use super::view::View;
use super::widgets::detail;
use crate::app::window::native_modal_kit::*;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, FontWeight, IntoElement,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::v_flex;
use serde_json::Value;

/// Claude's own connectors page, where a Claude login adds Slack (decision 4).
const CLAUDE_CONNECTORS_URL: &str = "https://claude.ai/customize/connectors";

pub(super) struct ConnectDialog {
    workspace: String,
    /// The service picked (a `serverCatalog` id); `None` shows the list.
    selected: Option<String>,
    name: Entity<InputState>,
    url: Entity<InputState>,
    focus: FocusHandle,
}

impl ConnectorsTab {
    /// Opens the Connect dialog for `workspace`, on `service`'s page when given.
    pub(super) fn open_connect_dialog(
        &mut self,
        workspace: &str,
        service: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Optional, like acme"));
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/mcp"));
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.connect = Some(ConnectDialog {
            workspace: workspace.to_string(),
            selected: service.map(str::to_string),
            name,
            url,
            focus,
        });
        cx.notify();
    }

    fn close_connect_dialog(&mut self, cx: &mut Context<Self>) {
        self.connect = None;
        cx.notify();
    }

    fn pick_service(&mut self, service: Option<String>, cx: &mut Context<Self>) {
        if let Some(dialog) = self.connect.as_mut() {
            dialog.selected = service;
        }
        cx.notify();
    }

    pub(super) fn catalog(&self) -> Vec<Value> {
        self.connectors
            .as_ref()
            .map(|connectors| list(connectors, "serverCatalog"))
            .unwrap_or_default()
    }

    fn composio_signed_in(&self, workspace: &str) -> bool {
        super::data::workspaces(self.connectors.as_ref())
            .iter()
            .find(|candidate| text(candidate, "workspaceId") == workspace)
            .and_then(|workspace| workspace.get("composio"))
            .is_some_and(|composio| flag(composio, "signedIn"))
    }

    /// Connects `app` in Composio, or sends the user to sign in to Composio first.
    fn connect_through_composio(
        &mut self,
        workspace: &str,
        app: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        self.connect = None;
        if !self.composio_signed_in(workspace) {
            self.set_view(View::SignIns, cx);
            self.store.update(cx, |store, cx| {
                store.toast(
                    "error",
                    "Sign in to Composio first",
                    &format!("Then choose Connect app to connect {name}."),
                    cx,
                )
            });
            return;
        }
        self.set_view(View::Home, cx);
        self.composio_connect(workspace, app, cx);
    }

    fn submit_server(&mut self, service: &Value, custom: bool, cx: &mut Context<Self>) {
        let Some(dialog) = self.connect.as_ref() else {
            return;
        };
        let workspace = dialog.workspace.clone();
        let name = dialog.name.read(cx).value().trim().to_string();
        let target = if custom {
            dialog.url.read(cx).value().trim().to_string()
        } else {
            text(service, "id")
        };
        if target.is_empty() {
            self.store.update(cx, |store, cx| {
                store.toast(
                    "error",
                    "Add the server's address",
                    "Paste the https:// address its makers give for MCP.",
                    cx,
                )
            });
            return;
        }
        self.connect = None;
        self.set_view(View::Home, cx);
        self.server_add(&workspace, &target, &name, cx);
    }

    /// The dialog, while open.
    pub(super) fn render_connect_dialog(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.connect.as_ref()?;
        let p = &p.nested_dialog();
        let catalog = self.catalog();
        let focus = dialog.focus.clone();
        let picked = dialog
            .selected
            .as_ref()
            .and_then(|id| catalog.iter().find(|service| text(service, "id") == *id))
            .cloned();
        let (spec, body, footer) = match picked {
            None => self.connect_list(p, &catalog, cx),
            Some(service) => self.connect_page(p, &service, window, cx),
        };
        Some(settings_dialog(
            p,
            spec,
            body,
            Some(dialog_footer(footer)),
            Some(&focus),
            |page: &mut Self, _window, cx| page.close_connect_dialog(cx),
            window,
            cx,
        ))
    }

    fn connect_list(
        &mut self,
        p: &SettingsPalette,
        catalog: &[Value],
        cx: &mut Context<Self>,
    ) -> (SettingsDialogSpec, Vec<AnyElement>, Vec<AnyElement>) {
        // The dialog's workspace's map rows, to tell whether each app's own way is connected.
        let rows_by_service: Vec<Value> = self
            .connect
            .as_ref()
            .and_then(|dialog| self.map_workspace(&dialog.workspace))
            .map(|workspace| list(&workspace, "rows"))
            .unwrap_or_default();
        let rows: Vec<AnyElement> = catalog
            .iter()
            .map(|service| {
                let id = text(service, "id");
                let pick = id.clone();
                let path = text(service, "path");
                let row = rows_by_service
                    .iter()
                    .find(|row| text(row, "service") == id);
                // Added means the way this dialog connects it is there (Executor sharing Gmail
                // leaves Gmail's Composio connection to make). A service's own server can hold a
                // second account ("Linear · clients"), so a connected one offers Add another.
                let has = |key: &str| row.is_some_and(|row| !list(row, key).is_empty());
                let added = match path.as_str() {
                    "server" => has("connectionIds"),
                    "composio" | "slack" => has("composioApps"),
                    "gh" => row.is_some_and(|row| {
                        list(row, "sources").iter().any(|source| source == "gh")
                    }),
                    _ => false,
                };
                let another = added && path == "server";
                let control = if added && !another {
                    super::look::trailing(p, "Added")
                } else {
                    settings_button(
                        p,
                        SharedString::from(format!("connectors-connect-pick-{id}")),
                        if another { "Add another" } else { "Connect" },
                        None,
                        ButtonVariant::Outline,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| {
                            page.pick_service(Some(pick.clone()), cx)
                        },
                        cx,
                    )
                };
                settings_list_item_wrapped_with_icon(
                    p,
                    super::look::app_icon(&id, 18.0, p),
                    text(service, "name"),
                    detail(text(service, "why")),
                    Some(control),
                )
            })
            .collect();
        let cancel = settings_button(
            p,
            "connectors-connect-cancel",
            "Cancel",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| page.close_connect_dialog(cx),
            cx,
        );
        (
            SettingsDialogSpec::new("connectors-connect-dialog", "Connect an app")
                .width(560.0)
                .description(
                    "Pick an app. Ghostex shows the best way to connect it and shares it with every agent."
                        .into_any_element(),
                ),
            vec![v_flex().w_full().gap(px(2.0)).children(rows).into_any_element()],
            vec![cancel],
        )
    }

    fn connect_page(
        &mut self,
        p: &SettingsPalette,
        service: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (SettingsDialogSpec, Vec<AnyElement>, Vec<AnyElement>) {
        let Some(dialog) = self.connect.as_ref() else {
            return (
                SettingsDialogSpec::new("connectors-connect-dialog", ""),
                Vec::new(),
                Vec::new(),
            );
        };
        let workspace = dialog.workspace.clone();
        let (name_input, url_input) = (dialog.name.clone(), dialog.url.clone());
        let id = text(service, "id");
        let name = text(service, "name");
        let path = text(service, "path");
        let app = text(service, "composioApp");
        let back = settings_button(
            p,
            "connectors-connect-back",
            "Back",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| page.pick_service(None, cx),
            cx,
        );
        let field = |label: &str, input: AnyElement| {
            v_flex()
                .w_full()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(label.to_string()),
                )
                .child(input)
                .into_any_element()
        };
        let mut body: Vec<AnyElement> = Vec::new();
        let mut footer = vec![back];
        let title = match path.as_str() {
            "custom" => "Connect an MCP server".to_string(),
            _ => format!("Connect {name}"),
        };
        match path.as_str() {
            "server" | "custom" => {
                if path == "custom" {
                    body.push(field(
                        "Server address",
                        settings_text_input(p, &url_input, None, true, window, cx),
                    ));
                }
                body.push(field(
                    "Name this connection",
                    settings_text_input(p, &name_input, None, false, window, cx),
                ));
                body.push(
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(p.muted))
                        .child(if path == "custom" {
                            "A name tells your connections apart, like acme or clients.".to_string()
                        } else {
                            format!(
                                "A name tells two {name} connections apart, like {name} · acme and {name} · clients."
                            )
                        })
                        .into_any_element(),
                );
                let service = service.clone();
                let custom = path == "custom";
                footer.push(settings_button(
                    p,
                    "connectors-connect-sign-in",
                    if custom {
                        "Connect".to_string()
                    } else {
                        format!("Sign in to {name}")
                    },
                    None,
                    ButtonVariant::Primary,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| page.submit_server(&service, custom, cx),
                    cx,
                ));
            }
            "gh" => {
                footer.push(settings_button(
                    p,
                    "connectors-connect-gh",
                    "Go to GitHub CLI sign-in",
                    None,
                    ButtonVariant::Primary,
                    false,
                    None,
                    |page: &mut Self, _window, cx| {
                        page.close_connect_dialog(cx);
                        page.set_view(View::SignIns, cx);
                    },
                    cx,
                ));
            }
            "slack" => {
                let option = |title: &str, text: &str, button: AnyElement| {
                    v_flex()
                        .w_full()
                        .gap(px(8.0))
                        .p(px(12.0))
                        .rounded(px(MODAL_RADIUS_CONTROL))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(p.foreground))
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .text_color(hsla(p.muted))
                                .child(text.to_string()),
                        )
                        .child(div().child(button))
                        .into_any_element()
                };
                body.push(option(
                    "Each agent's own Slack connector",
                    "In Claude, Codex or Antigravity, add Slack from that agent's own connectors and sign in with your company's Slack. Each agent keeps its own Slack, and Ghostex leaves Slack to it.",
                    settings_button(
                        p,
                        "connectors-connect-slack-claude",
                        "Open Claude's connectors",
                        None,
                        ButtonVariant::Outline,
                        false,
                        None,
                        |page: &mut Self, _window, cx| page.open_url(CLAUDE_CONNECTORS_URL, cx),
                        cx,
                    ),
                ));
                let (slack_workspace, slack_app) = (workspace.clone(), app.clone());
                body.push(option(
                    "Composio, once for every agent",
                    "If you are your Slack's admin, or your admin approves Composio's Slack app, connect Slack once and every agent in this workspace gets it.",
                    settings_button(
                        p,
                        "connectors-connect-slack-composio",
                        "Connect Slack in Composio",
                        None,
                        ButtonVariant::Outline,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| {
                            page.connect_through_composio(&slack_workspace, &slack_app, "Slack", cx)
                        },
                        cx,
                    ),
                ));
            }
            _ => {
                let (composio_workspace, composio_name) = (workspace.clone(), name.clone());
                footer.push(settings_button(
                    p,
                    SharedString::from(format!("connectors-connect-composio-{id}")),
                    "Connect in Composio",
                    None,
                    ButtonVariant::Primary,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.connect_through_composio(&composio_workspace, &app, &composio_name, cx)
                    },
                    cx,
                ));
            }
        }
        (
            SettingsDialogSpec::new("connectors-connect-dialog", title)
                .width(520.0)
                .description(text(service, "why").into_any_element()),
            body,
            footer,
        )
    }
}
