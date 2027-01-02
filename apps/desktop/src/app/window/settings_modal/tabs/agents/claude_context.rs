//! The rows only Claude has on its own page in Settings > Agents (own_page.rs): Compact idle chats, Claude Code's own Compact chats above (Inherit follows the shared size
//! under For every agent), the size of coordinators and their threads, Compact workers before giving
//! them more work and Use a 1-hour prompt cache.
//! gxserver hands them to each Claude launch and resume (server/src/agents/claude_idle_compaction.rs,
//! where the user's decision is).
//!
//! CDXC:AgentProviders 2026-11-14 SEE-ALSO: the search rows in packages/settings-catalog/src/pages/agents.rs, which open that page when a search finds one of them (`search_opens_claude`).

use super::super::super::catalog::{module, settings_catalog};
use super::super::super::fields::{
    RowSpec, SELECT_WIDTH, reset_key, select_field, text_field_with_save, toggle_field,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::TabSearch;
use super::AgentsTab;
use super::groups::{AgentGroups, Group};
use gpui::{Context, Window};
use serde_json::json;

const IDLE_COMPACTION: &str = "claudeIdleCompaction";
/// Claude Code's own Compact chats above (idle_compaction.rs `agent_compact_above_row`).
const OWN_MIN_TOKENS: &str = "claudeCodeIdleCompactAbove";
/// The one size of Claude coordinators and their threads. CDXC:AgentProviders 2027-01-02 DECISION in
/// server/src/agents/claude_idle_compaction.rs: also shown while Compact idle chats is off, since it
/// counts while they work too.
const COORDINATOR_ABOVE: &str = "claudeCoordinatorCompactAbove";
const ONE_HOUR_CACHE: &str = "claudeOneHourPromptCache";
/// CDXC:Coordinators 2026-11-15 DECISION in server/src/carry_on_compaction.rs: on by default.
const COMPACT_WORKERS: &str = "compactWorkersBeforeReturn";
/// The Chat group's switch. CDXC:SessionChat 2026-12-03 DECISION in
/// server/src/agents/claude_prompt_suggestions.rs: on by default, and Ghostex's value wins over
/// Claude Code's own setting (Q5936).
const PROMPT_SUGGESTIONS: &str = "claudePromptSuggestions";
/// The Chat group's Claude in Chrome switch, a Power User Flag on by default and the only place to
/// turn it off (CDXC:AgentProviders 2026-12-22 DECISION in server/src/acp/claude_chrome.rs).
const CLAUDE_IN_CHROME: &str = "claudeInChrome";
/// The Chat group's status line command (PR #1108, GitHub #1047). A Power User Flag that stays in
/// Claude Code's panel and shows only while the Chat Status Line extension is on (`official_extensions.rs`).
const STATUS_LINE_COMMAND: &str = "chatStatusLineCommand";
/// Its switch, which only this window turns on (CDXC:Security 2026-12-05 in the settings catalog's
/// help/mod.rs); the command row shows only while it is on.
const STATUS_LINE_COMMAND_RUN: &str = "chatStatusLineCommandEnabled";

/// The agent whose panel holds the group.
pub(super) const CLAUDE_AGENT_ID: &str = "claude";

/// Whether a search found one of the group's rows, which opens Claude Code's panel to show it.
pub(super) fn search_opens_claude(search: &TabSearch) -> bool {
    let section = search.section("agentList");
    section.is_searching
        && [
            IDLE_COMPACTION,
            OWN_MIN_TOKENS,
            COORDINATOR_ABOVE,
            ONE_HOUR_CACHE,
            COMPACT_WORKERS,
            PROMPT_SUGGESTIONS,
            CLAUDE_IN_CHROME,
            STATUS_LINE_COMMAND_RUN,
            STATUS_LINE_COMMAND,
        ]
        .iter()
        .any(|key| section.visible_keys.contains(*key))
}

impl AgentsTab {
    /// A Power User Flag drawn in an agent's panel that the page's flags hide now.
    pub(super) fn panel_flag_hidden(&self, key: &str, cx: &Context<Self>) -> bool {
        self.store
            .read(cx)
            .general_search()
            .hidden_keys
            .contains(&key)
    }

    /// The rows for chats: Suggested prompts, Claude in Chrome, and (with Power User Flags and Chat Status Line
    /// on) Run a status line command with its Status line command while it is on.
    pub(super) fn claude_chat_rows(
        &mut self,
        p: &SettingsPalette,
        groups: &mut AgentGroups,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (values, status_command_hidden) = {
            let store = self.store.read(cx);
            (
                store.values(),
                store
                    .general_search()
                    .hidden_keys
                    .contains(&STATUS_LINE_COMMAND_RUN),
            )
        };
        // Power User Flags since CDXC:Settings 2026-12-10 (packages/settings-catalog/src/power_user_flags.rs):
        // Suggested prompts and Compact workers stay on this page and show only with the page's
        // flags, as the 1-hour cache does.
        if !self.panel_flag_hidden(PROMPT_SUGGESTIONS, cx) {
            groups.push(Group::InTheChat, toggle_field(
            self,
            p,
            PROMPT_SUGGESTIONS,
            RowSpec::new("Suggested prompts")
                .description(
                    "After each reply in a Native chat, Claude guesses your next message: the empty chat box shows it as faint text (Tab puts it in the box). Ghostex turns them on or off for its Claude chats, whatever Claude Code's own setting says. Turning it off hides them right away; turning it on applies to Claude sessions started or resumed after you change it.",
                )
                .keyed(&values, PROMPT_SUGGESTIONS),
            values.bool(PROMPT_SUGGESTIONS),
            cx,
        ));
        }
        if !self.panel_flag_hidden(CLAUDE_IN_CHROME, cx) {
            groups.push(Group::InTheChat, toggle_field(
                self,
                p,
                CLAUDE_IN_CHROME,
                RowSpec::new("Claude in Chrome")
                    .description("Claude Code chats this computer starts get the Chrome browser tools, Native and Terminal-based, on every account, whatever Claude Code's own setting says. They work while Chrome runs with the Claude in Chrome extension; without it, chats start and work as usual. Once turned off, only you can turn it back on, here in Settings. Applies to Claude sessions started or resumed after you change it.")
                    .keyed(&values, CLAUDE_IN_CHROME),
                values.bool(CLAUDE_IN_CHROME),
                cx,
            ));
        }
        if !status_command_hidden {
            let run = values.bool(STATUS_LINE_COMMAND_RUN);
            groups.push(Group::Terminal, toggle_field(
                self,
                p,
                STATUS_LINE_COMMAND_RUN,
                RowSpec::new("Run a status line command")
                    .description(
                        "Run a command of your own in Claude chats and show its first line as Status command, a detail you can pin to the Chat Status Line. Off by default. Only you can turn it on, here in Settings; it can be turned off from anywhere.",
                    )
                    .keyed(&values, STATUS_LINE_COMMAND_RUN),
                run,
                cx,
            ));
            if run {
                let value = values.string(STATUS_LINE_COMMAND);
                groups.push(Group::Terminal, text_field_with_save(
                    self,
                    p,
                    STATUS_LINE_COMMAND,
                    RowSpec::new("Status line command")
                        .description(
                            "The command to run. It runs like a Claude Code statusLine command: in the agent's own environment, with Claude's status JSON on stdin, at most once every 5 seconds per chat. Changes take effect when you press Save or Enter; Escape puts back the saved one. Claude sessions only.",
                        )
                        .dependent()
                        .keyed(&values, STATUS_LINE_COMMAND),
                    Some(reset_key::<Self>(STATUS_LINE_COMMAND)),
                    &value,
                    Some("~/.claude/my-status.sh"),
                    window,
                    cx,
                ));
            }
        }
    }

    /// The rows for long chats: Compact idle chats and its size, and for power users Compact workers
    /// and the 1-hour cache.
    pub(super) fn claude_context_rows(
        &mut self,
        p: &SettingsPalette,
        groups: &mut AgentGroups,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let values = self.store.read(cx).values();
        let idle_compaction = values.bool(IDLE_COMPACTION);
        let idle = toggle_field(
            self,
            p,
            IDLE_COMPACTION,
            RowSpec::new("Compact idle chats")
                .description(
                    "A long Claude chat that has sat idle for almost an hour is compacted automatically, just before it drops out of Claude's cache, so your next message costs less. The chat says when this happened, and the three dots there turn it off. It needs a 1-hour cache, and Auto Sleep waits for it. Native chats follow a change at once, Terminal-based ones when you start or reopen them.",
                )
                .keyed(&values, IDLE_COMPACTION),
            idle_compaction,
            cx,
        );
        groups.push(Group::LongChats, idle);
        // Claude Code's own size, Inherit by default; the shared one moved to the For every agent card
        // (CDXC:AgentProviders 2026-11-30 DECISION in idle_compaction.rs, superseding Q3239's row
        // here). Hidden while the switch is off, as every dependent row is.
        if idle_compaction {
            let own_size = self.agent_compact_above_row(
                p,
                CLAUDE_AGENT_ID,
                OWN_MIN_TOKENS,
                "The size at and above which Claude Code compacts an idle chat. Inherit follows Compact chats above under For every agent. Applies to Claude sessions started or resumed after you change it.",
                window,
                cx,
            );
            groups.push(Group::LongChats, own_size);
        }
        let options = settings_catalog()
            .options(module::SETTINGS, "CLAUDE_COORDINATOR_COMPACT_ABOVE_OPTIONS");
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let coordinators = select_field(
            self,
            p,
            COORDINATOR_ABOVE,
            RowSpec::new("Compact coordinators and workers above")
                .description("The size at which Claude coordinators and their worker threads are compacted, while they work and, with Compact idle chats on, while they sit idle. Larger chats use up your limit faster.\n\nWith Never, Ghostex sets no size and Claude decides by itself, in a 1M chat at about 367K. 400K and 500K let a chat grow past that. Applies to Claude sessions started or resumed after you change it.")
                .keyed(&values, COORDINATOR_ABOVE),
            Some(reset_key::<Self>(COORDINATOR_ABOVE)),
            &options,
            &values.choice(COORDINATOR_ABOVE, &allowed),
            Some(SELECT_WIDTH),
            |page: &mut Self, value, _window, cx| page.save(COORDINATOR_ABOVE, json!(value), cx),
            window,
            cx,
        );
        groups.push(Group::LongChats, coordinators);
        if !self.panel_flag_hidden(COMPACT_WORKERS, cx) {
            groups.push(Group::Flags, toggle_field(
            self,
            p,
            COMPACT_WORKERS,
            RowSpec::new("Compact workers before giving them more work")
                .description("When a worker thread has been idle for a while, Ghostex compacts it before its coordinator sends it something new. This saves usage. Your own messages never wait.\n\nOnly big workers are compacted: Claude's from the size in Compact coordinators and workers above, other agents' from Compact chats above under For every agent.")
                .keyed(&values, COMPACT_WORKERS),
            values.bool(COMPACT_WORKERS),
            cx,
        ));
        }
        // A Power User Flag that stays in Claude Code's panel and shows only with the page's flags
        // (CDXC:Settings 2026-11-27 in packages/settings-catalog/src/pages/agents.rs).
        let one_hour_hidden = self
            .store
            .read(cx)
            .general_search()
            .hidden_keys
            .contains(&ONE_HOUR_CACHE);
        if one_hour_hidden {
            return;
        }
        groups.push(Group::Flags, toggle_field(
            self,
            p,
            ONE_HOUR_CACHE,
            RowSpec::new("Use a 1-hour prompt cache")
                .description(
                    "Ask for Claude's 1-hour prompt cache on an API key, Bedrock, Vertex or Foundry, which otherwise get 5 minutes, so idle compaction runs there too. 1-hour cache writes cost more than 5-minute ones. A subscription already gets 1 hour.",
                )
                .keyed(&values, ONE_HOUR_CACHE),
            values.bool(ONE_HOUR_CACHE),
            cx,
        ));
    }
}
