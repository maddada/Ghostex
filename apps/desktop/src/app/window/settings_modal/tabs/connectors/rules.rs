//! A workspace's rules for agent calls that would send, post, create, change or delete
//! something: one for every such call (Ask, Allow, Never) and the tools with their own rule.
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    ButtonVariant, settings_icon_button, settings_list_item, settings_section, settings_segmented,
};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::text;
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

/// What a rule for a whole app names (`executor:doop.*`, `composio:GMAIL_*`, `mcp:<id>.*`).
fn whole_app(tool: &str) -> Option<&str> {
    tool.strip_suffix(".*").or_else(|| tool.strip_suffix("_*"))
}

/// `composio:GMAIL_SEND_EMAIL` as (`GMAIL_SEND_EMAIL`, `Composio`); a server connection's
/// `mcp:<id>.<tool>` as the tool and the connection's name.
fn tool_label(workspace: &Value, key: &str) -> (String, String) {
    match key.split_once(':') {
        Some((provider @ ("composio" | "executor"), tool)) if whole_app(tool).is_some() => {
            let app = whole_app(tool).unwrap_or_default();
            let provider = if provider == "composio" {
                "Composio"
            } else {
                "Executor"
            };
            (format!("Everything in {app}"), provider.to_string())
        }
        Some(("composio", tool)) => (tool.to_string(), "Composio".to_string()),
        Some(("executor", tool)) => (tool.to_string(), "Executor".to_string()),
        Some(("mcp", rest)) => {
            let (id, tool) = rest.split_once('.').unwrap_or((rest, ""));
            let name = workspace
                .get("servers")
                .map(|servers| super::data::list(servers, "connections"))
                .unwrap_or_default()
                .iter()
                .find(|connection| text(connection, "id") == id)
                .map(|connection| text(connection, "name"))
                .unwrap_or_else(|| "A removed connection".to_string());
            if tool == "*" {
                // As the card's button names it (`Lasting::of` in server connectors/agent/calls.rs).
                let name = match name.split_once(" · ") {
                    Some((host, given)) if host.contains('.') => given.to_string(),
                    _ => name,
                };
                return (format!("Everything in {name}"), "MCP server".to_string());
            }
            (tool.to_string(), name)
        }
        _ => (key.to_string(), String::new()),
    }
}

impl ConnectorsTab {
    pub(super) fn rules_section(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        title: String,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let rules = workspace.get("rules")?;
        let id = text(workspace, "workspaceId");
        let options = rule_options();
        let default = Some(text(rules, "default"))
            .filter(|rule| !rule.is_empty())
            .unwrap_or_else(|| "ask".to_string());
        let target = id.clone();
        let mut rows: Vec<AnyElement> = vec![settings_list_item(
            p,
            None,
            None,
            "Every call that changes something",
            Some(detail(explain(&default))),
            Some(settings_segmented(
                p,
                &format!("connectors-{id}-rule-all"),
                &options,
                Some(default.as_str()),
                move |page: &mut Self, value, _window, cx| page.set_rule(&target, None, &value, cx),
                cx,
            )),
        )];
        let tools: Vec<(String, String)> = rules
            .get("tools")
            .and_then(Value::as_object)
            .map(|tools| {
                tools
                    .iter()
                    .map(|(key, rule)| (key.clone(), rule.as_str().unwrap_or("ask").to_string()))
                    .collect()
            })
            .unwrap_or_default();
        for (key, rule) in tools {
            let (name, provider) = tool_label(workspace, &key);
            let (set_workspace, set_key) = (id.clone(), key.clone());
            let (reset_workspace, reset_key) = (id.clone(), key.clone());
            let controls = h_flex()
                .items_center()
                .gap(px(8.0))
                .child(settings_segmented(
                    p,
                    &format!("connectors-{id}-rule-{key}"),
                    &options,
                    Some(rule.as_str()),
                    move |page: &mut Self, value, _window, cx| {
                        page.set_rule(&set_workspace, Some(&set_key), &value, cx)
                    },
                    cx,
                ))
                .child(settings_icon_button(
                    p,
                    SharedString::from(format!("connectors-{id}-rule-reset-{key}")),
                    "modals/settings/trash.svg",
                    16.0,
                    32.0,
                    ButtonVariant::Ghost,
                    Some("Follow the workspace's rule again".into()),
                    !self.rpc_available(cx),
                    move |page: &mut Self, _window, cx| {
                        page.set_rule(&reset_workspace, Some(&reset_key), "default", cx)
                    },
                    cx,
                ))
                .into_any_element();
            rows.push(settings_list_item(
                p,
                None,
                None,
                name,
                (!provider.is_empty()).then(|| detail(format!("{provider} · {}", explain(&rule)))),
                Some(controls),
            ));
        }
        settings_section(
            p,
            title,
            Some(
                "Reads run on their own; every Executor call, and every server tool not marked as only reading, follows these rules. Always allow on a card adds that tool here, or the whole app; tools named for deleting, publishing, exporting or uploading still ask.".into(),
            ),
            None,
            rows,
        )
    }
}
