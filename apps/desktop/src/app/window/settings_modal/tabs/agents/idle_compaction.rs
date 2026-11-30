//! The Context group of Antigravity's, OpenCode's and Grok's row panels in Settings > Agents:
//! Compact idle chats. gxserver sends the agent's compact command to a long chat that has sat idle
//! (server/src/agents/idle_compaction.rs, where the user's decision is). A custom agent that works
//! like one of them follows that agent's switch and has no row of its own.
//!
//! CDXC:AgentProviders 2026-11-30 SEE-ALSO: the search rows in packages/settings-catalog/src/pages/agents.rs, which open the agent's panel when a search finds its row (`search_opens`).

use super::super::super::fields::{RowSpec, toggle_field};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::TabSearch;
use super::AgentsTab;
use super::model::AgentButton;
use gpui::{AnyElement, Context};

/// One agent's switch.
pub(super) struct IdleCompactionRow {
    agent_id: &'static str,
    key: &'static str,
    description: &'static str,
}

const ROWS: [IdleCompactionRow; 3] = [
    IdleCompactionRow {
        agent_id: "antigravity",
        key: "antigravityIdleCompaction",
        description: "Ghostex compacts a long Antigravity chat that has been idle for 25 minutes, so your next message doesn't re-read the whole chat. Only chats at or above Compact chats above (in Claude Code's row). Auto Sleep waits for it.",
    },
    IdleCompactionRow {
        agent_id: "opencode",
        key: "opencodeIdleCompaction",
        description: "Ghostex compacts a long OpenCode chat that has been idle for 25 minutes, so your next message doesn't re-read the whole chat. Only chats at or above Compact chats above (in Claude Code's row). Auto Sleep waits for it.",
    },
    IdleCompactionRow {
        agent_id: "grok",
        key: "grokIdleCompaction",
        description: "Ghostex compacts a long Grok Build chat that has been idle for 25 minutes, so your next message doesn't re-read the whole chat. Only chats at or above Compact chats above (in Claude Code's row). Auto Sleep waits for it.",
    },
];

/// The switch of a built-in agent Ghostex compacts while idle.
pub(super) fn row_for(agent: &AgentButton) -> Option<&'static IdleCompactionRow> {
    agent
        .is_default
        .then(|| ROWS.iter().find(|row| row.agent_id == agent.agent_id))
        .flatten()
}

/// The agents whose switch a search found, which opens their panels to show it.
pub(super) fn search_opens(search: &TabSearch) -> Vec<&'static str> {
    let section = search.section("agentList");
    if !section.is_searching {
        return Vec::new();
    }
    ROWS.iter()
        .filter(|row| section.visible_keys.contains(row.key))
        .map(|row| row.agent_id)
        .collect()
}

impl AgentsTab {
    /// The group's row, in the panel's own row shape (`panel_child`).
    pub(super) fn idle_compaction_row(
        &mut self,
        p: &SettingsPalette,
        row: &'static IdleCompactionRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let values = self.store.read(cx).values();
        toggle_field(
            self,
            p,
            row.key,
            RowSpec::new("Compact idle chats")
                .description(row.description)
                .keyed(&values, row.key),
            values.bool(row.key),
            cx,
        )
    }
}
