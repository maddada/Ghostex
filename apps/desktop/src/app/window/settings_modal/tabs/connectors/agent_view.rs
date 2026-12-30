//! One agent account in one workspace: the connectors it has on claude.ai, the servers in its own
//! settings, and the shared apps it gets (Q2120 "Grouped by agent", CDXC:Connectors 2026-12-21 in
//! view.rs).
use super::super::super::fields::{settings_note_row, settings_section};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{flag, list, text};
use super::look::{agent_icon, agent_label, app_icon, brings, cell, has_way, nav_row, view_header};
use super::view::View;
use gpui::{AnyElement, Context, Div, SharedString};

impl ConnectorsTab {
    pub(super) fn agent_view(
        &mut self,
        p: &SettingsPalette,
        workspace_id: &str,
        agent_id: &str,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Vec<(String, Div)>) {
        let mut sections = Vec::new();
        let found = self.map_workspace(workspace_id).and_then(|workspace| {
            list(&workspace, "agents")
                .into_iter()
                .find(|agent| text(agent, "id") == agent_id)
                .map(|agent| (workspace, agent))
        });
        let Some((workspace, agent)) = found else {
            let header = view_header(
                p,
                agent_icon("", 30.0, p),
                ghostex_i18n::tr("Agent"),
                "",
                cx,
            );
            if let Some(section) = settings_section(
                p,
                "",
                None,
                None,
                vec![settings_note_row(
                    p,
                    "This agent account isn't here anymore.",
                )],
            ) {
                sections.push(("agent-gone".to_string(), section));
            }
            return (header, sections);
        };
        let reach = match (flag(&agent, "getsHub"), text(&agent, "hubIn").as_str()) {
            (false, _) => "Doesn't get shared apps",
            (true, "native") => "Gets shared apps in Native chats",
            (true, _) => "Gets shared apps in every chat",
        };
        let account = text(&agent, "detail");
        let subtitle = if account.is_empty() {
            reach.to_string()
        } else {
            format!("{account} · {}", ghostex_i18n::tr(reach))
        };
        let header = view_header(
            p,
            agent_icon(&text(&agent, "agent"), 30.0, p),
            agent_label(&agent),
            subtitle,
            cx,
        );
        let rows = list(&workspace, "rows");
        let own: Vec<AnyElement> = rows
            .iter()
            .filter(|row| brings(cell(row, &agent)))
            .map(|row| {
                let service = text(row, "service");
                let (target, pick) = (workspace_id.to_string(), service.clone());
                nav_row(
                    p,
                    SharedString::from(format!("connectors-agent-app-{service}")),
                    Some(app_icon(&service, 18.0, p)),
                    text(row, "name"),
                    Some(if !has_way(cell(row, &agent), "claudeAi") {
                        "Signed in for this workspace".to_string()
                    } else if flag(row, "inHub") {
                        "On claude.ai · also shared by Ghostex".to_string()
                    } else {
                        "On claude.ai".to_string()
                    }),
                    None,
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
                )
            })
            .collect();
        if let Some(section) = settings_section(p, "Its own connectors", None, None, own) {
            sections.push(("agent-claude-ai".to_string(), section));
        }
        let copies = self.own_copy_rows(
            p,
            &workspace,
            |found| text(found, "agentId") == agent_id,
            false,
            true,
            cx,
        );
        let settings_path = text(&agent, "settingsPath");
        if let Some(section) = settings_section(
            p,
            "In its own settings",
            (!settings_path.is_empty()).then(|| {
                crate::app::screenshot_mode::masked_string(ghostex_i18n::tr_args(
                    "From {path}. Ghostex never edits it.",
                    &[("path", &settings_path)],
                ))
                .into()
            }),
            None,
            copies,
        ) {
            sections.push(("agent-own".to_string(), section));
        }
        let shared: Vec<String> = rows
            .iter()
            .filter(|row| has_way(cell(row, &agent), "hub"))
            .map(|row| text(row, "name"))
            .collect();
        let line = if shared.is_empty() {
            "None yet".to_string()
        } else {
            shared.join(", ")
        };
        if let Some(section) = settings_section(
            p,
            "Shared apps it gets",
            None,
            None,
            vec![settings_note_row(
                p,
                crate::app::screenshot_mode::masked_string(line),
            )],
        ) {
            sections.push(("agent-shared".to_string(), section));
        }
        (header, sections)
    }
}
