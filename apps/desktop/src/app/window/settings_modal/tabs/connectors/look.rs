//! What the Connectors views share: how an agent and an app are named and drawn, how an agent
//! reaches an app (from `/api/readConnectorsMap`'s cells), and the row that opens another view.
//! SEE-ALSO: server/src/connectors/map/build.rs (the map), phone ConnectorsPage.tsx (the same words).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{ROW_MIN_HEIGHT, ROW_PADDING_X, ROW_PADDING_Y, settings_icon};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{flag, list, text};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

/// An agent column's name: "Claude · <login>" for a saved Claude login.
pub(super) fn agent_label(agent: &Value) -> String {
    let name = text(agent, "label");
    if flag(agent, "savedLogin") {
        format!("Claude · {name}")
    } else {
        name
    }
}

pub(super) fn cell<'a>(row: &'a Value, agent: &Value) -> &'a Value {
    &row["cells"][text(agent, "id").as_str()]
}

/// Whether the agent brings the app itself: claude.ai's connector, or its own Slack sign-in
/// (claude_slack.rs).
pub(super) fn brings(cell: &Value) -> bool {
    has_way(cell, "claudeAi") || has_way(cell, "signedIn")
}

pub(super) fn has_way(cell: &Value, way: &str) -> bool {
    cell["ways"]
        .as_array()
        .is_some_and(|ways| ways.iter().any(|w| w == way))
}

pub(super) fn reaches(cell: &Value) -> bool {
    cell["ways"].as_array().is_some_and(|ways| !ways.is_empty())
}

/// OpenCode, Antigravity and Grok Build get the shared apps in Native chats only, except through
/// gh or gws, which reach every agent's terminal.
fn native_only(row: &Value, agent: &Value) -> bool {
    text(agent, "hubIn") == "native"
        && !list(row, "sources").iter().any(|s| s == "gh" || s == "gws")
}

/// How `agent` reaches the app of `row` ("Shared · its own claude.ai Gmail"), or `None` when it
/// doesn't.
pub(super) fn how(row: &Value, agent: &Value) -> Option<String> {
    let c = cell(row, agent);
    let name = text(row, "name");
    let mut parts: Vec<String> = Vec::new();
    if has_way(c, "hub") {
        parts.push(if native_only(row, agent) {
            "Shared in Native chats".into()
        } else {
            "Shared".into()
        });
    }
    if has_way(c, "claudeAi") {
        parts.push(format!("its own claude.ai {name}"));
    }
    if has_way(c, "own") {
        parts.push("its own settings".into());
    }
    if has_way(c, "signedIn") {
        parts.push("signed in for this workspace".into());
    }
    let mut line = parts.join(" · ");
    if let Some(first) = line.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    (!line.is_empty()).then_some(line)
}

/// "All agents", or "<n> of <m> agents".
pub(super) fn audience(row: &Value, agents: &[Value]) -> String {
    let reached = agents.iter().filter(|a| reaches(cell(row, a))).count();
    if !agents.is_empty() && reached == agents.len() {
        "All agents".into()
    } else {
        format!("{reached} of {} agents", agents.len())
    }
}

/// A source as people know it: gh and gws by their tools' names.
pub(super) fn source_name(source: &str) -> String {
    match source {
        "gh" => "GitHub CLI".into(),
        "gws" => "Google Workspace CLI".into(),
        other => other.to_string(),
    }
}

/// What a hub source is called under its app's name: a server connection is named "Linear" or
/// "Linear · acme", which would only repeat the app's name, so it reads "its MCP server (acme)".
fn source_under(app: &str, source: &str) -> String {
    if matches!(source, "gh" | "gws" | "Composio" | "Executor") {
        return source_name(source);
    }
    if source == app {
        return "its MCP server".into();
    }
    match source.strip_prefix(&format!("{app} · ")) {
        Some(label) => format!("its MCP server ({label})"),
        None => source.to_string(),
    }
}

/// "Through Composio", "Through Composio and its MCP server (acme)".
pub(super) fn through(row: &Value) -> String {
    let app = text(row, "name");
    let names: Vec<String> = list(row, "sources")
        .iter()
        .filter_map(Value::as_str)
        .map(|source| source_under(&app, source))
        .collect();
    match names.len() {
        0 => String::new(),
        1 => format!("Through {}", names[0]),
        n => format!("Through {} and {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

/// Names joined with ", ", the first `shown` of them, then "and N more".
pub(super) fn some_names(names: &[String], shown: usize) -> String {
    if names.len() <= shown {
        return names.join(", ");
    }
    format!(
        "{} and {} more",
        names[..shown].join(", "),
        names.len() - shown
    )
}

pub(super) fn app_icon(service: &str, size: f32, p: &SettingsPalette) -> AnyElement {
    let id = match service {
        "discordbot" => "discord",
        "gmail" | "googlecalendar" | "googledrive" | "discord" | "github" | "linear" | "notion"
        | "slack" | "supabase" | "stripe" | "sentry" | "atlassian" | "figma" | "vercel" => service,
        _ => {
            return settings_icon("modals/settings/plug-connected.svg", size, p.muted)
                .flex_shrink_0()
                .into_any_element();
        }
    };
    gpui::svg()
        .path(format!("chat-tool-apps/{id}.svg"))
        .size(px(size))
        .flex_shrink_0()
        .text_color(hsla(p.foreground))
        .into_any_element()
}

/// The agent's brand logo (`agent` is the map's agent kind: claude, codex, opencode, …).
pub(super) fn agent_icon(agent: &str, size: f32, p: &SettingsPalette) -> AnyElement {
    let icon = match agent {
        "antigravity" => "antigravity-cli",
        "grok" => "grok-build",
        other => other,
    };
    super::super::agents::logos::agent_logo(icon, size, p).unwrap_or_else(|| {
        settings_icon("modals/settings/code-dots.svg", size, p.foreground)
            .flex_shrink_0()
            .into_any_element()
    })
}

/// A muted value on the right of a row.
pub(super) fn trailing(p: &SettingsPalette, value: impl Into<String>) -> AnyElement {
    div()
        .text_size(px(13.0))
        .text_color(hsla(p.muted))
        .whitespace_nowrap()
        .child(crate::app::screenshot_mode::masked_string(value.into()))
        .into_any_element()
}

/// A row that opens another view: icon, title and detail, a muted value and a chevron.
pub(super) fn nav_row(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    icon: Option<AnyElement>,
    title: impl Into<String>,
    detail: Option<String>,
    value: Option<String>,
    open: impl Fn(&mut ConnectorsTab, &mut Window, &mut Context<ConnectorsTab>) + 'static,
    cx: &mut Context<ConnectorsTab>,
) -> AnyElement {
    let title = title.into();
    let hover = hsla(p.raised_hover);
    h_flex()
        .id(id.into())
        .w_full()
        .min_h(px(ROW_MIN_HEIGHT))
        .px(px(ROW_PADDING_X))
        .py(px(ROW_PADDING_Y))
        .gap(px(12.0))
        .items_center()
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .role(gpui::Role::Button)
        .aria_label(title.clone())
        .on_press(cx, move |page: &mut ConnectorsTab, window, cx| {
            open(page, window, cx)
        })
        .children(icon.map(|icon| {
            div()
                .flex_shrink_0()
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .child(icon)
        }))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(18.9))
                        .text_color(hsla(p.foreground))
                        .child(crate::app::screenshot_mode::masked_string(title)),
                )
                .children(detail.filter(|d| !d.is_empty()).map(|detail| {
                    div()
                        .min_w_0()
                        .text_size(px(13.0))
                        .line_height(px(18.2))
                        .text_color(hsla(p.muted))
                        .child(crate::app::screenshot_mode::masked_string(detail))
                })),
        )
        .children(value.map(|value| trailing(p, value)))
        .child(settings_icon(
            "modals/settings/chevron-right.svg",
            16.0,
            p.muted,
        ))
        .into_any_element()
}

/// A drill-in view's header: "‹ Connectors", then the icon, name and one line under it.
pub(super) fn view_header(
    p: &SettingsPalette,
    icon: AnyElement,
    title: impl Into<String>,
    subtitle: impl Into<String>,
    cx: &mut Context<ConnectorsTab>,
) -> AnyElement {
    let muted = hsla(p.muted);
    let foreground = hsla(p.foreground);
    v_flex()
        .w_full()
        .gap(px(14.0))
        .child(
            h_flex()
                .id("connectors-back")
                .gap(px(4.0))
                .items_center()
                .cursor_pointer()
                .text_size(px(13.0))
                .text_color(muted)
                .hover(move |style| style.text_color(foreground))
                .role(gpui::Role::Button)
                .aria_label("Back to Connectors")
                .on_press(cx, |page: &mut ConnectorsTab, _, cx| {
                    page.set_view(super::view::View::Home, cx)
                })
                .child(settings_icon(
                    "modals/settings/chevron-left.svg",
                    16.0,
                    p.muted,
                ))
                .child("Connectors"),
        )
        .child(
            h_flex().gap(px(14.0)).items_center().child(icon).child(
                v_flex()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(20.0))
                            .line_height(px(26.0))
                            .text_color(foreground)
                            .child(crate::app::screenshot_mode::masked_string(title.into())),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(muted)
                            .child(crate::app::screenshot_mode::masked_string(subtitle.into())),
                    ),
            ),
        )
        .into_any_element()
}
