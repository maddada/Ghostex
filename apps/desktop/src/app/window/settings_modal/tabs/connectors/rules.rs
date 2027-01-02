//! A workspace's rules for agent calls that would send, post, create, change or delete
//! something: one for every such call (Ask, Allow, Never), then app by app what was allowed: the
//! whole app, or single tools.
//!
//! CDXC:Connectors 2026-12-26 DECISION:
//! User (Q3017): "Always allow everything in this app" can be taken back in Settings > Connectors, where the list of allowed tools per app must be easy to see and change; they could not find where that setting was. So Approvals and sign-ins always has the row "Allowed apps and tools" (it was "Rules for single tools", shown only once a tool had a rule), the list is grouped by app, and an app's own page shows its part.
//! SEE-ALSO: server/src/connectors/agent/whole_app.rs, phone ConnectorsPage.tsx.
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    ButtonVariant, explained, settings_button, settings_icon_button, settings_list_item,
    settings_note_row, settings_section, settings_section_named, settings_section_named_standing,
    settings_segmented, switch_control, toggle_from_row,
};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{flag, list, text};
use super::widgets::detail;
use gpui::{
    AnyElement, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, px,
};
use gpui_component::h_flex;
use serde_json::Value;

pub(super) fn rule_options() -> Vec<SettingOption> {
    [("ask", "Ask"), ("allow", "Allow"), ("never", "Never")]
        .into_iter()
        .map(|(value, label)| SettingOption {
            label: label.to_string(),
            value: value.to_string(),
        })
        .collect()
}

pub(super) fn explain(rule: &str) -> &'static str {
    match rule {
        "allow" => "Runs without asking.",
        "never" => "Never runs, so agents here can only read.",
        _ => "Ghostex asks on a card in the agent's chat first.",
    }
}

/// What a card's Always allow does, for a list with nothing in it.
const NOTHING_YET: &str = "Nothing yet. When a card asks in a chat, Always allow adds it here.";

/// "2 tools allowed", "Everything, and 1 tool with its own rule": what a workspace set for an app.
fn summary(app: &Value) -> String {
    let count = list(app, "tools").len();
    match (flag(app, "everything"), count) {
        (true, 0) => ghostex_i18n::tr("everything").to_string(),
        (true, 1) => ghostex_i18n::tr("everything, and 1 tool with its own rule").to_string(),
        (true, _) => ghostex_i18n::tr_args(
            "everything, and {count} tools with their own rules",
            &[("count", &count.to_string())],
        ),
        (false, 1) => ghostex_i18n::tr("1 tool").to_string(),
        _ => ghostex_i18n::tr_args("{count} tools", &[("count", &count.to_string())]),
    }
}

/// The apps with something allowed or refused, for the row that opens them.
pub(super) fn apps_summary(rules: &Value) -> String {
    let names: Vec<String> = list(rules, "apps")
        .iter()
        .map(|app| format!("{} ({})", text(app, "name"), summary(app)))
        .collect();
    if names.is_empty() {
        return NOTHING_YET.to_string();
    }
    super::look::some_names(&names, 3)
}

/// Whether the rules' `app` is the one the Connectors list calls `service`.
fn is_service(workspace: &Value, app: &Value, service: &str) -> bool {
    let key = text(app, "key");
    if let Some(id) = key.strip_prefix("mcp:") {
        return workspace
            .get("servers")
            .map(|servers| list(servers, "connections"))
            .unwrap_or_default()
            .iter()
            .any(|connection| {
                text(connection, "id") == id && text(connection, "service") == service
            });
    }
    let prefix = text(app, "prefix").to_lowercase();
    prefix == format!("executor:{service}.") || prefix == format!("composio:{service}_")
}

impl ConnectorsTab {
    /// What every call that changes something does.
    pub(super) fn default_rule_row(
        &mut self,
        p: &SettingsPalette,
        workspace: &str,
        rules: &Value,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let default = Some(text(rules, "default"))
            .filter(|rule| !rule.is_empty())
            .unwrap_or_else(|| "ask".to_string());
        let target = workspace.to_string();
        settings_list_item(
            p,
            None,
            None,
            explained(
                p,
                format!("connectors-{workspace}-rule-all"),
                label,
                explain(&default),
            ),
            None,
            Some(settings_segmented(
                p,
                &format!("connectors-{workspace}-rule-all"),
                &rule_options(),
                Some(default.as_str()),
                move |page: &mut Self, value, _window, cx| page.set_rule(&target, None, &value, cx),
                cx,
            )),
        )
    }

    /// The rules page: the workspace's rule, then a section for each app with its own.
    pub(super) fn rules_sections(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        cx: &mut Context<Self>,
    ) -> Vec<(String, Div)> {
        let Some(rules) = workspace.get("rules") else {
            return Vec::new();
        };
        let id = text(workspace, "workspaceId");
        let mut sections = Vec::new();
        let apps = list(rules, "apps");
        let label = if apps.is_empty() {
            "Every app and tool"
        } else {
            "Every app and tool not listed below"
        };
        let mut rows = vec![self.default_rule_row(p, &id, rules, label, cx)];
        if apps.is_empty() {
            rows.push(settings_note_row(p, NOTHING_YET));
        }
        if let Some(section) = settings_section_named(
            p,
            self.titled(workspace, ghostex_i18n::tr("When agents change something")),
            Some("Calls that only read never ask.".into()),
            None,
            rows,
        ) {
            sections.push((format!("{id}-rules"), section));
        }
        for app in &apps {
            let title = self.titled(workspace, &text(app, "name"));
            if let Some(section) = self.app_rules_section(p, &id, app, title, cx) {
                sections.push((format!("{id}-rules-{}", text(app, "key")), section));
            }
        }
        sections
    }

    /// The same for one app, on its own page.
    pub(super) fn service_rules_sections(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        service: &str,
        cx: &mut Context<Self>,
    ) -> Vec<(String, Div)> {
        let Some(rules) = workspace.get("rules") else {
            return Vec::new();
        };
        let id = text(workspace, "workspaceId");
        let title = "Allowed without asking";
        let sections: Vec<(String, Div)> = list(rules, "apps")
            .iter()
            .filter(|app| is_service(workspace, app, service))
            .filter_map(|app| {
                let section =
                    self.app_rules_section(p, &id, app, ghostex_i18n::tr(title).to_string(), cx)?;
                Some((format!("app-rules-{}", text(app, "key")), section))
            })
            .collect();
        if !sections.is_empty() {
            return sections;
        }
        settings_section(
            p,
            title,
            None,
            None,
            vec![settings_note_row(p, NOTHING_YET)],
        )
        .map(|section| ("app-rules".to_string(), section))
        .into_iter()
        .collect()
    }

    /// One app's rules: everything in it, its tools with a rule of their own, and Take back.
    fn app_rules_section(
        &mut self,
        p: &SettingsPalette,
        workspace: &str,
        app: &Value,
        title: String,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (key, name) = (text(app, "key"), text(app, "name"));
        let everything = flag(app, "everything");
        let tools = list(app, "tools");
        let offline = !self.rpc_available(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        if flag(app, "canAllow") {
            let label = "Always allow everything in this app";
            let (target, app_key) = (workspace.to_string(), key.clone());
            let control = switch_control(
                p,
                SharedString::from(format!("connectors-{workspace}-app-{key}")),
                format!("{label}: {name}"),
                everything,
                offline,
                None,
                move |page: &mut Self, on, _window, cx| {
                    page.set_app_rule(&target, &app_key, on, false, cx)
                },
                cx,
            );
            let (control, toggle) = control.into_row_parts();
            let row = settings_list_item(
                p,
                None,
                None,
                explained(
                    p,
                    format!("connectors-{workspace}-app-{key}"),
                    label,
                    "Still asks before it deletes, shares, sends, posts or spends money.",
                ),
                None,
                Some(control),
            );
            rows.push(toggle_from_row(
                p,
                SharedString::from(format!("connectors-{workspace}-app-row-{key}")),
                row,
                toggle,
            ));
        }
        for tool in &tools {
            rows.push(self.tool_rule_row(p, workspace, tool, cx));
        }
        let allowed = everything || tools.iter().any(|tool| text(tool, "rule") == "allow");
        let take_back = allowed.then(|| {
            let (target, app_key) = (workspace.to_string(), key.clone());
            settings_button(
                p,
                SharedString::from(format!("connectors-{workspace}-take-back-{key}")),
                "Ask for all again",
                None,
                ButtonVariant::Outline,
                offline,
                None,
                move |page: &mut Self, _window, cx| {
                    page.set_app_rule(&target, &app_key, false, true, cx)
                },
                cx,
            )
        });
        settings_section_named_standing(
            p,
            title,
            ghostex_i18n::tr_args("Through {source}", &[("source", &text(app, "through"))]),
            take_back,
            rows,
        )
    }

    fn tool_rule_row(
        &mut self,
        p: &SettingsPalette,
        workspace: &str,
        tool: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (key, rule) = (text(tool, "key"), text(tool, "rule"));
        let (set_workspace, set_key) = (workspace.to_string(), key.clone());
        let (reset_workspace, reset_key) = (workspace.to_string(), key.clone());
        let controls = h_flex()
            .items_center()
            .gap(px(8.0))
            .child(settings_segmented(
                p,
                &format!("connectors-{workspace}-rule-{key}"),
                &rule_options(),
                Some(rule.as_str()),
                move |page: &mut Self, value, _window, cx| {
                    page.set_rule(&set_workspace, Some(&set_key), &value, cx)
                },
                cx,
            ))
            .child(settings_icon_button(
                p,
                SharedString::from(format!("connectors-{workspace}-rule-reset-{key}")),
                "modals/settings/trash.svg",
                16.0,
                32.0,
                ButtonVariant::Ghost,
                Some("Remove this tool's own rule".into()),
                !self.rpc_available(cx),
                move |page: &mut Self, _window, cx| {
                    page.set_rule(&reset_workspace, Some(&reset_key), "default", cx)
                },
                cx,
            ))
            .into_any_element();
        settings_list_item(p, None, None, text(tool, "name"), None, Some(controls))
    }
}
