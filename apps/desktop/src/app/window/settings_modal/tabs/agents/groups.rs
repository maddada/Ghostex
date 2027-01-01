//! The groups an agent's settings sit in, drawn as cards on the agent's own page (own_page.rs) and
//! as headed rows under it while a Settings search is on (`render_search_panel`).
//!
//! CDXC:Settings 2026-12-28 DECISION:
//! User, on the Agents page layouts: picked "A. One row per agent" with "A. Its own page" for an
//! agent's other settings. Groups are named after what they change in a chat, the ones most people
//! need first, and what only power users change waits under the page's own Power User Flags. This
//! supersedes the 2026-12-27 "Short agent settings: Permission and model in front, everything else
//! in a fold": both now sit on the agent's row, and nothing of the rest was removed ("Nothing is
//! deleted: the rest is one click or a search away").
use super::super::super::super::native_modal_kit::*;
use super::super::super::palette::SettingsPalette;
use super::AgentsTab;
use super::panel::{PANEL_INDENT, group_title, panel_child};
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, div, px};
use gpui_component::v_flex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Group {
    /// What a custom agent is: Name, Works like, Command.
    YourAgent,
    NewChats,
    LongChats,
    InTheChat,
    Knows,
    Program,
    /// Only for agents that run in a terminal; empty while those are hidden.
    Terminal,
    Flags,
}

impl Group {
    const ALL: [Group; 8] = [
        Group::YourAgent,
        Group::NewChats,
        Group::LongChats,
        Group::InTheChat,
        Group::Knows,
        Group::Program,
        Group::Terminal,
        Group::Flags,
    ];

    pub(super) fn title(self) -> &'static str {
        match self {
            Group::YourAgent => "Your own agent",
            Group::NewChats => "New chats",
            Group::LongChats => "Long chats",
            Group::InTheChat => "In the chat",
            Group::Knows => "What it knows",
            Group::Program => "Its program",
            Group::Terminal => "In the terminal",
            Group::Flags => "Power User Flags",
        }
    }
}

#[derive(Default)]
pub(super) struct AgentGroups {
    rows: Vec<(Group, AnyElement)>,
    /// The agent's program is missing or its last install failed, so its group leads.
    pub(super) program_first: bool,
}

impl AgentGroups {
    pub(super) fn push(&mut self, group: Group, row: AnyElement) {
        self.rows.push((group, row));
    }

    pub(super) fn push_first(&mut self, group: Group, row: AnyElement) {
        self.rows.insert(0, (group, row));
    }

    /// Name, Works like and Command, ahead of the other rows of their group.
    pub(super) fn push_start(&mut self, custom: bool, start: Vec<AnyElement>) {
        let group = if custom {
            Group::YourAgent
        } else {
            Group::Flags
        };
        self.rows
            .splice(0..0, start.into_iter().map(|row| (group, row)));
    }

    /// The groups that have rows, in the order they show.
    pub(super) fn into_groups(self) -> Vec<(Group, Vec<AnyElement>)> {
        let mut order = Group::ALL.to_vec();
        if self.program_first {
            order.retain(|group| *group != Group::Program);
            order.insert(0, Group::Program);
        }
        let mut groups: Vec<(Group, Vec<AnyElement>)> =
            order.into_iter().map(|group| (group, Vec::new())).collect();
        for (group, row) in self.rows {
            if let Some((_, rows)) = groups.iter_mut().find(|(at, _)| *at == group) {
                rows.push(row);
            }
        }
        groups.retain(|(_, rows)| !rows.is_empty());
        groups
    }
}

impl AgentsTab {
    /// The groups under an agent's row while a Settings search finds something in them: a search
    /// shows what it found in place, so nobody has to open a page to see it.
    pub(super) fn render_search_panel(
        &self,
        p: &SettingsPalette,
        groups: AgentGroups,
    ) -> AnyElement {
        let hairline = hsla(p.hairline);
        let rows = groups.into_groups().into_iter().flat_map(|(group, rows)| {
            std::iter::once(group_title(p, group.title())).chain(rows.into_iter().map(panel_child))
        });
        v_flex()
            .ml(px(PANEL_INDENT))
            .border_t_1()
            .border_color(hsla(css_fade(p.hairline, 0.7)))
            .children(rows.enumerate().map(|(index, row)| {
                div()
                    .w_full()
                    .when(index > 0, |this| this.border_t_1().border_color(hairline))
                    .child(row)
            }))
            .into_any_element()
    }
}
