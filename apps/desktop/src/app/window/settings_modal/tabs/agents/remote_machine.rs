//! The Agents page with a remote machine picked (tabs/machine_picker.rs): one row per agent CLI
//! Ghostex can install, as that machine's gxserver reports it (installed or not, version, an
//! update), with the row's Install / Update action and, on the agent's own page (own_page.rs), the
//! same program controls as this computer's (cli.rs, which sends every request to the picked
//! machine). Its session resume
//! hooks are the card below (remote_hooks.rs); turning agents on, their order and defaults stay
//! with This computer.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{settings_icon, settings_section};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::cli::{CliState, cli_catalog, spinning_icon};
use super::groups::{AgentGroups, Group};
use super::icons;
use super::model::default_agent_by_id;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

/// One agent CLI on the machine.
pub(super) struct RemoteAgent {
    pub(super) agent_id: String,
    pub(super) name: String,
    pub(super) icon: Option<String>,
    state: CliState,
}

/// What a row says under the agent's name, in the words of this computer's list (cli.rs
/// `cli_version_note`).
fn remote_subtitle(state: &CliState) -> String {
    if state.executable_path.is_none() {
        return "Not installed".to_string();
    }
    let mut text = match state.version_number() {
        Some(version) => ghostex_i18n::tr_args("Version {version}", &[("version", &version)]),
        None => ghostex_i18n::tr("Installed").to_string(),
    };
    if state.update_available
        && let Some(latest) = &state.latest_version
    {
        text.push_str(&format!(
            " · {}",
            ghostex_i18n::tr_args("{version} is out", &[("version", latest)])
        ));
    } else if state.update_checking {
        text.push_str(" · checking for updates…");
    }
    text
}

impl AgentsTab {
    /// The machine's agent CLIs: installed ones first, each group in the catalog's order (as this
    /// visit found them: one that gets installed keeps its place until the next).
    pub(super) fn remote_agents(&mut self) -> Vec<RemoteAgent> {
        let mut agents: Vec<RemoteAgent> = cli_catalog()
            .iter()
            .filter_map(|entry| {
                let state = self.cli.list.get(&entry.agent_id)?.clone();
                let default = default_agent_by_id(&entry.agent_id);
                Some(RemoteAgent {
                    agent_id: entry.agent_id.clone(),
                    name: default
                        .map(|agent| agent.name.clone())
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| entry.binary.clone()),
                    icon: default
                        .map(|agent| agent.icon.clone())
                        .filter(|icon| !icon.is_empty()),
                    state,
                })
            })
            .collect();
        agents.sort_by_key(|agent| agent.state.executable_path.is_none());
        self.hold_order(&mut agents, |agent| &agent.agent_id);
        agents
    }

    /// The card for a remote machine: its CLI rows, or why there are none yet.
    pub(super) fn render_remote_agents(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let machine = self.cli_machine_label();
        let agents = self.remote_agents();
        let mut rows: Vec<AnyElement> = Vec::new();
        if agents.is_empty() {
            let (text, loading) = match &self.cli.list_error {
                Some(error) => (error.clone(), false),
                None => (format!("Reading the agents on {machine}…"), true),
            };
            rows.push(
                h_flex()
                    .w_full()
                    .px(px(20.0))
                    .py(px(16.0))
                    .gap(px(10.0))
                    .items_center()
                    .when(loading, |this| {
                        this.child(spinning_icon(
                            icons::REFRESH,
                            14.0,
                            p.muted,
                            "remote-agents-loading",
                        ))
                    })
                    .when(!loading, |this| {
                        this.child(
                            settings_icon(icons::ALERT_TRIANGLE, 14.0, p.muted).flex_shrink_0(),
                        )
                    })
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .text_color(hsla(p.muted))
                            .child(tr_text(text)),
                    )
                    .into_any_element(),
            );
        } else {
            let mut list = v_flex().w_full();
            for (index, agent) in agents.iter().enumerate() {
                let row = self.render_remote_agent_row(p, agent, cx);
                list = list.child(
                    div()
                        .w_full()
                        .px(px(16.0))
                        .when(index > 0, |this| {
                            this.border_t_1().border_color(hsla(p.hairline))
                        })
                        .child(row),
                );
            }
            rows.push(list.into_any_element());
        }
        settings_section(
            p,
            // No heading, as on this computer (Q2607); the Machine picker above names the machine.
            "",
            Some(
                "Install or update each agent's CLI there. Turning agents on, their order and defaults are set with This computer picked."
                    .into(),
            ),
            None,
            rows,
        )
    }

    fn render_remote_agent_row(
        &mut self,
        p: &SettingsPalette,
        agent: &RemoteAgent,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let installed = agent.state.executable_path.is_some();
        let action = self.render_cli_row_action(p, &agent.agent_id, !installed, cx);
        let mut note = remote_subtitle(&agent.state);
        // "Memory is on", as on this computer's rows (memory.rs).
        if let Some(memory_agent) = super::memory::memory_agent(&agent.agent_id)
            && installed
        {
            self.ensure_memory_status(cx);
            if self.memory_warning(memory_agent) {
                note.push_str(" · Memory is on");
            }
        }
        let main = self.agent_row_name(
            p,
            &agent.agent_id,
            &agent.name,
            agent.icon.as_deref(),
            None,
            Some(note.into()),
            !installed,
            cx,
        );
        let arrow = self.agent_row_arrow(p, &agent.agent_id, &agent.name, cx);
        let hover = p.raised_hover;
        h_flex()
            .id(SharedString::from(format!(
                "remote-agent-row-{}",
                agent.agent_id
            )))
            .mx(px(-16.0))
            .px(px(16.0))
            .py(px(6.0))
            .min_h(px(56.0))
            .gap_x(px(10.0))
            .items_center()
            .hover(move |this| this.bg(hsla(hover)))
            .child(main)
            .children(action)
            .child(arrow)
            .into_any_element()
    }

    /// The groups of an agent on the picked computer: its memory and its program, which are all
    /// that is that computer's.
    pub(super) fn remote_agent_groups(
        &mut self,
        p: &SettingsPalette,
        agent: &RemoteAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AgentGroups {
        let installed = agent.state.executable_path.is_some();
        let mut groups = AgentGroups::default();
        if installed && let Some(memory_agent) = super::memory::memory_agent(&agent.agent_id) {
            for row in self.memory_rows(p, memory_agent, cx) {
                groups.push(Group::Knows, row);
            }
        }
        if let Some(program) = self.render_program(p, &agent.agent_id, !installed, window, cx) {
            groups.push(Group::Program, program);
        }
        groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_row_says_whether_the_cli_is_there_and_what_update_is_waiting() {
        let missing = CliState::parse(&json!({ "platform": "linux" })).expect("state");
        assert_eq!(remote_subtitle(&missing), "Not installed");
        let current = CliState::parse(&json!({
            "platform": "linux",
            "executablePath": "/home/u/.local/bin/codex",
            "version": "0.40.0",
        }))
        .expect("state");
        assert_eq!(remote_subtitle(&current), "Version 0.40.0");
        let behind = CliState::parse(&json!({
            "platform": "linux",
            "executablePath": "/home/u/.local/bin/codex",
            "version": "0.40.0",
            "latestVersion": "0.41.0",
            "updateAvailable": true,
        }))
        .expect("state");
        assert_eq!(remote_subtitle(&behind), "Version 0.40.0 · 0.41.0 is out");
    }
}
