//! Compact views of the computer's existing access map. A view selection never changes a grant.
//! SEE-ALSO: server/src/connectors/map/build.rs, phone ConnectorsPage.tsx.
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    ButtonVariant, settings_button, settings_icon, settings_list_item_wrapped, settings_note_row,
    settings_select,
};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{flag, list, text};
use super::page_tabs::PageTab;
use super::widgets::detail;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

fn label(agent: &Value) -> String {
    let name = text(agent, "label");
    if flag(agent, "savedLogin") {
        format!("Claude · {name}")
    } else {
        name
    }
}

fn cell<'a>(row: &'a Value, agent: &Value) -> &'a Value {
    &row["cells"][text(agent, "id").as_str()]
}

fn has(cell: &Value, way: &str) -> bool {
    cell["ways"]
        .as_array()
        .is_some_and(|ways| ways.iter().any(|w| w == way))
}

fn reaches(cell: &Value) -> bool {
    cell["ways"].as_array().is_some_and(|ways| !ways.is_empty())
}

fn route(row: &Value, agent: &Value) -> String {
    let c = cell(row, agent);
    if flag(c, "twoWays") {
        return "Loads twice".into();
    }
    if has(c, "claudeAi") {
        return "Through Claude".into();
    }
    if has(c, "own") {
        return "Agent settings".into();
    }
    if has(c, "hub") {
        return if native_only(row, agent) {
            "Native chats only"
        } else {
            "Shared"
        }
        .into();
    }
    "No access".into()
}

fn native_only(row: &Value, agent: &Value) -> bool {
    text(agent, "hubIn") == "native"
        && !list(row, "sources").iter().any(|s| s == "gh" || s == "gws")
}

fn app_icon(service: &str, p: &SettingsPalette) -> AnyElement {
    let id = match service {
        "discordbot" => "discord",
        "gmail" | "googlecalendar" | "googledrive" | "discord" | "github" | "linear" | "notion"
        | "slack" | "supabase" | "stripe" | "sentry" | "atlassian" | "figma" | "vercel" => service,
        _ => {
            return settings_icon("modals/settings/plug-connected.svg", 17., p.muted)
                .into_any_element();
        }
    };
    gpui::svg()
        .path(format!("chat-tool-apps/{id}.svg"))
        .size(px(17.))
        .text_color(hsla(p.foreground))
        .into_any_element()
}

fn access_lines(row: &Value, agents: &[Value]) -> Vec<String> {
    let mut lines = Vec::new();
    let names = |test: &dyn Fn(&Value, &Value) -> bool| {
        agents
            .iter()
            .filter(|a| test(a, cell(row, a)))
            .map(label)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut add = |heading: &str, values: String| {
        if !values.is_empty() {
            lines.push(format!("{heading}: {values}"))
        }
    };
    let sources = list(row, "sources")
        .iter()
        .filter_map(Value::as_str)
        .map(|name| match name {
            "gh" => "GitHub CLI",
            "gws" => "Google Workspace CLI",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(", ");
    add(
        &format!("Shared through {sources}"),
        names(&|a, c| has(c, "hub") && !native_only(row, a)),
    );
    add(
        &format!("Shared through {sources} · Native chats only"),
        names(&|a, c| has(c, "hub") && native_only(row, a)),
    );
    add("Connected in Claude", names(&|_, c| has(c, "claudeAi")));
    add("Agent settings", names(&|_, c| has(c, "own")));
    add("No access", names(&|_, c| !reaches(c)));
    if agents.iter().any(|a| flag(cell(row, a), "leftOut")) {
        lines.push(
            "Claude uses its own connection for these logins. Ghostex skips the shared copy."
                .into(),
        );
    }
    let twice = names(&|_, c| flag(c, "twoWays"));
    if !twice.is_empty() {
        lines.push(format!(
            "Loads twice for {twice}. Check both connections before removing one."
        ));
    }
    lines
}

impl ConnectorsTab {
    pub(super) fn app_rows(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = text(workspace, "workspaceId");
        let target = id.clone();
        let agents = list(workspace, "agents");
        let mut rows = Vec::new();
        let mut controls = h_flex()
            .w_full()
            .flex_wrap()
            .gap(px(8.))
            .px(px(16.))
            .py(px(10.))
            .items_center();
        let comparing = self.compare.as_ref() == Some(&id);
        let by_account = self.page_tab == PageTab::Accounts;
        let selected = if by_account && !comparing {
            let current = agents
                .iter()
                .find(|a| self.account_by_workspace.get(&id) == Some(&text(a, "id")))
                .or(agents.first());
            if let Some(agent) = current {
                let options = agents
                    .iter()
                    .map(|a| SettingOption {
                        label: label(a),
                        value: text(a, "id"),
                    })
                    .collect::<Vec<_>>();
                let key = id.clone();
                controls = controls.child(settings_select(
                    self,
                    p,
                    format!("connectors-account-{id}"),
                    &options,
                    &text(agent, "id"),
                    None,
                    false,
                    None,
                    move |page: &mut Self, value, _, cx| {
                        page.account_by_workspace.insert(key.clone(), value);
                        page.expanded_app = None;
                        cx.notify();
                    },
                    window,
                    cx,
                ));
            }
            current
        } else {
            None
        };
        controls = controls.child(settings_button(
            p,
            format!("connectors-add-{id}"),
            "Add app",
            Some("modals/settings/plus.svg"),
            ButtonVariant::Outline,
            !self.rpc_available(cx) || self.catalog().is_empty(),
            None,
            move |page: &mut Self, window, cx| page.open_connect_dialog(&target, None, window, cx),
            cx,
        ));
        if !by_account && !agents.is_empty() && !list(workspace, "rows").is_empty() {
            let scope = id.clone();
            controls = controls.child(settings_button(
                p,
                format!("connectors-compare-{id}"),
                if comparing {
                    "Back to list"
                } else {
                    "Compare all"
                },
                None,
                ButtonVariant::Ghost,
                false,
                None,
                move |page: &mut Self, _, cx| {
                    page.compare = (!comparing).then(|| scope.clone());
                    page.expanded_app = None;
                    cx.notify();
                },
                cx,
            ));
        }
        rows.push(controls.into_any_element());
        if comparing {
            return rows;
        }
        let apps = list(workspace, "rows");
        if apps.is_empty() {
            rows.push(settings_note_row(
                p,
                "No apps yet. Choose Add app to see how to connect one.",
            ));
            return rows;
        }
        let headings = if selected.is_some() {
            ["Available", "No access"]
        } else {
            ["All accounts", "Specific accounts"]
        };
        for (group, heading) in headings.into_iter().enumerate() {
            let mut first = true;
            for row in &apps {
                let enabled = agents
                    .iter()
                    .filter(|a| reaches(cell(row, a)))
                    .collect::<Vec<_>>();
                let all = !agents.is_empty() && enabled.len() == agents.len();
                let available = selected.map_or(all, |a| reaches(cell(row, a)));
                if available != (group == 0) {
                    continue;
                }
                if first {
                    let name = if selected.is_none() && all && agents.len() > 1 {
                        format!("All {} accounts", agents.len())
                    } else if agents.is_empty() {
                        "Apps".to_string()
                    } else {
                        heading.to_string()
                    };
                    rows.push(
                        div()
                            .w_full()
                            .px(px(18.))
                            .py(px(7.))
                            .text_color(hsla(p.muted))
                            .text_size(px(13.))
                            .child(name)
                            .into_any_element(),
                    );
                    first = false;
                }
                let summary = if let Some(a) = selected {
                    route(row, a)
                } else if flag(row, "twoWays") {
                    "Loads twice".into()
                } else if all {
                    String::new()
                } else if enabled.len() == 1 {
                    label(enabled[0])
                } else if enabled.is_empty() {
                    "No accounts shown".into()
                } else {
                    format!("{} of {}", enabled.len(), agents.len())
                };
                let service = text(row, "service");
                let key = (id.clone(), service.clone());
                let open = self.expanded_app.as_ref() == Some(&key);
                let hover = hsla(p.raised_hover);
                let toggle = h_flex()
                    .id(SharedString::from(format!("connectors-app-{id}-{service}")))
                    .w_full()
                    .min_h(px(if by_account { 38. } else { 48. }))
                    .gap(px(12.))
                    .px(px(18.))
                    .py(px(8.))
                    .items_center()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{} {}", text(row, "name"), summary))
                    .aria_expanded(open)
                    .on_press(cx, move |page: &mut Self, _, cx| {
                        page.expanded_app = (!open).then(|| key.clone());
                        cx.notify();
                    })
                    .child(app_icon(&service, p))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(14.))
                            .text_color(hsla(p.foreground))
                            .child(crate::app::screenshot_mode::masked_string(text(
                                row, "name",
                            ))),
                    )
                    .child(
                        div()
                            .max_w(gpui::relative(0.45))
                            .text_size(px(13.))
                            .text_color(hsla(if flag(row, "twoWays") {
                                p.foreground
                            } else {
                                p.muted
                            }))
                            .child(crate::app::screenshot_mode::masked_string(summary)),
                    )
                    .child(settings_icon(
                        if open {
                            "modals/settings/chevron-down.svg"
                        } else {
                            "modals/settings/chevron-right.svg"
                        },
                        16.,
                        p.muted,
                    ));
                rows.push(toggle.into_any_element());
                if open {
                    let lines = access_lines(row, &agents);
                    let mut info = v_flex()
                        .w_full()
                        .gap(px(6.))
                        .px(px(18.))
                        .py(px(12.))
                        .text_size(px(13.))
                        .line_height(px(19.))
                        .text_color(hsla(p.muted));
                    if all && !flag(row, "twoWays") {
                        info = info.child(
                            div()
                                .text_color(hsla(p.foreground))
                                .child("Already connected for all listed accounts."),
                        );
                    }
                    rows.push(
                        info.children(
                            lines.into_iter().map(|s| {
                                div().child(crate::app::screenshot_mode::masked_string(s))
                            }),
                        )
                        .into_any_element(),
                    );
                    let found = self.found_rows(p, workspace, &service, cx);
                    let can_move = list(workspace, "found")
                        .iter()
                        .any(|f| text(f, "service") == service && f["moveToHub"].is_object());
                    if !flag(row, "inHub")
                        && let Some(app) = self
                            .catalog()
                            .iter()
                            .find(|s| text(s, "id") == service)
                            .cloned()
                    {
                        let key = id.clone();
                        let pick = service.clone();
                        let connect = (!can_move).then(|| {
                            settings_button(
                                p,
                                format!("connectors-share-{id}-{service}"),
                                "Connect for workspace",
                                None,
                                ButtonVariant::Outline,
                                !self.rpc_available(cx),
                                None,
                                move |page: &mut Self, window, cx| {
                                    page.open_connect_dialog(&key, Some(&pick), window, cx)
                                },
                                cx,
                            )
                        });
                        rows.push(settings_list_item_wrapped(
                            p,
                            "For the whole workspace",
                            detail(text(&app, "why")),
                            connect,
                        ));
                    }
                    rows.extend(found);
                    rows.extend(self.claude_option(p, workspace, row, cx));
                }
            }
        }
        rows
    }
}
