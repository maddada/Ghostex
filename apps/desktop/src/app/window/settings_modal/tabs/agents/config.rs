//! Settings > Agents' Agent roles card at the top of the page (Default Prompt Agent, Quick tasks
//! model with the exact command in its info tooltip, Custom Title Command, Remember the agent you
//! pick; CDXC:Settings 2026-12-09 in packages/settings-catalog/src/pages/agents.rs) and the
//! Defaults card below the agents (Lean Codex workers, Compact chats above). Agent approvals, Never stop for approvals
//! and Trust project folders automatically moved to Settings > Permissions on 2026-12-06
//! (CDXC:Permissions in packages/settings-catalog/src/permission_level.rs).
use super::super::super::catalog::{SettingOption, module, settings_catalog};
use super::super::super::fields::{
    PageAction, RowSpec, SELECT_WIDTH, home_secret_folders_field, reset_key, select_field,
    setting_row, settings_section, settings_select, static_note, text_field, toggle_field,
    toggle_field_with,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::{TabSearch, should_show_setting};
use super::AgentsTab;
use super::model::{
    agents_from_hud, resolve_title_generation_command, title_generation_options,
    title_generation_preview,
};
use super::select::DropdownOption;
use super::title_picker::{QUICK_TASKS_OFF, TITLE_AGENT, TITLE_EFFORT, TITLE_MODEL, TitleRow};

/// The Agent roles card's section (packages/settings-catalog/src/pages/agents.rs).
pub(super) const AGENT_ROLES: &str = "agentRoles";
/// The Advanced fold's section and its rows.
pub(super) const AGENTS_ADVANCED: &str = "agentsAdvanced";
const READ_AGENT_LIVE_STATUS: &str = "readAgentLiveStatus";
/// Claude, Codex and OpenCode use their hooks (off: Ghostex follows them without; CDXC:AgentHooks
/// 2026-11-12 in server/src/agent_hooks/hook_free.rs).
///
/// CDXC:AgentHooks 2026-11-19 DECISION: the user moved this switch here from Settings >
/// Debugging, under Read live status (Q4170: only this row moves into Agents > Advanced). The
/// same switch: gxserver installs or removes the three agents' hooks within a few seconds of the
/// change (hookless_activity/hook_free_fallback.rs), and the Agents page reads the hooks again
/// when it opens.
const USE_AGENT_HOOKS: &str = "useAgentHooks";
/// When the hooks are read again after the switch flips: past gxserver's 5-second upkeep pass,
/// and once more for an install that took longer.
const HOOKS_SETTLE_READS: [std::time::Duration; 2] = [
    std::time::Duration::from_secs(6),
    std::time::Duration::from_secs(9),
];
use gpui::{AnyElement, Context, Div, Window};
use serde_json::{Value, json};
use std::rc::Rc;

const DEFAULT_PROMPT_AGENT: &str = "defaultPromptAgentId";
const CUSTOM_TITLE_COMMAND: &str = "customSessionTitleGenerationCommand";
const SHOW_ON_ALL_SPACES: &str = "chiefShowOnAllSpaces";
const CONFIRM_NEW_CHAT: &str = "chiefConfirmNewChat";
/// Whether Chief of Staff adds GBots without asking (server/src/server/security_gates.rs).
const CHIEF_ADDS_GBOTS: &str = "gbotsChiefAddsOnItsOwn";
const HOME_SECRET_FOLDERS: &str = "homeSecretFolders";
/// How the agent a project's new-session button starts is remembered (gx-core `agent_choice.rs`).
const NEW_SESSION_AGENT_SCOPE: &str = "newSessionAgentScope";
/// The note a session Ghostex starts gets about Ghostex (server/src/agents/ghostex_note.rs).
const GHOSTEX_NOTE: &str = "agentGhostexNote";
/// Claude's task list tools, for the Session details panel (server/src/session_details/gate.rs).
const CLAUDE_TASK_TOOLS: &str = "sessionDetailsClaudeTaskTools";
/// Coordinators' Codex threads run lean (server/src/agents/codex_lean.rs).
const LEAN_CODEX_WORKERS: &str = "leanCodexWorkers";
/// The size at and above which a chat counts as long, for every agent
/// (server/src/agents/idle_compaction.rs).
const COMPACT_CHATS_ABOVE: &str = super::idle_compaction::SHARED_COMPACT_ABOVE;
/// A shadcn `Select` with this many items becomes the searchable dropdown.
const SEARCHABLE_SELECT_ITEMS: usize = 8;

fn default_text(key: &str) -> String {
    settings_catalog()
        .default_value(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn reset_to(key: &'static str) -> PageAction<AgentsTab> {
    Rc::new(move |page: &mut AgentsTab, _window, cx| {
        let default = settings_catalog()
            .default_value(key)
            .cloned()
            .unwrap_or(Value::Null);
        page.save(key, default, cx);
    })
}

impl AgentsTab {
    /// The Agent roles card at the top of the page.
    pub(super) fn render_agent_roles(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let section = search.section(AGENT_ROLES);
        let (values, agents) = {
            let store = self.store.read(cx);
            (store.values(), agents_from_hud(store.hud()))
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        // The Default Prompt Agent, then the Quick tasks model, then how a pick is remembered
        // (the order of the user's pick, Q975 option A).
        let mut scope_row: Option<AnyElement> = None;
        if should_show_setting(&section, NEW_SESSION_AGENT_SCOPE, self.row_tier) {
            let options =
                settings_catalog().options(module::SETTINGS, "NEW_SESSION_AGENT_SCOPE_OPTIONS");
            let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
            let scope = values.choice(NEW_SESSION_AGENT_SCOPE, &allowed);
            scope_row = Some(select_field(
                self,
                p,
                NEW_SESSION_AGENT_SCOPE,
                RowSpec::new("Remember the agent you pick")
                    .description(
                        "Which agent a project's new-session button (and New Agent Session) starts: the one you last picked in that project, in its Space, or one choice for every project. A project with no pick yet starts the agent you picked last.",
                    )
                    .modified(scope != default_text(NEW_SESSION_AGENT_SCOPE)),
                Some(reset_to(NEW_SESSION_AGENT_SCOPE)),
                &options,
                &scope,
                None,
                |page: &mut Self, value, _window, cx| {
                    page.save(NEW_SESSION_AGENT_SCOPE, json!(value), cx)
                },
                window,
                cx,
            ));
        }
        if should_show_setting(&section, "defaultPromptAgent", self.row_tier) {
            let description = "Choose the agent used by Git helper prompts, project board Start Work, and the default worktree first-prompt selection.";
            let prompt_options: Vec<DropdownOption> = agents
                .iter()
                .filter(|agent| {
                    agent
                        .command
                        .as_deref()
                        .is_some_and(|command| !command.trim().is_empty())
                })
                .map(|agent| {
                    let name = agent.name.trim();
                    DropdownOption::plain(
                        agent.agent_id.clone(),
                        if name.is_empty() {
                            agent.agent_id.clone()
                        } else {
                            name.to_string()
                        },
                    )
                })
                .collect();
            if prompt_options.is_empty() {
                rows.push(setting_row(
                    p,
                    "defaultPromptAgent",
                    RowSpec::new("Default Prompt Agent").description(
                        "Configure at least one CLI agent before selecting a default prompt agent.",
                    ),
                    None,
                    static_note(p, "Not available", true),
                    cx,
                ));
            } else {
                let default = default_text(DEFAULT_PROMPT_AGENT);
                let raw = values.string(DEFAULT_PROMPT_AGENT);
                let selected = if raw.trim().is_empty() {
                    default.clone()
                } else {
                    raw.trim().to_string()
                };
                let mut options = prompt_options;
                // CDXC:AgentProviders 2026-06-19-08:58 (agents.tsx): a saved default the launcher registry does not know yet shows as unavailable instead of silently reading as Codex.
                if !options.iter().any(|option| option.value == selected) {
                    options.insert(
                        0,
                        DropdownOption::plain(
                            selected.clone(),
                            format!("Unavailable ({selected})"),
                        ),
                    );
                }
                let control = if options.len() >= SEARCHABLE_SELECT_ITEMS {
                    self.dropdown(
                        p,
                        "defaultPromptAgent",
                        &options,
                        Some(&selected),
                        "",
                        true,
                        Some(SELECT_WIDTH),
                        false,
                        None,
                        |page, value, _window, cx| {
                            page.save(DEFAULT_PROMPT_AGENT, json!(value), cx)
                        },
                        window,
                        cx,
                    )
                } else {
                    let options: Vec<SettingOption> = options
                        .iter()
                        .map(|option| SettingOption {
                            label: option.label.clone(),
                            value: option.value.clone(),
                        })
                        .collect();
                    settings_select(
                        self,
                        p,
                        "defaultPromptAgent",
                        &options,
                        &selected,
                        Some(SELECT_WIDTH),
                        false,
                        None,
                        |page: &mut Self, value, _window, cx| {
                            page.save(DEFAULT_PROMPT_AGENT, json!(value), cx)
                        },
                        window,
                        cx,
                    )
                };
                rows.push(setting_row(
                    p,
                    "defaultPromptAgent",
                    RowSpec::new("Default Prompt Agent")
                        .description(description)
                        .modified(raw != default),
                    Some(reset_to(DEFAULT_PROMPT_AGENT)),
                    control,
                    cx,
                ));
            }
        }
        let options = title_generation_options();
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let title_agent = values.choice(TITLE_AGENT, &allowed);
        // CDXC:Settings 2026-11-27: Custom Title Command is a Power User Flag that stays under this
        // row, so Custom is offered only while the page's Power User Flags show (or is picked).
        let flags_shown = self
            .store
            .read(cx)
            .power_user_flags_shown(super::super::super::model::SettingsTabId::Agents);
        // CDXC:SessionTitles 2026-12-08 DECISION: a saved title agent that is switched off reads
        // "Unavailable (<name>)" with a hint under the row, as the Default Prompt Agent does,
        // instead of showing as a working choice. No hint before the agent list has loaded. The
        // row opens the new session's model picker (title_picker.rs; see CDXC:SessionTitles
        // 2026-12-08 DECISION on `TitleModelPick` in server/src/server/title_generation/title_command.rs).
        let agent_on = |value: &str| agents.iter().any(|agent| agent.agent_id == value);
        let title_agent_name = options
            .iter()
            .find(|option| option.value == title_agent)
            .map(|option| option.label.clone())
            .unwrap_or_else(|| title_agent.clone());
        let quick_tasks_off = title_agent == QUICK_TASKS_OFF;
        let title_off = title_agent != "custom"
            && !quick_tasks_off
            && !agents.is_empty()
            && !agent_on(&title_agent);
        if should_show_setting(&section, "titleGenerationAgent", self.row_tier) {
            let custom = values.string(CUSTOM_TITLE_COMMAND);
            // A retired agent's saved model and effort do not apply to the default agent.
            let (title_model, title_effort) = if values.string(TITLE_AGENT) == title_agent {
                (values.string(TITLE_MODEL), values.string(TITLE_EFFORT))
            } else {
                (String::new(), String::new())
            };
            let command = resolve_title_generation_command(&title_agent, &agents, &custom);
            let preview = title_generation_preview(
                &title_agent,
                command.as_deref(),
                &title_model,
                &title_effort,
            );
            // CDXC:SessionTitles 2026-09-09 DECISION (agents.tsx): the exact command lives in this row's info tooltip; there is no preview area.
            let summary = "The agent, model and effort Ghostex uses for small background jobs: naming sessions, Generate name, Catch me up and untitled board items.";
            let description = if quick_tasks_off {
                format!(
                    "{summary}\n\nOff: sessions keep the names their agents give them, and Generate name, Catch me up and untitled board items ask you to turn it back on."
                )
            } else {
                format!("{summary}\n\nCommand Ghostex sends:\n{preview}")
            };
            // See CDXC:SessionTitles 2026-12-09 DECISION in packages/settings-catalog/src/pages/agents.rs (the name).
            let mut spec = RowSpec::new("Quick tasks model")
                .description(description)
                .modified(
                    title_agent != default_text(TITLE_AGENT)
                        || !title_model.is_empty()
                        || !title_effort.is_empty(),
                );
            if title_off {
                spec = spec.hint(format!(
                    "{title_agent_name} is switched off. Switch it on in Agents, or pick another agent."
                ));
            }
            let reset: PageAction<Self> = Rc::new(|page: &mut AgentsTab, _window, cx| {
                for key in [TITLE_AGENT, TITLE_MODEL, TITLE_EFFORT] {
                    let default = settings_catalog()
                        .default_value(key)
                        .cloned()
                        .unwrap_or(Value::Null);
                    page.save(key, default, cx);
                }
            });
            rows.push(self.title_agent_row(
                p,
                TitleRow {
                    agent: title_agent.clone(),
                    model: title_model,
                    effort: title_effort,
                    agent_name: title_agent_name,
                    unavailable: title_off,
                    off: quick_tasks_off,
                    show_custom: flags_shown || title_agent == "custom",
                },
                spec,
                reset,
                cx,
            ));
        }
        if title_agent == "custom"
            && should_show_setting(&section, "customTitleCommand", self.row_tier)
        {
            let value = values.string(CUSTOM_TITLE_COMMAND);
            let description = if ghostex_gx_core::title_command_runs_agy(&value) {
                format!(
                    "Run this command with the title prompt on stdin. It should print only the title.\n\n{}",
                    ghostex_gx_core::TITLE_COMMAND_AGY_REFUSAL
                )
            } else {
                "Run this command with the title prompt on stdin. It should print only the title."
                    .to_string()
            };
            rows.push(text_field(
                self,
                p,
                CUSTOM_TITLE_COMMAND,
                RowSpec::new("Custom Title Command")
                    .description(description)
                    .dependent()
                    .modified(value != default_text(CUSTOM_TITLE_COMMAND)),
                Some(reset_to(CUSTOM_TITLE_COMMAND)),
                &value,
                Some("title-generator"),
                None,
                None,
                window,
                cx,
            ));
        }
        rows.extend(scope_row);
        if rows.is_empty() {
            return None;
        }
        settings_section(p, "Agent roles", None, None, rows)
    }

    /// The Defaults card below the agent list.
    pub(super) fn render_config(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let section = search.section("config");
        let values = self.store.read(cx).values();
        let mut rows: Vec<AnyElement> = Vec::new();
        if should_show_setting(&section, LEAN_CODEX_WORKERS, self.row_tier) {
            rows.push(toggle_field(
                self,
                p,
                LEAN_CODEX_WORKERS,
                RowSpec::new("Lean Codex workers")
                    .description(
                        "Codex threads a coordinator starts, and Codex sessions another session starts to report to it, run without Codex's own computer use, browser use, image generation, apps and plugins, so each request is about 12% smaller and they start faster. Sessions you start yourself keep all of them. Applies to sessions started or resumed after you change it.",
                    )
                    .keyed(&values, LEAN_CODEX_WORKERS),
                values.bool(LEAN_CODEX_WORKERS),
                cx,
            ));
        }
        // CDXC:AgentProviders 2026-11-30 DECISION in idle_compaction.rs (Q290): the size every
        // agent shares sits here, with the page's other every-agent choices; each agent's row has
        // its own that inherits it.
        if should_show_setting(&section, COMPACT_CHATS_ABOVE, self.row_tier) {
            let options = settings_catalog()
                .options(module::SETTINGS, "CLAUDE_IDLE_COMPACT_MIN_TOKENS_OPTIONS");
            let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
            let current = values.choice(COMPACT_CHATS_ABOVE, &allowed);
            rows.push(select_field(
                self,
                p,
                COMPACT_CHATS_ABOVE,
                RowSpec::new("Compact chats above")
                    .description(
                        "The size at and above which a chat counts as long, for every agent: an idle chat is compacted, and Ghostex offers to compact before sending or compacts before carrying a session on after a restart or a usage-limit reset. An agent's row can set its own size for its idle compaction; Inherit there follows this one.",
                    )
                    .keyed(&values, COMPACT_CHATS_ABOVE),
                Some(reset_key::<Self>(COMPACT_CHATS_ABOVE)),
                &options,
                &current,
                None,
                |page: &mut Self, value, _window, cx| {
                    page.save(COMPACT_CHATS_ABOVE, json!(value), cx)
                },
                window,
                cx,
            ));
        }
        if rows.is_empty() {
            return None;
        }
        settings_section(p, "Defaults", None, None, rows)
    }

    /// The Home folder card: where Main Hub's home shows, whether New Chat asks, and the
    /// folders agents started in the home folder can't read (server/src/agents/home_secret_folders.rs).
    pub(super) fn render_home_folder(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let section = search.section("homeFolder");
        let values = self.store.read(cx).values();
        let mut rows: Vec<AnyElement> = Vec::new();
        // CDXC:Settings 2026-11-14 DECISION (AGENTS.md, Q3107): only matters with Spaces on.
        let spaces_on =
            ghostex_settings_catalog::spaces::enabled_with(|key| values.value(key).as_bool());
        if spaces_on && should_show_setting(&section, SHOW_ON_ALL_SPACES, self.row_tier) {
            rows.push(toggle_field(
                self,
                p,
                SHOW_ON_ALL_SPACES,
                RowSpec::new("Show Ghostex AI on all Spaces").description(
                    "Show Ghostex AI at the top of every Space. Off, it stays at the top of the Space you moved it to.",
                ),
                values.bool(SHOW_ON_ALL_SPACES),
                cx,
            ));
        }
        if should_show_setting(&section, CONFIRM_NEW_CHAT, self.row_tier) {
            rows.push(toggle_field(
                self,
                p,
                CONFIRM_NEW_CHAT,
                RowSpec::new("Ask before New Chat").description(
                    "Ask before New Chat or Change Agent starts a new chat with Ghostex AI. Your earlier chats stay under Ghostex AI either way.",
                ),
                values.bool(CONFIRM_NEW_CHAT),
                cx,
            ));
        }
        // Shown while GBots are on.
        let gbots_on = ghostex_settings_catalog::built_in_extensions::on_with(
            ghostex_settings_catalog::built_in_extensions::GBOTS,
            |key| values.value(key).as_bool(),
        );
        if gbots_on && should_show_setting(&section, CHIEF_ADDS_GBOTS, self.row_tier) {
            rows.push(toggle_field(
                self,
                p,
                CHIEF_ADDS_GBOTS,
                RowSpec::new("Ghostex AI may add GBots on its own").description(
                    "Ghostex AI adds a GBot when a job needs one and tells you in a card you can undo. Off, it asks you before adding each one.",
                ),
                values.bool(CHIEF_ADDS_GBOTS),
                cx,
            ));
        }
        if should_show_setting(&section, HOME_SECRET_FOLDERS, self.row_tier) {
            let value = values.value(HOME_SECRET_FOLDERS);
            let default = settings_catalog()
                .default_value(HOME_SECRET_FOLDERS)
                .cloned()
                .unwrap_or(Value::Null);
            let modified = !value.is_null() && value != default;
            let found_by_search =
                section.is_searching && section.visible_keys.contains(HOME_SECRET_FOLDERS);
            rows.push(home_secret_folders_field(
                self,
                p,
                found_by_search,
                RowSpec::new("Folders agents can't read in your home folder")
                    .description(
                        "Agents Ghostex starts in your home folder are kept out of these folders and files. Claude Code's file tools and every Codex command are held to the list; Claude's shell commands and other agents are not.",
                    )
                    .modified(modified),
                modified.then(|| reset_to(HOME_SECRET_FOLDERS)),
                &value,
                window,
                cx,
            ));
        }
        if rows.is_empty() {
            return None;
        }
        settings_section(p, "Home folder", None, None, rows)
    }

    /// The Agent configs section in the Power User Flags fold at the bottom of the page: Read live
    /// status from Claude Code (CDXC:AgentHooks 2026-11-18), Use agent hooks, Tell agents
    /// about Ghostex, Claude task list and Install the hook when I turn on an agent (CDXC:Settings
    /// 2026-11-27 in packages/settings-catalog/src/pages/agents.rs).
    pub(super) fn render_agents_advanced(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let section = search.section(AGENTS_ADVANCED);
        let (values, hidden_keys) = {
            let store = self.store.read(cx);
            (store.values(), store.general_search().hidden_keys.clone())
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if should_show_setting(&section, READ_AGENT_LIVE_STATUS, None) {
            rows.push(toggle_field(
                self,
                p,
                READ_AGENT_LIVE_STATUS,
                RowSpec::new("Read live status from Claude Code").description(
                    "Claude Code sends its live model, effort, fast mode, context, cost and 5h / 7d limits only to a status line command, so the chat needs this to show them. Ghostex adds a small one to its settings: it keeps your own status line, draws nothing of its own in Claude, and does nothing outside Ghostex. It also adds the model to Codex's footer when you listed your own footer items. Off, Ghostex removes it and puts your own command back: the chat's model and effort update only after the next reply, fast mode, cost and More details stay empty, and limits show only for saved accounts.",
                ),
                values.bool(READ_AGENT_LIVE_STATUS),
                cx,
            ));
        }
        if should_show_setting(&section, USE_AGENT_HOOKS, None) {
            rows.push(toggle_field_with(
                p,
                USE_AGENT_HOOKS,
                RowSpec::new("Use agent hooks")
                    .description(
                        "Install hooks for Claude, Codex and OpenCode. Ghostex follows them without hooks, so turn this on only if it can't follow them on this computer.",
                    )
                    .keyed(&values, USE_AGENT_HOOKS),
                values.bool(USE_AGENT_HOOKS),
                Some(reset_key::<Self>(USE_AGENT_HOOKS)),
                |page: &mut Self, next, _window, cx| {
                    page.save(USE_AGENT_HOOKS, json!(next), cx);
                    page.refresh_hooks_after_switch(cx);
                },
                cx,
            ));
        }
        // These two and Install the hook when I turn on an agent joined the page's Power User Flags
        // (CDXC:Settings 2026-11-27 in packages/settings-catalog/src/pages/agents.rs).
        // CDXC:Settings 2026-11-11 DECISION:
        // User: "move settings around so things make full sense"; Q2511 ("Move all five"): Tell agents about Ghostex and Claude task list moved here from Settings > Chat, because they set what an agent is told and given when it starts, not how the chat looks or acts. Each keeps its name, key and value. Claude task list still shows only while the Session details panel is on (its `settingKeys` in official_extensions.rs).
        if should_show_setting(&section, GHOSTEX_NOTE, None) {
            rows.push(toggle_field(
                self,
                p,
                GHOSTEX_NOTE,
                RowSpec::new("Tell agents about Ghostex")
                    .description(
                        "Agent sessions Ghostex starts get a short note that they run in Ghostex: it can show Live pages, Ghostex forms and visuals in the chat, run other agents and coordinators, explain or change its own settings, and `ghostex agent-guide` explains the rest. Agents use it only when you ask for one of those things. Applies to sessions started or resumed after you change it.",
                    )
                    .keyed(&values, GHOSTEX_NOTE),
                values.bool(GHOSTEX_NOTE),
                cx,
            ));
        }
        if !hidden_keys.contains(&CLAUDE_TASK_TOOLS)
            && should_show_setting(&section, CLAUDE_TASK_TOOLS, None)
        {
            rows.push(toggle_field(
                self,
                p,
                CLAUDE_TASK_TOOLS,
                RowSpec::new("Claude task list")
                    .description(
                        "Turn on Claude's task list tools, so Claude can keep a checklist that the Session details panel shows. Recent Claude models only get them when Ghostex asks. Applies to Claude sessions started or woken after you change it.",
                    )
                    .keyed(&values, CLAUDE_TASK_TOOLS),
                values.bool(CLAUDE_TASK_TOOLS),
                cx,
            ));
        }
        if !hidden_keys.contains(&super::turn_on::AUTO_INSTALL_HOOKS)
            && should_show_setting(&section, super::turn_on::AUTO_INSTALL_HOOKS, None)
        {
            rows.push(toggle_field(
                self,
                p,
                super::turn_on::AUTO_INSTALL_HOOKS,
                RowSpec::new("Install the hook when I turn on an agent")
                    .description(
                        "Install an agent's session resume hook as soon as you turn it on, without asking.",
                    )
                    .keyed(&values, super::turn_on::AUTO_INSTALL_HOOKS),
                values.bool(super::turn_on::AUTO_INSTALL_HOOKS),
                cx,
            ));
        }
        if rows.is_empty() {
            return None;
        }
        settings_section(p, "Agent configs", None, None, rows)
    }

    /// Reads this computer's hooks again after Use agent hooks flips, so the Session resume hooks
    /// card and the agent rows don't keep their old state until Refresh. gxserver installs or
    /// removes the three agents' hooks on its next upkeep pass, a few seconds after the change
    /// (hookless_activity/hook_free_fallback.rs), so the read goes out now and twice after that.
    pub(super) fn refresh_hooks_after_switch(&mut self, cx: &mut Context<Self>) {
        if self.shown_machine.is_some() {
            // The switch is this computer's; the picked machine's hooks don't follow it.
            return;
        }
        self.request_hook_status(cx);
        cx.spawn(async move |this, cx| {
            for wait in HOOKS_SETTLE_READS {
                cx.background_executor().timer(wait).await;
                let Ok(()) = this.update(cx, |page, cx| {
                    if page.active && page.shown_machine.is_none() {
                        page.request_hook_status(cx);
                    }
                }) else {
                    return;
                };
            }
        })
        .detach();
    }
}
