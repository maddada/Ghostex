//! What the Connectors views share: how an agent and an app are named and drawn, how an agent
//! reaches an app (from `/api/readConnectorsMap`'s cells), and the row that opens another view.
//! SEE-ALSO: server/src/connectors/map/build.rs (the map), phone ConnectorsPage.tsx (the same words).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{OpenRow, settings_icon, settings_open_row};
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
            ghostex_i18n::tr("Shared in Native chats").into()
        } else {
            ghostex_i18n::tr("Shared").into()
        });
    }
    if has_way(c, "claudeAi") {
        parts.push(ghostex_i18n::tr_args(
            "its own claude.ai {name}",
            &[("name", &name)],
        ));
    }
    if has_way(c, "own") {
        parts.push(ghostex_i18n::tr("its own settings").into());
    }
    if has_way(c, "signedIn") {
        parts.push(ghostex_i18n::tr("signed in for this workspace").into());
    }
    let mut line = parts.join(" · ");
    // The first letter of any alphabet: a translated line may begin with "é" or "с".
    if let Some(first) = line.chars().next().filter(|first| first.is_lowercase()) {
        line.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
    }
    (!line.is_empty()).then_some(line)
}

/// "All agents", or "<n> of <m> agents".
pub(super) fn audience(row: &Value, agents: &[Value]) -> String {
    let reached = agents.iter().filter(|a| reaches(cell(row, a))).count();
    if !agents.is_empty() && reached == agents.len() {
        ghostex_i18n::tr("All agents").into()
    } else {
        ghostex_i18n::tr_args(
            "{reached} of {count} agents",
            &[
                ("reached", &reached.to_string()),
                ("count", &agents.len().to_string()),
            ],
        )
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
        return ghostex_i18n::tr("its MCP server").into();
    }
    match source.strip_prefix(&format!("{app} · ")) {
        Some(label) => ghostex_i18n::tr_args("its MCP server ({name})", &[("name", label)]),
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
        1 => ghostex_i18n::tr_args("Through {source}", &[("source", &names[0])]),
        n => ghostex_i18n::tr_args(
            "Through {source}",
            &[(
                "source",
                &crate::app::window::settings_modal::fields::and_list(&names),
            )],
        ),
    }
}

/// Names joined with ", ", the first `shown` of them, then "and N more".
pub(super) fn some_names(names: &[String], shown: usize) -> String {
    if names.len() <= shown {
        return names.join(", ");
    }
    ghostex_i18n::tr_args(
        "{names} and {count} more",
        &[
            ("names", &names[..shown].join(", ")),
            ("count", &(names.len() - shown).to_string()),
        ],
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

/// A row that opens another view: icon, title and detail, a muted value and a chevron. The title is
/// mostly an app's or an agent's name and stays as it is, so a caller translates one of ours.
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
    settings_open_row(
        p,
        id,
        OpenRow {
            icon,
            title: title.into(),
            named: true,
            detail,
            value,
            ..OpenRow::default()
        },
        open,
        cx,
    )
}

/// A drill-in view's header: "‹ Connectors", then the icon, name and one line under it. The name can
/// be an app's own ("Stripe", "Zoom"), so it stays as it is and a caller translates one of ours.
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
                .aria_label(crate::app::window::native_modal_kit::tr_text(
                    "Back to Connectors",
                ))
                .on_press(cx, |page: &mut ConnectorsTab, _, cx| {
                    page.set_view(super::view::View::Home, cx)
                })
                .child(settings_icon(
                    "modals/settings/chevron-left.svg",
                    16.0,
                    p.muted,
                ))
                .child(ghostex_i18n::tr("Connectors")),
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
                            .child(crate::app::screenshot_mode::masked_string(title)),
                    )
                    .child(div().text_size(px(13.0)).text_color(muted).child(
                        crate::app::screenshot_mode::masked_string(ghostex_i18n::tr(
                            &Into::<String>::into(subtitle),
                        )),
                    )),
            ),
        )
        .into_any_element()
}
