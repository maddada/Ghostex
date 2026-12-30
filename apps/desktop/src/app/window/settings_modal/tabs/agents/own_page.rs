//! An agent's own page, opened from its row in Settings > Agents: Back, its name with the switch
//! and a ⋯ menu, then its settings as cards named after what they change in a chat (groups.rs).
//! The same page shows an agent on another computer, with only what is that computer's.
//!
//! CDXC:Settings 2026-12-28 DECISION in fields/sub_page.rs: the user's pick of a page of its own.
use super::super::super::fields::{
    SubPageHeader, push_power_user_flags, settings_section, sub_page_header,
};
use super::super::super::model::SettingsTabId;
use super::super::super::page::{PageBlock, settings_sub_page};
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::groups::{AgentGroups, Group};
use super::logos::agent_icon_tile;
use super::model::hook_agent_id;
use gpui::{AnyElement, Context, Window};

impl AgentsTab {
    /// The open agent's page, or `None` while the list shows (nothing is open, or the agent is
    /// gone: it was deleted, or the computer changed).
    pub(super) fn render_own_page(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (agent_id, _) = self.open_agent.clone()?;
        let (header, groups, on) = if self.shown_machine.is_some() {
            let agent = self
                .remote_agents()
                .into_iter()
                .find(|agent| agent.agent_id == agent_id)?;
            let header = SubPageHeader {
                id: "agent-page".into(),
                back: "Agents".into(),
                icon: Some(agent_icon_tile(agent.icon.as_deref(), p)),
                title: agent.name.clone().into(),
                tag: None,
                note: None,
                controls: Vec::new(),
            };
            self.hold_own_page(false);
            (
                header,
                self.remote_agent_groups(p, &agent, window, cx),
                true,
            )
        } else {
            let agent = self
                .all_agents(cx)
                .into_iter()
                .find(|agent| agent.agent_id == agent_id)?;
            let switch = self.agent_switch(p, &agent, cx);
            let menu = self.agent_menu(p, &agent, cx);
            let header = SubPageHeader {
                id: "agent-page".into(),
                back: "Agents".into(),
                icon: Some(agent_icon_tile(agent.icon.as_deref(), p)),
                title: agent.name.clone().into(),
                tag: super::roster::custom_tag(p, &agent),
                note: (!agent.enabled).then(|| super::panel::off_note(&agent.name).into()),
                controls: vec![switch, menu],
            };
            let status = self.local_hook_status(cx);
            let hook_agent = hook_agent_id(&agent);
            let hook_status = hook_agent
                .as_deref()
                .and_then(|hook| status.as_ref().and_then(|status| status.item(hook)));
            self.hold_own_page(status.is_some());
            let cli_agent = self.cli_agent_id(&agent);
            let groups = self.agent_groups(
                p,
                &agent,
                hook_agent.as_deref(),
                hook_status,
                self.hook_status_loading && status.is_none(),
                &cli_agent,
                window,
                cx,
            );
            (header, groups, agent.enabled)
        };
        let title = sub_page_header(
            p,
            header,
            |page: &mut Self, _window, cx| page.close_agent(cx),
            cx,
        );
        let mut blocks = vec![PageBlock::plain(title)];
        let flags = self.push_groups(p, groups, &mut blocks);
        if on {
            let store = self.store.clone();
            push_power_user_flags(&store, p, SettingsTabId::Agents, &mut blocks, flags, cx);
        }
        let store = self.store.clone();
        Some(settings_sub_page(
            &store,
            SettingsTabId::Agents,
            p,
            blocks,
            cx,
        ))
    }

    /// One card per group on the page; returns the one for the Power User Flags fold.
    fn push_groups(
        &self,
        p: &SettingsPalette,
        groups: AgentGroups,
        blocks: &mut Vec<PageBlock>,
    ) -> Vec<PageBlock> {
        let mut flags = Vec::new();
        for (group, rows) in groups.into_groups() {
            let is_flags = group == Group::Flags;
            let title = if is_flags { "" } else { group.title() };
            let Some(section) = settings_section(p, title, None, None, rows) else {
                continue;
            };
            let block = PageBlock::section(format!("agent-page-{group:?}"), section);
            if is_flags {
                flags.push(block);
            } else {
                blocks.push(block);
            }
        }
        flags
    }
}
