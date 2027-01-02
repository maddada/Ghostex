//! One app in one workspace: who can use it and how, how the hub shares it (Composio, a server
//! connection, Executor, gh or gws), and the copies in agents' own settings. Both copies of an app
//! load (CDXC:Connectors 2026-12-21 in server/src/connectors/map/build.rs), so nothing here asks
//! to remove one.
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, OpenRow, explained, settings_button, settings_list_item,
    settings_list_item_wrapped_with_status, settings_note_row, settings_open_row, settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{flag, list, text};
use super::look::{
    agent_icon, agent_label, app_icon, audience, how, source_name, trailing, view_header,
};
use super::view::View;
use super::widgets::detail;
use gpui::{AnyElement, Context, Div, SharedString};
use serde_json::Value;

impl ConnectorsTab {
    /// The view's header and its sections.
    pub(super) fn app_view(
        &mut self,
        p: &SettingsPalette,
        workspace_id: &str,
        service: &str,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Vec<(String, Div)>) {
        let mut sections = Vec::new();
        let found = self.map_workspace(workspace_id).and_then(|workspace| {
            list(&workspace, "rows")
                .into_iter()
                .find(|row| text(row, "service") == service)
                .map(|row| (workspace, row))
        });
        let Some((workspace, row)) = found else {
            let header = view_header(p, app_icon(service, 30.0, p), service, "", cx);
            if let Some(section) = settings_section(
                p,
                "",
                None,
                None,
                vec![settings_note_row(p, "No agent can use this app anymore.")],
            ) {
                sections.push(("app-gone".to_string(), section));
            }
            return (header, sections);
        };
        let name = text(&row, "name");
        let agents = list(&workspace, "agents");
        let in_hub = flag(&row, "inHub");
        let header = view_header(
            p,
            app_icon(service, 30.0, p),
            name.clone(),
            audience(&row, &agents),
            cx,
        );
        let catalog_app = (!in_hub)
            .then(|| {
                self.catalog()
                    .into_iter()
                    .find(|entry| text(entry, "id") == service)
            })
            .flatten();
        // The callout is this view's one Share with all agents; the agents' copies below offer
        // their own only when Ghostex has no way of its own to connect the app.
        let callout = catalog_app.is_some();
        if let Some(app) = catalog_app {
            let (target, pick) = (workspace_id.to_string(), text(&app, "id"));
            let share = settings_button(
                p,
                SharedString::from(format!("connectors-share-{workspace_id}-{service}")),
                if service == "slack" {
                    "Set up"
                } else {
                    "Share with all agents"
                },
                None,
                ButtonVariant::Primary,
                !self.rpc_available(cx),
                None,
                move |page: &mut Self, window, cx| {
                    page.open_connect_dialog(&target, Some(&pick), window, cx)
                },
                cx,
            );
            if let Some(section) = settings_section(
                p,
                "",
                None,
                None,
                vec![settings_list_item(
                    p,
                    None,
                    None,
                    explained(
                        p,
                        "connectors-app-share",
                        if service == "slack" {
                            ghostex_i18n::tr("Slack for this workspace").to_string()
                        } else {
                            ghostex_i18n::tr_args(
                                "Share {name} with all agents",
                                &[("name", &name)],
                            )
                        },
                        if service == "slack" {
                            "Sign in your Claude accounts, or connect it for every agent through Composio."
                                .to_string()
                        } else {
                            ghostex_i18n::tr_args(
                                "Sign in once and every agent gets it. Agents that have their own {name} keep it too.",
                                &[("name", &name)],
                            )
                        },
                    ),
                    None,
                    Some(share),
                )],
            ) {
                sections.push(("app-share".to_string(), section));
            }
        }
        let mut who: Vec<AnyElement> = agents
            .iter()
            .map(|agent| {
                let line = how(&row, agent).unwrap_or_else(|| "No access".to_string());
                settings_list_item(
                    p,
                    None,
                    Some(agent_icon(&text(agent, "agent"), 18.0, p)),
                    crate::app::screenshot_mode::masked_string(agent_label(agent)),
                    None,
                    Some(trailing(p, line)),
                )
            })
            .collect();
        who.extend(self.claude_option(p, &workspace, &row, cx));
        if let Some(section) = settings_section(p, "Who can use it", None, None, who) {
            sections.push(("app-who".to_string(), section));
        }
        if in_hub && let Some(section) = self.shared_how_section(p, workspace_id, &row, cx) {
            sections.push(("app-how".to_string(), section));
        }
        if in_hub && let Some(read) = self.connectors_workspace(workspace_id) {
            sections.extend(self.service_rules_sections(p, &read, service, cx));
        }
        let copies = self.own_copy_rows(
            p,
            &workspace,
            |found| text(found, "service") == service,
            true,
            !callout,
            cx,
        );
        if let Some(section) = settings_section(
            p,
            "In agents' own settings",
            Some(if in_hub {
                "These load next to the shared one. Ghostex never edits an agent's settings.".into()
            } else {
                "Ghostex never edits an agent's settings.".into()
            }),
            None,
            copies,
        ) {
            sections.push(("app-own".to_string(), section));
        }
        (header, sections)
    }

    /// How the hub shares the app: one row per source, with its own actions.
    fn shared_how_section(
        &mut self,
        p: &SettingsPalette,
        workspace_id: &str,
        row: &Value,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let offline = !self.rpc_available(cx);
        let read = self.connectors_workspace(workspace_id);
        let mut rows: Vec<AnyElement> = Vec::new();
        let composio_apps: Vec<String> = list(row, "composioApps")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let several = composio_apps.len() > 1;
        for slug in &composio_apps {
            let slug = slug.as_str();
            let busy = self.is_busy(workspace_id, &format!("composio-disconnect-{slug}"));
            let (target, app) = (workspace_id.to_string(), slug.to_string());
            rows.push(settings_list_item(
                p,
                Some(ListItemStatus::Success),
                None,
                if several {
                    // Jira and Confluence both share as Atlassian: name which one each is.
                    let name = read
                        .as_ref()
                        .and_then(|read| read.get("composio"))
                        .map(|composio| list(composio, "apps"))
                        .unwrap_or_default()
                        .into_iter()
                        .find(|app| text(app, "slug") == slug)
                        .map(|app| text(&app, "name"))
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| slug.to_string());
                    format!("Composio · {name}")
                } else {
                    "Composio".to_string()
                },
                Some(detail("Signed in once on Composio for every agent here.")),
                Some(settings_button(
                    p,
                    SharedString::from(format!(
                        "connectors-{workspace_id}-composio-disconnect-{slug}"
                    )),
                    if busy {
                        "Disconnecting…"
                    } else {
                        "Disconnect"
                    },
                    None,
                    ButtonVariant::Outline,
                    offline || busy,
                    None,
                    move |page: &mut Self, _window, cx| page.composio_disconnect(&target, &app, cx),
                    cx,
                )),
            ));
        }
        let connections = read
            .as_ref()
            .and_then(|read| read.get("servers"))
            .map(|servers| list(servers, "connections"))
            .unwrap_or_default();
        for id in list(row, "connectionIds") {
            if let Some(connection) = connections.iter().find(|c| c["id"] == id) {
                rows.push(self.server_row(p, workspace_id, connection, cx));
            }
        }
        for source in list(row, "sources").iter().filter_map(Value::as_str) {
            match source {
                "Executor" => {
                    let manage_url = self
                        .connectors
                        .as_ref()
                        .and_then(|connectors| connectors.get("executor"))
                        .map(|executor| text(executor, "manageUrl"))
                        .unwrap_or_default();
                    let manage = (!manage_url.is_empty()).then(|| {
                        settings_button(
                            p,
                            "connectors-app-executor-manage",
                            "Manage in Executor",
                            Some("modals/settings/external-link.svg"),
                            ButtonVariant::Outline,
                            false,
                            None,
                            move |page: &mut Self, _window, cx| page.open_url(&manage_url, cx),
                            cx,
                        )
                    });
                    rows.push(settings_list_item(
                        p,
                        Some(ListItemStatus::Success),
                        None,
                        explained(
                            p,
                            "connectors-app-executor",
                            "Executor",
                            "Its accounts are managed in Executor.",
                        ),
                        None,
                        manage,
                    ));
                }
                "gh" | "gws" => rows.push(settings_open_row(
                    p,
                    SharedString::from(format!("connectors-app-{source}")),
                    OpenRow {
                        title: source_name(source),
                        named: true,
                        about: Some(
                            "Agents here use this workspace's sign-in in their terminal.".into(),
                        ),
                        ..OpenRow::default()
                    },
                    |page: &mut Self, _window, cx| page.set_view(View::SignIns, cx),
                    cx,
                )),
                _ => {}
            }
        }
        rows.extend(self.pending_rows(p, workspace_id, &["servers", "composio-apps"], cx));
        settings_section(p, "How it's shared", None, None, rows)
    }

    /// The servers in agents' own settings that `matches` picks, each with Share with all agents
    /// where the hub can take it and doesn't have it yet. `by_agent` names the agent in the title.
    pub(super) fn own_copy_rows(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        matches: impl Fn(&Value) -> bool,
        by_agent: bool,
        offer_share: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let workspace_id = text(workspace, "workspaceId");
        let offline = !self.rpc_available(cx);
        let mut rows = Vec::new();
        for (index, found) in list(workspace, "found").into_iter().enumerate() {
            if !matches(&found) {
                continue;
            }
            let title = if by_agent {
                format!(
                    "{} · {}",
                    text(&found, "server"),
                    text(&found, "agentLabel")
                )
            } else {
                text(&found, "server")
            };
            // The Agent view names the agent's settings file once, above its rows, so a row there
            // names only a file of its own (a project's .mcp.json).
            let path = text(&found, "path");
            let settings_file = list(workspace, "agents")
                .into_iter()
                .find(|agent| text(agent, "id") == text(&found, "agentId"))
                .map(|agent| text(&agent, "settingsPath"));
            let mut line = if by_agent || settings_file.as_deref() != Some(path.as_str()) {
                format!("{} · {}", text(&found, "address"), path)
            } else {
                text(&found, "address")
            };
            if flag(&found, "secretsInline") {
                line.push_str(" · ");
                line.push_str(ghostex_i18n::tr("a key is written in this file"));
            }
            let share = found
                .get("moveToHub")
                .filter(|share| offer_share && share.is_object() && !flag(&found, "inHub"))
                .cloned()
                .map(|share| {
                    let busy = self.is_busy(
                        &workspace_id,
                        &format!("composio-connect-{}", text(&share, "app")),
                    );
                    let (target, service) = (workspace_id.clone(), text(&found, "serviceName"));
                    settings_button(
                        p,
                        SharedString::from(format!("connectors-{workspace_id}-share-own-{index}")),
                        if busy {
                            "Opening…"
                        } else {
                            "Share with all agents"
                        },
                        None,
                        ButtonVariant::Outline,
                        offline || busy,
                        None,
                        move |page: &mut Self, window, cx| {
                            page.share_own_copy(&target, &share, &service, window, cx)
                        },
                        cx,
                    )
                });
            rows.push(settings_list_item_wrapped_with_status(
                p,
                ListItemStatus::Neutral,
                crate::app::screenshot_mode::masked_string(title),
                detail(line),
                share,
            ));
        }
        rows
    }

    /// Share with all agents for a server found in an agent's own settings: the service's own
    /// server through the Connect dialog, else its Composio app. The agent keeps its copy.
    fn share_own_copy(
        &mut self,
        workspace: &str,
        share: &Value,
        service: &str,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if text(share, "source") == "server" {
            self.open_connect_dialog(workspace, Some(&text(share, "server")), window, cx);
            return;
        }
        if flag(share, "needsSignIn") {
            self.set_view(View::SignIns, cx);
            self.store.update(cx, |store, cx| {
                store.toast(
                    "error",
                    "Sign in to Composio first",
                    &ghostex_i18n::tr_args(
                        "Then share {service} from its page in Connectors.",
                        &[("service", &service)],
                    ),
                    cx,
                )
            });
            return;
        }
        self.composio_connect(workspace, &text(share, "app"), cx);
    }
}
