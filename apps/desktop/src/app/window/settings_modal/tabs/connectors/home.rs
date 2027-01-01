//! The home list of Settings › Connectors: Needs attention, then per workspace Shared with all
//! agents, Built into your agents, and Approvals and sign-ins (CDXC:Connectors 2026-12-21 in
//! view.rs).
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, settings_button, settings_list_item,
    settings_list_item_wrapped_with_status, settings_note_row, settings_section,
    settings_section_named,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::super::workspaces::shown_workspace_name;
use super::ConnectorsTab;
use super::data::{busy_key, flag, list, text};
use super::look::{
    agent_icon, agent_label, app_icon, audience, brings, cell, nav_row, some_names, through,
};
use super::view::View;
use super::widgets::{detail, note_row};
use gpui::{
    AnyElement, Context, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Window,
};
use serde_json::Value;
use std::time::Duration;

/// The map reads every agent's settings file and the Executor CLI's state.
const MAP_TIMEOUT: Duration = Duration::from_secs(30);

impl ConnectorsTab {
    /// Reads the map (`/api/readConnectorsMap`); a failure shows where the apps would be. The
    /// connectors this computer runs come along only while they are shown (when_used.rs): finding
    /// them reads every project's settings.
    pub(super) fn read_map(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            return;
        }
        let programs = self.starts_when_used(cx);
        self.programs_asked = programs;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/readConnectorsMap",
            serde_json::json!({ "programs": programs }),
            MAP_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    match result {
                        Ok(map) => {
                            page.map = Some(map);
                            page.programs_known = programs;
                            page.map_error = None;
                        }
                        Err(error) => page.map_error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// `/api/readConnectors`' part for one workspace.
    pub(super) fn connectors_workspace(&self, id: &str) -> Option<Value> {
        super::data::workspaces(self.connectors.as_ref())
            .into_iter()
            .find(|workspace| text(workspace, "workspaceId") == id)
    }

    /// `/api/readConnectorsMap`'s part for one workspace.
    pub(super) fn map_workspace(&self, id: &str) -> Option<Value> {
        super::data::workspaces(self.map.as_ref())
            .into_iter()
            .find(|workspace| text(workspace, "workspaceId") == id)
    }

    /// "<Workspace> · <title>" while Workspaces is on.
    /// `title`, an app's name or our own words in the app's language, after the workspace's name
    /// while there are several: for `settings_section_named`.
    pub(super) fn titled(&self, workspace: &Value, title: &str) -> String {
        let enabled = self
            .map
            .as_ref()
            .or(self.connectors.as_ref())
            .is_some_and(|value| flag(value, "workspacesEnabled"));
        if enabled {
            crate::app::screenshot_mode::masked_string(format!(
                "{} · {title}",
                shown_workspace_name(&text(workspace, "workspaceId"), &text(workspace, "name"))
            ))
        } else {
            title.to_string()
        }
    }

    /// The notes and waiting browser sign-ins of a workspace's `sections`.
    pub(super) fn pending_rows(
        &self,
        p: &SettingsPalette,
        workspace: &str,
        sections: &[&str],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for section in sections {
            if let Some(note) = self.notes.get(&busy_key(workspace, section)) {
                rows.push(note_row(p, note));
            }
            rows.extend(self.sign_in_panel(p, workspace, section, cx));
        }
        rows
    }

    pub(super) fn home_sections(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<(String, Div)> {
        let mut sections = Vec::new();
        if let Some(section) = self.needs_attention_section(p, cx) {
            sections.push(("needs-attention".to_string(), section));
        }
        let Some(map) = self.map.clone() else {
            let line = self
                .map_error
                .clone()
                .unwrap_or_else(|| "Reading your connectors…".to_string());
            // Sign-ins started from Connect app, Approvals and Sign-ins come from the connectors
            // read, which works without the map.
            let connectors = self.connectors.clone();
            let workspaces = super::data::workspaces(connectors.as_ref());
            let mut rows = vec![settings_note_row(
                p,
                crate::app::screenshot_mode::masked_string(line),
            )];
            for workspace in &workspaces {
                let id = text(workspace, "workspaceId");
                rows.extend(self.pending_rows(p, &id, &["servers", "composio-apps"], cx));
            }
            if let Some(section) = settings_section(p, "Shared with all agents", None, None, rows) {
                sections.push(("map".to_string(), section));
            }
            for workspace in &workspaces {
                let id = text(workspace, "workspaceId");
                if let Some(section) = self.approvals_section(p, workspace, cx) {
                    sections.push((format!("{id}-approvals"), section));
                }
            }
            return sections;
        };
        let workspaces = super::data::workspaces(Some(&map));
        let one_workspace = workspaces.len() == 1;
        for workspace in &workspaces {
            let id = text(workspace, "workspaceId");
            if let Some(section) = self.shared_section(p, workspace, !one_workspace, cx) {
                sections.push((format!("{id}-map"), section));
            }
            if let Some(section) = self.agents_section(p, workspace, &map, cx) {
                sections.push((format!("{id}-agents"), section));
            }
            if let Some(section) = self.approvals_section(p, workspace, cx) {
                sections.push((format!("{id}-approvals"), section));
            }
        }
        sections
    }

    fn needs_attention_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let offline = !self.rpc_available(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let connectors = self.connectors.clone()?;
        if let Some(main) = connectors
            .get("connectorsMain")
            .filter(|main| matches!(main["state"].as_str(), Some("paused" | "older")))
        {
            rows.push(settings_list_item_wrapped_with_status(
                p,
                ListItemStatus::Warning,
                "Connectors are paused",
                detail(ghostex_i18n::tr_sent(&text(main, "message"))),
                Some(settings_button(
                    p,
                    "connectors-attention-main",
                    "Open sign-ins",
                    None,
                    ButtonVariant::Outline,
                    false,
                    None,
                    |page: &mut Self, _window, cx| page.set_view(View::SignIns, cx),
                    cx,
                )),
            ));
        }
        for failure in list(&connectors, "codexMcpFailures") {
            rows.push(settings_list_item_wrapped_with_status(
                p,
                ListItemStatus::Warning,
                ghostex_i18n::tr_args(
                    "{name} didn't start in Codex",
                    &[("name", &text(&failure, "name"))],
                ),
                detail(ghostex_i18n::tr_args(
                    "{reason}. It's in Codex's own settings, so fix it there.",
                    &[(
                        "reason",
                        ghostex_i18n::tr_sent(&text(&failure, "reason")).trim_end_matches('.'),
                    )],
                )),
                None,
            ));
        }
        for workspace in super::data::workspaces(Some(&connectors)) {
            let id = text(&workspace, "workspaceId");
            let prefix = |title: String| self.titled(&workspace, &title);
            for connection in workspace
                .get("servers")
                .map(|servers| list(servers, "connections"))
                .unwrap_or_default()
                .into_iter()
                .filter(|connection| !flag(connection, "signedIn"))
            {
                let connection_id = text(&connection, "id");
                let busy = self.is_busy(&id, &format!("server-sign-in-{connection_id}"));
                let removing = self.is_busy(&id, &format!("server-remove-{connection_id}"));
                let (target, reference) = (id.clone(), connection_id.clone());
                let sign_in = settings_button(
                    p,
                    SharedString::from(format!("connectors-attention-{id}-server-{connection_id}")),
                    if busy { "Opening…" } else { "Sign in again" },
                    None,
                    ButtonVariant::Primary,
                    offline || busy,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.server_sign_in(&target, &reference, cx)
                    },
                    cx,
                );
                // A connection that never finished signing in has no app page (it reaches no
                // agent yet), so it is removed from here.
                let (target, reference) = (id.clone(), connection_id.clone());
                let remove = settings_button(
                    p,
                    SharedString::from(format!(
                        "connectors-attention-{id}-server-remove-{connection_id}"
                    )),
                    if removing { "Removing…" } else { "Remove" },
                    None,
                    ButtonVariant::Outline,
                    offline || removing,
                    None,
                    move |page: &mut Self, _window, cx| page.server_remove(&target, &reference, cx),
                    cx,
                );
                rows.push(settings_list_item_wrapped_with_status(
                    p,
                    ListItemStatus::Warning,
                    prefix(ghostex_i18n::tr_args(
                        "{name} needs a new sign-in",
                        &[("name", &text(&connection, "name"))],
                    )),
                    detail("Agents can't use it until you sign in again."),
                    Some(
                        gpui_component::h_flex()
                            .gap(gpui::px(8.0))
                            .child(remove)
                            .child(sign_in)
                            .into_any_element(),
                    ),
                ));
            }
            if workspace
                .get("composio")
                .is_some_and(|composio| flag(composio, "unreadable"))
            {
                let busy = self.is_busy(&id, "composio-sign-in");
                let target = id.clone();
                rows.push(settings_list_item_wrapped_with_status(
                    p,
                    ListItemStatus::Warning,
                    prefix("Composio needs a new sign-in".to_string()),
                    detail("Agents can't use your Composio apps until you sign in again."),
                    Some(settings_button(
                        p,
                        SharedString::from(format!("connectors-attention-{id}-composio")),
                        if busy { "Opening…" } else { "Sign in again" },
                        None,
                        ButtonVariant::Primary,
                        offline || busy,
                        None,
                        move |page: &mut Self, _window, cx| page.composio_sign_in(&target, cx),
                        cx,
                    )),
                ));
                rows.extend(self.pending_rows(p, &id, &["composio"], cx));
            }
        }
        let count = rows.len();
        settings_section(
            p,
            if count > 1 {
                ghostex_i18n::tr_args(
                    "Needs attention · {count}",
                    &[("count", &count.to_string())],
                )
            } else {
                "Needs attention".to_string()
            },
            None,
            None,
            rows,
        )
    }

    /// The apps the workspace's hub shares, each opening its own view.
    fn shared_section(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        connect_here: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let id = text(workspace, "workspaceId");
        let agents = list(workspace, "agents");
        let mut rows: Vec<AnyElement> = Vec::new();
        for row in list(workspace, "rows")
            .iter()
            .filter(|row| flag(row, "inHub"))
        {
            let service = text(row, "service");
            let (target, pick) = (id.clone(), service.clone());
            rows.push(nav_row(
                p,
                SharedString::from(format!("connectors-app-{id}-{service}")),
                Some(app_icon(&service, 18.0, p)),
                text(row, "name"),
                Some(through(row)),
                Some(audience(row, &agents)),
                move |page, _window, cx| {
                    page.set_view(
                        View::App {
                            workspace: target.clone(),
                            service: pick.clone(),
                        },
                        cx,
                    )
                },
                cx,
            ));
        }
        if rows.is_empty() {
            rows.push(settings_note_row(
                p,
                "Nothing shared yet. Choose Connect app to add one.",
            ));
        }
        rows.extend(self.pending_rows(p, &id, &["servers", "composio-apps"], cx));
        let connect = connect_here.then(|| self.connect_button(p, &id, cx));
        let count = list(workspace, "rows")
            .iter()
            .filter(|row| flag(row, "inHub"))
            .count();
        settings_section_named(
            p,
            self.titled(
                workspace,
                &if count > 0 {
                    ghostex_i18n::tr_args(
                        "Shared with all agents · {count}",
                        &[("count", &count.to_string())],
                    )
                } else {
                    ghostex_i18n::tr("Shared with all agents").to_string()
                },
            ),
            None,
            connect,
            rows,
        )
    }

    /// Connect app for `workspace`.
    pub(super) fn connect_button(
        &mut self,
        p: &SettingsPalette,
        workspace: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = workspace.to_string();
        settings_button(
            p,
            SharedString::from(format!("connectors-connect-{workspace}")),
            "Connect app",
            Some("modals/settings/plus.svg"),
            ButtonVariant::Primary,
            !self.rpc_available(cx) || self.catalog().is_empty(),
            None,
            move |page: &mut Self, window: &mut Window, cx| {
                page.open_connect_dialog(&target, None, window, cx)
            },
            cx,
        )
    }

    /// One row per agent account that brings apps of its own: its claude.ai connectors and the
    /// servers in its own settings.
    fn agents_section(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        map: &Value,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let id = text(workspace, "workspaceId");
        let rows_of_map = list(workspace, "rows");
        let found = list(workspace, "found");
        let mut rows: Vec<AnyElement> = Vec::new();
        for agent in list(workspace, "agents") {
            let agent_id = text(&agent, "id");
            let mut names: Vec<String> = rows_of_map
                .iter()
                .filter(|row| brings(cell(row, &agent)))
                .map(|row| text(row, "name"))
                .collect();
            for server in found.iter().filter(|f| text(f, "agentId") == agent_id) {
                let name = text(server, "serviceName");
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            if names.is_empty() {
                continue;
            }
            let (target, pick) = (id.clone(), agent_id.clone());
            rows.push(nav_row(
                p,
                SharedString::from(format!("connectors-agent-{id}-{agent_id}")),
                Some(agent_icon(&text(&agent, "agent"), 18.0, p)),
                agent_label(&agent),
                Some(some_names(&names, 4)),
                Some(names.len().to_string()),
                move |page, _window, cx| {
                    page.set_view(
                        View::Agent {
                            workspace: target.clone(),
                            agent: pick.clone(),
                        },
                        cx,
                    )
                },
                cx,
            ));
        }
        if map.get("signInsReadable").and_then(Value::as_bool) == Some(false) {
            rows.push(settings_note_row(
                p,
                "Claude accounts are hidden because Ghostex cannot read agent sign-ins.",
            ));
        }
        settings_section_named(
            p,
            self.titled(workspace, ghostex_i18n::tr("Built into your agents")),
            Some("Connectors and servers an agent has in its own settings. They keep working next to the shared ones.".into()),
            None,
            rows,
        )
    }

    /// The workspace's rule for calls that change something, the apps and tools allowed on
    /// their own, and the sign-ins behind the shared apps.
    fn approvals_section(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let id = text(workspace, "workspaceId");
        let read = self.connectors_workspace(&id)?;
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(rules) = read.get("rules") {
            rows.push(self.default_rule_row(p, &id, rules, "When an agent changes something", cx));
            rows.push(nav_row(
                p,
                SharedString::from(format!("connectors-{id}-open-rules")),
                None,
                ghostex_i18n::tr("Allowed apps and tools"),
                Some(super::rules::apps_summary(rules)),
                None,
                |page, _window, cx| page.set_view(View::Rules, cx),
                cx,
            ));
        }
        rows.push(nav_row(
            p,
            SharedString::from(format!("connectors-{id}-open-sign-ins")),
            None,
            ghostex_i18n::tr("Sign-ins"),
            Some(self.sign_ins_summary(&read)),
            None,
            |page, _window, cx| page.set_view(View::SignIns, cx),
            cx,
        ));
        settings_section_named(
            p,
            self.titled(workspace, ghostex_i18n::tr("Approvals and sign-ins")),
            None,
            None,
            rows,
        )
    }

    /// "Composio signed in · Executor on this computer · GitHub CLI not signed in".
    fn sign_ins_summary(&self, workspace: &Value) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if let Some(composio) = workspace.get("composio") {
            parts.push(if flag(composio, "signedIn") {
                "Composio signed in"
            } else if flag(composio, "unreadable") {
                "Composio needs a new sign-in"
            } else {
                "Composio not signed in"
            });
        }
        if let Some(executor) = self
            .connectors
            .as_ref()
            .and_then(|connectors| connectors.get("executor"))
            .filter(|executor| executor.is_object())
        {
            parts.push(if flag(executor, "signedIn") {
                "Executor signed in"
            } else if flag(executor, "local") {
                "Executor on this computer"
            } else if flag(executor, "installed") {
                "Executor not signed in"
            } else {
                "Executor not installed"
            });
        }
        if let Some(cli) = workspace.get("cli") {
            for (tool, signed_in, signed_out) in [
                ("gh", "GitHub CLI signed in", "GitHub CLI not signed in"),
                (
                    "gws",
                    "Google Workspace CLI signed in",
                    "Google Workspace CLI not signed in",
                ),
            ] {
                let Some(state) = cli.get(tool) else {
                    continue;
                };
                if state.get("installed").and_then(Value::as_bool) == Some(false) {
                    continue;
                }
                parts.push(if flag(state, "signedIn") {
                    signed_in
                } else {
                    signed_out
                });
            }
        }
        // Each is a text of its own; the joined line is none.
        let parts: Vec<&str> = parts.into_iter().map(ghostex_i18n::tr).collect();
        parts.join(" · ")
    }
}
