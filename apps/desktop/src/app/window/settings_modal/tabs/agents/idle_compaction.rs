//! Long chats on Antigravity's, OpenCode's and Grok Build's pages in Settings > Agents:
//! Compact idle chats and, while it is on, the agent's own Compact chats above. gxserver sends the
//! agent's compact command to a long chat that has sat idle (server/src/agents/idle_compaction.rs,
//! where the user's decisions are). A custom agent that works like one of them follows that agent's
//! settings and has no rows of its own.
//!
//! CDXC:AgentProviders 2026-11-30 DECISION:
//! User (Q290): "it's not clear that this setting is global fam / if it's global has to be somewhere else in the same page / i think we need to do "inherit (200k)" for example by default and then you can change it for each agent if u want". The shared Compact chats above is a row of the page's Defaults card (config.rs), where the page's other every-agent choices are, and each agent that compacts idle chats (Claude Code in claude_context.rs, and the three here) has its own Compact chats above whose first choice is Inherit with the shared value beside it, "Inherit (200K)". It is hidden while that agent's Compact idle chats is off (AGENTS.md, Q3107). Supersedes the size living only in Claude Code's panel (Q3239).
//! CDXC:AgentProviders 2026-11-30 SEE-ALSO: the search rows in packages/settings-catalog/src/pages/agents.rs, which open the agent's panel when a search finds one of its rows (`search_opens`).

use super::super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::super::fields::{
    RowSpec, SELECT_WIDTH, reset_key, setting_row, settings_select_described, toggle_field,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::TabSearch;
use super::AgentsTab;
use super::model::AgentButton;
use gpui::{AnyElement, Context, SharedString, Window};
use serde_json::json;

/// The size every agent shares (config.rs draws it under For every agent).
pub(super) const SHARED_COMPACT_ABOVE: &str = "claudeIdleCompactAbove";

/// One agent's switch and its own size.
pub(super) struct IdleCompactionRow {
    agent_id: &'static str,
    pub(super) key: &'static str,
    size_key: &'static str,
    description: &'static str,
    size_description: &'static str,
}

const ROWS: [IdleCompactionRow; 3] = [
    IdleCompactionRow {
        agent_id: "antigravity",
        key: "antigravityIdleCompaction",
        size_key: "antigravityIdleCompactAbove",
        description: "A long Antigravity chat that has sat idle for 25 minutes is compacted automatically, before it drops out of the cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. Only chats at or above its Compact chats above. Auto Sleep waits for it.",
        size_description: "The size at and above which Ghostex compacts an idle Antigravity chat. Inherit follows Compact chats above under For every agent.",
    },
    IdleCompactionRow {
        agent_id: "opencode",
        key: "opencodeIdleCompaction",
        size_key: "opencodeIdleCompactAbove",
        description: "A long OpenCode chat that has sat idle for 25 minutes is compacted automatically, before it drops out of the cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. Only chats at or above its Compact chats above. Auto Sleep waits for it.",
        size_description: "The size at and above which Ghostex compacts an idle OpenCode chat. Inherit follows Compact chats above under For every agent.",
    },
    IdleCompactionRow {
        agent_id: "grok",
        key: "grokIdleCompaction",
        size_key: "grokIdleCompactAbove",
        description: "A long Grok Build chat that has sat idle for 25 minutes is compacted automatically, before it drops out of the cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. Only chats at or above its Compact chats above. Auto Sleep waits for it.",
        size_description: "The size at and above which Ghostex compacts an idle Grok Build chat. Inherit follows Compact chats above under For every agent.",
    },
];

/// The rows of a built-in agent Ghostex compacts while idle.
pub(super) fn row_for(agent: &AgentButton) -> Option<&'static IdleCompactionRow> {
    agent
        .is_default
        .then(|| ROWS.iter().find(|row| row.agent_id == agent.agent_id))
        .flatten()
}

/// The agents whose switch or size a search found, which opens their panels to show it.
pub(super) fn search_opens(search: &TabSearch) -> Vec<&'static str> {
    let section = search.section("agentList");
    if !section.is_searching {
        return Vec::new();
    }
    ROWS.iter()
        .filter(|row| {
            section.visible_keys.contains(row.key) || section.visible_keys.contains(row.size_key)
        })
        .map(|row| row.agent_id)
        .collect()
}

impl AgentsTab {
    /// The group's rows.
    pub(super) fn idle_compaction_rows(
        &mut self,
        p: &SettingsPalette,
        row: &'static IdleCompactionRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let values = self.store.read(cx).values();
        let on = values.bool(row.key);
        let mut rows = vec![toggle_field(
            self,
            p,
            row.key,
            RowSpec::new("Compact idle chats")
                .description(row.description)
                .keyed(&values, row.key),
            on,
            cx,
        )];
        if on {
            rows.push(self.agent_compact_above_row(
                p,
                row.agent_id,
                row.size_key,
                row.size_description,
                window,
                cx,
            ));
        }
        rows
    }

    /// An agent's own Compact chats above: Inherit, named with the shared size it follows, then
    /// the sizes. Drawn under the agent's Compact idle chats switch while that is on.
    pub(super) fn agent_compact_above_row(
        &mut self,
        p: &SettingsPalette,
        agent_id: &str,
        size_key: &'static str,
        description: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let values = self.store.read(cx).values();
        let catalog = settings_catalog();
        let shared_options =
            catalog.options(module::SETTINGS, "CLAUDE_IDLE_COMPACT_MIN_TOKENS_OPTIONS");
        let shared_allowed: Vec<String> = shared_options
            .iter()
            .map(|option| option.value.clone())
            .collect();
        let shared = values.choice(SHARED_COMPACT_ABOVE, &shared_allowed);
        let shared_label = shared_options
            .iter()
            .find(|option| option.value == shared)
            .map(|option| option.label.clone())
            .unwrap_or(shared);
        let mut options = catalog.options(module::SETTINGS, "AGENT_IDLE_COMPACT_ABOVE_OPTIONS");
        if let Some(inherit) = options.iter_mut().find(|option| option.value == "inherit") {
            inherit.label = ghostex_i18n::tr_args(
                "Inherit ({shared_label})",
                &[("shared_label", &shared_label)],
            );
        }
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let current = values.choice(size_key, &allowed);
        // Grey while it follows the shared size, like What it may do (row_controls.rs).
        let quiet = (current == "inherit").then(|| SharedString::from(shared_label));
        let options: Vec<(SettingOption, Option<String>)> =
            options.into_iter().map(|option| (option, None)).collect();
        let select = settings_select_described(
            self,
            p,
            SharedString::from(format!("agent-compact-above-{agent_id}")),
            &options,
            &current,
            Some(SELECT_WIDTH),
            false,
            None,
            quiet,
            move |page: &mut Self, value, _window, cx| page.save(size_key, json!(value), cx),
            window,
            cx,
        );
        setting_row(
            p,
            SharedString::from(format!("agent-compact-above-row-{agent_id}")),
            RowSpec::new("Compact chats above")
                .description(description)
                .dependent()
                .keyed(&values, size_key),
            Some(reset_key::<Self>(size_key)),
            select,
            cx,
        )
    }
}
