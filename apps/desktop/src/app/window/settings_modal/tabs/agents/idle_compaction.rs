//! The Context group of Antigravity's, OpenCode's and Grok Build's row panels in Settings > Agents:
//! Compact idle chats, and the Compact chats above size every agent shares. gxserver sends the
//! agent's compact command to a long chat that has sat idle (server/src/agents/idle_compaction.rs,
//! where the user's decision is). A custom agent that works like one of them follows that agent's
//! switch and has no rows of its own.
//!
//! CDXC:AgentProviders 2026-11-30 WHY:
//! Compact chats above lived only in Claude Code's panel, which hides its rows while Claude Code is off (panel.rs `off_note`), so someone who uses only these agents could not reach the size their idle compaction follows (PR #936 review). Each of the three panels shows the same setting under its switch, as OMP's and Pi's panels share Messages sent while it works (pi_messages.rs).
//! CDXC:AgentProviders 2026-11-30 SEE-ALSO: the search rows in packages/settings-catalog/src/pages/agents.rs, which open the agent's panel when a search finds its row (`search_opens`).

use super::super::super::catalog::{module, settings_catalog};
use super::super::super::fields::{
    RowSpec, SELECT_WIDTH, reset_key, setting_row, settings_select, toggle_field,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::TabSearch;
use super::AgentsTab;
use super::model::AgentButton;
use gpui::{AnyElement, Context, SharedString, Window};
use serde_json::json;

/// The size every agent shares (claude_context.rs draws it in Claude Code's panel).
const MIN_TOKENS: &str = "claudeIdleCompactAbove";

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
        description: "Ghostex compacts a long Antigravity chat that has been idle for 25 minutes, so your next message doesn't re-read the whole chat. Only chats at or above Compact chats above. Auto Sleep waits for it.",
    },
    IdleCompactionRow {
        agent_id: "opencode",
        key: "opencodeIdleCompaction",
        description: "Ghostex compacts a long OpenCode chat that has been idle for 25 minutes, so your next message doesn't re-read the whole chat. Only chats at or above Compact chats above. Auto Sleep waits for it.",
    },
    IdleCompactionRow {
        agent_id: "grok",
        key: "grokIdleCompaction",
        description: "Ghostex compacts a long Grok Build chat that has been idle for 25 minutes, so your next message doesn't re-read the whole chat. Only chats at or above Compact chats above. Auto Sleep waits for it.",
    },
];

/// The switch of a built-in agent Ghostex compacts while idle.
pub(super) fn row_for(agent: &AgentButton) -> Option<&'static IdleCompactionRow> {
    agent
        .is_default
        .then(|| ROWS.iter().find(|row| row.agent_id == agent.agent_id))
        .flatten()
}

/// The agents whose panel a search opens: the ones whose switch it found, or all three when it
/// found the size they share.
pub(super) fn search_opens(search: &TabSearch) -> Vec<&'static str> {
    let section = search.section("agentList");
    if !section.is_searching {
        return Vec::new();
    }
    let size_found = section.visible_keys.contains(MIN_TOKENS);
    ROWS.iter()
        .filter(|row| size_found || section.visible_keys.contains(row.key))
        .map(|row| row.agent_id)
        .collect()
}

impl AgentsTab {
    /// The group's rows, each in the panel's own row shape (`panel_child`).
    pub(super) fn idle_compaction_rows(
        &mut self,
        p: &SettingsPalette,
        row: &'static IdleCompactionRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let values = self.store.read(cx).values();
        let switch = toggle_field(
            self,
            p,
            row.key,
            RowSpec::new("Compact idle chats")
                .description(row.description)
                .keyed(&values, row.key),
            values.bool(row.key),
            cx,
        );
        let options =
            settings_catalog().options(module::SETTINGS, "CLAUDE_IDLE_COMPACT_MIN_TOKENS_OPTIONS");
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let current = values.choice(MIN_TOKENS, &allowed);
        // Each panel draws its own copy of the row, so its element ids carry the agent.
        let select = settings_select(
            self,
            p,
            SharedString::from(format!("agent-compact-above-{}", row.agent_id)),
            &options,
            &current,
            Some(SELECT_WIDTH),
            false,
            None,
            |page: &mut Self, value, _window, cx| page.save(MIN_TOKENS, json!(value), cx),
            window,
            cx,
        );
        let size = setting_row(
            p,
            SharedString::from(format!("agent-compact-above-row-{}", row.agent_id)),
            RowSpec::new("Compact chats above")
                .description(
                    "The size at and above which an idle chat is compacted (by Claude Code itself, and by Ghostex for Antigravity, OpenCode and Grok Build), and Ghostex offers to compact before sending or compacts before carrying a session on after a restart or a usage-limit reset. One size for every agent. Claude Code's default is 200K.",
                )
                .keyed(&values, MIN_TOKENS),
            Some(reset_key::<Self>(MIN_TOKENS)),
            select,
            cx,
        );
        vec![switch, size]
    }
}
