//! What the Agents page reads and the small rules it ports from TypeScript: the roster
//! (`hud.agents`), the hook status payload, the default agent registry, the approval-policy and
//! Chat View support checks, the Default interface options, the title-generation command preview
//! and the draft-order helpers of drag reorder.
//!
//! CDXC:AgentProviders 2026-09-28 SEE-ALSO:
//! Ported from packages/shared/sidebar-agents.ts (deleted 2026-10-01) (`getDefaultSidebarAgentById` / `ByIcon`), packages/shared/sidebar-agent-accept-all.ts (deleted 2026-10-01) (`resolveAgentAcceptAllSpec`), packages/shared/session-chat-agents.ts (`resolveSessionChatTranscriptAgent`), packages/shared/ghostex-settings/option-tables.ts (deleted 2026-10-01) (`getPreferredAgentInterfaceOverrideOptions`), packages/shared/ghostex-settings/session-title-generation.ts (deleted 2026-10-01) (`getSessionTitleGenerationCommandPreview`) and packages/core-ui/settings-modal/drag-data.ts (deleted 2026-10-01); the data tables come from the generated catalog, so only this logic must follow those files.
use super::super::super::catalog::{SettingOption, module, settings_catalog};
use ghostex_settings_catalog::permission_level::PermissionLevel;
use serde_json::Value;
use std::sync::OnceLock;

/// One agent of the roster (`SidebarAgentButton`, or a gxserver `agentRoster` entry that also
/// carries agents that are off).
#[derive(Clone, Debug, PartialEq)]
pub(in super::super) struct AgentButton {
    pub(in super::super) agent_id: String,
    pub(in super::super) name: String,
    pub(in super::super) command: Option<String>,
    pub(in super::super) icon: Option<String>,
    pub(in super::super) accept_all_mode: Option<String>,
    /// The level its new chats get whatever the computer's is, as gxserver counts its mode and its
    /// command (server/src/agents/permission_level.rs).
    pub(in super::super) permission_level: Option<PermissionLevel>,
    /// Without one: the level its new chats get where a stricter one is set.
    pub(in super::super) least_permission_level: Option<PermissionLevel>,
    /// The agent is on: it shows in the launcher, the New Thread picker and the phone.
    pub(super) enabled: bool,
    /// A built-in agent (no Delete, only off).
    pub(super) is_default: bool,
    /// The newest session with this agent, absent when it was never used.
    pub(super) last_used_at: Option<String>,
    /// A built-in agent's own name and command, for Reset to defaults.
    pub(super) default_name: Option<String>,
    pub(super) default_command: Option<String>,
    /// Turned on from another computer by settings sync (that computer's name), while it isn't used
    /// here yet: a missing CLI reads "Not installed here".
    pub(super) synced_from: Option<String>,
    /// gxserver's `terminalOnly`: the agent has no chat of its own.
    pub(in super::super) terminal_only: bool,
}

impl AgentButton {
    pub(super) fn used_before(&self) -> bool {
        self.last_used_at.is_some()
    }

    /// The row lives in the list (on, used before, or the user's own) rather than under Add an agent.
    pub(super) fn listed(&self) -> bool {
        self.enabled || self.used_before() || !self.is_default
    }
}

fn agent_button(agent: &Value, enabled: bool) -> Option<AgentButton> {
    // An agent no longer offered for new chats has no row (CDXC:AgentLauncher 2026-12-09 in
    // server/src/agents/retired.rs); an older gxserver still sends Cursor CLI's, marked so.
    if text(agent, "retiredFor").is_some_and(|to| !to.is_empty()) {
        return None;
    }
    Some(AgentButton {
        agent_id: text(agent, "agentId")?,
        name: text(agent, "name").unwrap_or_default(),
        command: text(agent, "command"),
        icon: text(agent, "icon").filter(|icon| !icon.is_empty()),
        accept_all_mode: text(agent, "acceptAllMode"),
        permission_level: text(agent, "permissionLevel")
            .and_then(|level| PermissionLevel::parse(&level)),
        least_permission_level: text(agent, "leastPermissionLevel")
            .and_then(|level| PermissionLevel::parse(&level)),
        enabled: agent
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(enabled),
        is_default: agent.get("isDefault").and_then(Value::as_bool) == Some(true),
        last_used_at: text(agent, "lastUsedAt").filter(|at| !at.is_empty()),
        default_name: text(agent, "defaultName"),
        default_command: text(agent, "defaultCommand"),
        synced_from: text(agent, "syncedFrom").filter(|from| !from.is_empty()),
        terminal_only: agent.get("terminalOnly").and_then(Value::as_bool) == Some(true),
    })
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// `useSidebarStore((state) => state.hud.agents)`: the agents that are on.
pub(in super::super) fn agents_from_hud(hud: Option<&Value>) -> Vec<AgentButton> {
    hud.and_then(|hud| hud.get("agents"))
        .and_then(Value::as_array)
        .map(|agents| {
            agents
                .iter()
                .filter_map(|agent| agent_button(agent, true))
                .collect()
        })
        .unwrap_or_default()
}

/// Every agent as the app knows it before gxserver's list is there: the ones that are on, in their
/// order, then each built-in agent that isn't. Only the list says which of those were used before,
/// and the user's own ones that are off.
pub(super) fn agents_known_first(hud: Option<&Value>) -> Vec<AgentButton> {
    // `terminalOnly` (server/src/agents/terminal_only.rs). fx and Claude (cloud) only run as a chat.
    let terminal_only = |agent_id: &str| {
        !matches!(agent_id, "fx" | "claude-cloud")
            && ghostex_settings_catalog::native_agent(agent_id).is_none()
    };
    let mut agents = agents_from_hud(hud);
    for agent in agents.iter_mut().filter(|agent| agent.is_default) {
        agent.terminal_only = terminal_only(&agent.agent_id);
        if let Some(default) = default_agent_by_id(&agent.agent_id) {
            agent.default_name = Some(default.name.clone());
            agent.default_command = Some(default.command.clone());
        }
    }
    for default in default_agents() {
        if agents
            .iter()
            .any(|agent| agent.agent_id == default.agent_id)
        {
            continue;
        }
        agents.push(AgentButton {
            agent_id: default.agent_id.clone(),
            name: default.name.clone(),
            command: Some(default.command.clone()),
            icon: Some(default.icon.clone()).filter(|icon| !icon.is_empty()),
            accept_all_mode: None,
            enabled: false,
            is_default: true,
            last_used_at: None,
            default_name: Some(default.name.clone()),
            default_command: Some(default.command.clone()),
            synced_from: None,
            terminal_only: terminal_only(&default.agent_id),
            // Only the list says these.
            permission_level: None,
            least_permission_level: None,
        });
    }
    agents
}

/// The `agentRoster` of a `readSidebarHud { includeAgentRoster }` answer: every agent, on and
/// off, in the shared order. `None` from a gxserver that predates it.
pub(super) fn roster_from_hud_answer(answer: &Value) -> Option<Vec<AgentButton>> {
    answer
        .get("agentRoster")
        .and_then(Value::as_array)
        .map(|agents| {
            agents
                .iter()
                .filter_map(|agent| agent_button(agent, false))
                .collect()
        })
}

/// "3 weeks ago" for a session time (RFC 3339).
pub(super) fn last_used_label(at: &str) -> String {
    let Ok(time) = chrono::DateTime::parse_from_rfc3339(at) else {
        return ghostex_i18n::tr("Used before").to_string();
    };
    let days = (chrono::Utc::now() - time.with_timezone(&chrono::Utc))
        .num_days()
        .max(0);
    match days {
        0 => ghostex_i18n::tr("Last used today").to_string(),
        1 => ghostex_i18n::tr("Last used yesterday").to_string(),
        2..=13 => ghostex_i18n::tr_args(
            "Last used {count} days ago",
            &[("count", &days.to_string())],
        ),
        14..=59 => ghostex_i18n::tr_args(
            "Last used {count} weeks ago",
            &[("count", &(days / 7).to_string())],
        ),
        60..=364 => ghostex_i18n::tr_args(
            "Last used {count} months ago",
            &[("count", &(days / 30).to_string())],
        ),
        _ => ghostex_i18n::tr("Last used over a year ago").to_string(),
    }
}

/// One entry of `DEFAULT_SIDEBAR_AGENTS`.
#[derive(Clone, Debug)]
pub(super) struct DefaultAgent {
    pub(super) agent_id: String,
    pub(super) name: String,
    pub(super) icon: String,
    pub(super) command: String,
}

fn parse_default_agents(value: Option<&Value>) -> Vec<DefaultAgent> {
    value
        .and_then(Value::as_array)
        .map(|agents| {
            agents
                .iter()
                .filter_map(|agent| {
                    Some(DefaultAgent {
                        agent_id: text(agent, "agentId")?,
                        name: text(agent, "name").unwrap_or_default(),
                        icon: text(agent, "icon").unwrap_or_default(),
                        command: text(agent, "command").unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `DEFAULT_SIDEBAR_AGENTS`.
pub(super) fn default_agents() -> &'static [DefaultAgent] {
    static AGENTS: OnceLock<Vec<DefaultAgent>> = OnceLock::new();
    AGENTS.get_or_init(|| {
        parse_default_agents(
            settings_catalog().module_value(module::SIDEBAR_AGENTS, "DEFAULT_SIDEBAR_AGENTS"),
        )
    })
}

/// `AGENT_HOOK_SUPPORTED_DEFAULT_AGENTS`.
pub(super) fn hook_supported_agents() -> &'static [DefaultAgent] {
    static AGENTS: OnceLock<Vec<DefaultAgent>> = OnceLock::new();
    AGENTS.get_or_init(|| {
        parse_default_agents(settings_catalog().module_value(
            module::SETTINGS_TYPES,
            "AGENT_HOOK_SUPPORTED_DEFAULT_AGENTS",
        ))
    })
}

/// `getDefaultSidebarAgentById`.
pub(super) fn default_agent_by_id(agent_id: &str) -> Option<&'static DefaultAgent> {
    let normalized = agent_id.trim().to_lowercase();
    default_agents()
        .iter()
        .find(|agent| agent.agent_id == normalized)
}

/// `getDefaultSidebarAgentByIcon`.
pub(super) fn default_agent_by_icon(icon: Option<&str>) -> Option<&'static DefaultAgent> {
    let icon = icon.filter(|icon| !icon.is_empty() && *icon != "browser")?;
    default_agents().iter().find(|agent| agent.icon == icon)
}

/// The built-in agent whose CLI `agent_id` runs: itself, except Neon Hub, which runs OpenCode's.
pub(super) fn cli_agent_of(agent_id: &str) -> &str {
    ghostex_gx_protocol::agent_presets::preset_agent_family(agent_id).unwrap_or(agent_id)
}

/// The key of an agent's own default model and effort in the settings maps.
pub(super) fn default_model_key(agent: &AgentButton) -> &str {
    let id_or_icon = if ghostex_gx_protocol::agent_presets::is_neon_hub(&agent.agent_id) {
        &agent.agent_id
    } else {
        agent.icon.as_deref().unwrap_or(&agent.agent_id)
    };
    ghostex_gx_chat_core::menus::catalog::canonical_model_family(id_or_icon)
}

/// The hook row of a roster agent: hooks are per CLI, so a launcher resolves to its default agent
/// through its icon, the mapping session creation uses (CDXC:AgentHooks 2026-08-28).
pub(super) fn hook_agent_id(agent: &AgentButton) -> Option<String> {
    let default_id = cli_agent_of(&default_agent_by_icon(agent.icon.as_deref())?.agent_id);
    hook_supported_agents()
        .iter()
        .find(|entry| entry.agent_id == default_id)
        .map(|entry| entry.agent_id.clone())
}

fn accept_all_spec_is_set(agent_id: &str) -> bool {
    settings_catalog()
        .module_value(module::SIDEBAR_AGENT_ACCEPT_ALL, "AGENT_ACCEPT_ALL_SPECS")
        .and_then(|specs| specs.get(agent_id))
        .is_some_and(|spec| !spec.is_null())
}

/// `supportsAgentAcceptAll(agentId, icon)` (`resolveAgentAcceptAllSpec(..) !== undefined`).
pub(in super::super) fn supports_accept_all(agent_id: &str, icon: Option<&str>) -> bool {
    if let Some(default_agent) = default_agent_by_id(agent_id)
        && accept_all_spec_is_set(cli_agent_of(&default_agent.agent_id))
    {
        return true;
    }
    default_agent_by_icon(icon)
        .is_some_and(|agent| accept_all_spec_is_set(cli_agent_of(&agent.agent_id)))
}

/// What an agent may do without asking, in the words of Settings > Agent Permissions: the same
/// answer as every agent (`every_agent`), or its own. Only Claude Code, Codex and Antigravity have
/// a mode of their own that asks for risky things.
///
/// CDXC:Settings 2026-12-28 DECISION:
/// User, on the Agents page layouts ("Inside the open agent, in other words than on the Agent
/// Permissions page"), picked layout A, whose rows read Ask for everything, Ask for risky things
/// and Skip permissions, with grey for "same as for every agent". They replace Use app default,
/// Keep default, Auto and Full permissions; the saved values stay the same.
pub(super) fn permission_mode_options(
    agent_id: &str,
    icon: Option<&str>,
    every_agent: &str,
) -> Vec<(SettingOption, Option<String>)> {
    use ghostex_settings_catalog::permission_level::PermissionLevel;
    let family = auto_permission_family(agent_id, icon);
    let option = |label: &str, value: &str, note: String| {
        (
            SettingOption {
                label: label.to_string(),
                value: value.to_string(),
            },
            Some(note),
        )
    };
    let mut options = vec![
        option(
            "Same for every agent",
            "inherit",
            ghostex_i18n::tr_args(
                "{level} now. Set it on Settings > Agent Permissions.",
                &[("level", &ghostex_i18n::tr(every_agent))],
            ),
        ),
        option(
            PermissionLevel::AskEverything.label(),
            "disabled",
            match family {
                Some("claude") => "Claude asks as its own permissions.defaultMode says.",
                Some("codex") => "Codex asks as its own config.toml says.",
                _ => "The agent asks the way it does by itself.",
            }
            .to_string(),
        ),
    ];
    if let Some(note) = match family {
        Some("claude") => Some("Claude's Auto mode: it asks before risky steps."),
        Some("codex") => Some("Codex's Approve for me: a second look at each risky step."),
        Some("antigravity") => Some("Antigravity's Auto mode: it asks before risky steps."),
        _ => None,
    } {
        options.push(option(
            PermissionLevel::AskRisky.label(),
            "auto",
            note.to_string(),
        ));
    }
    options.push(option(
        PermissionLevel::SkipPermissions.label(),
        "enabled",
        "The agent never asks before it edits or runs something. At your own risk.".to_string(),
    ));
    options
}

/// Canonical family for agents that offer the per-agent Auto permission mode choice (Claude Code,
/// Codex and Antigravity, including custom agents that work like them).
///
/// CDXC:AgentProviders 2026-11-25 DECISION:
/// GitHub #755: Native Antigravity started at Ask under Keep default. The user picked "add Auto for
/// Antigravity in Settings" on top of Keep default following Antigravity's own setting
/// (2e88d8005). Antigravity has its own Auto mode (approve edits and safe commands, ask before
/// irreversible actions): Native picks it from the modes `agy acp` advertises, and Terminal-based
/// launches add `agy --mode auto` (server/src/agents/accept_all.rs `apply_auto_permission_mode`),
/// never the skip-all `--dangerously-skip-permissions`, which stays Full permissions.
pub(super) fn auto_permission_family(agent_id: &str, icon: Option<&str>) -> Option<&'static str> {
    let check = |value: &str| match value.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => Some("claude"),
        "codex" | "codex-cli" => Some("codex"),
        "antigravity" | "antigravity-cli" | "agy" => Some("antigravity"),
        _ => None,
    };
    check(agent_id).or_else(|| icon.and_then(check))
}

/// `resolveSessionChatTranscriptAgent(agentId, icon) !== null` (`agentSupportsChatView`).
pub(super) fn supports_chat_view(agent_id: &str, icon: Option<&str>) -> bool {
    ghostex_gx_chat_core::extras::agents::transcript_agent([Some(agent_id), icon]).is_some()
}

/// Canonical family for agents that support Non-CLI mode (structured host instead of interactive
/// terminal CLI).
pub(super) fn non_cli_mode_family(agent_id: &str, icon: Option<&str>) -> Option<&'static str> {
    let check = |value: &str| match value.trim().to_ascii_lowercase().as_str() {
        "antigravity" | "antigravity-cli" | "agy" => Some("antigravity"),
        "claude" | "claude-code" => Some("claude"),
        "codex" | "codex-cli" => Some("codex"),
        "opencode" | "opencode-cli" | "neon-hub" | "neon" => Some("opencode"),
        "grok" | "grok-build" => Some("grok"),
        "hermes" | "hermes-agent" => Some("hermes"),
        "pi" | "pi-agent" => Some("pi"),
        "omp" | "oh-my-pi" => Some("omp"),
        "kiro" | "kiro-cli" => Some("kiro"),
        "muse" | "muse-code" => Some("muse"),
        _ => None,
    };
    check(agent_id).or_else(|| icon.and_then(check))
}

/// The two choices for Settings > Agents > Session mode (`agentSessionMode`).
///
/// CDXC:Settings 2026-12-28 DECISION in roster.rs: the picked drawing calls the row "Runs as" and
/// Native "Normal chat". The chat's own menu still says Native and Terminal-based, so each choice
/// names its word there.
pub(super) fn session_mode_options() -> Vec<(SettingOption, Option<String>)> {
    [
        (
            "Normal chat",
            "non-cli",
            "Native: Ghostex talks to the agent directly. Best for most people.",
        ),
        (
            "In the terminal",
            "agent-cli",
            "Terminal-based: runs the agent's own CLI with all its options.",
        ),
    ]
    .into_iter()
    .map(|(label, value, note)| {
        (
            SettingOption {
                label: label.to_string(),
                value: value.to_string(),
            },
            Some(note.to_string()),
        )
    })
    .collect()
}

/// `getPreferredAgentInterfaceOverrideOptions(global)`: Inherit (the global choice's label), then
/// every interface.
pub(super) fn preferred_interface_override_options(global: &str) -> Vec<SettingOption> {
    let catalog = settings_catalog();
    let options = catalog.options(module::SETTINGS, "PREFERRED_AGENT_INTERFACE_OPTIONS");
    let inherited = options
        .iter()
        .find(|option| option.value == global)
        .map(|option| option.label.clone())
        .unwrap_or_else(|| global.to_string());
    let mut all = vec![SettingOption {
        label: ghostex_i18n::tr_args("Inherit ({inherited})", &[("inherited", &inherited)]),
        value: inherit_value(),
    }];
    all.extend(options);
    all
}

/// `PREFERRED_AGENT_INTERFACE_INHERIT_VALUE`.
pub(super) fn inherit_value() -> String {
    let value =
        settings_catalog().text(module::SETTINGS, "PREFERRED_AGENT_INTERFACE_INHERIT_VALUE");
    if value.is_empty() {
        "inherit".to_string()
    } else {
        value
    }
}

/// `SESSION_TITLE_GENERATION_AGENT_OPTIONS`.
pub(in super::super) fn title_generation_options() -> Vec<SettingOption> {
    settings_catalog().options(module::SETTINGS, "SESSION_TITLE_GENERATION_AGENT_OPTIONS")
}

/// `resolveSettingsTitleGenerationCommand`.
pub(in super::super) fn resolve_title_generation_command(
    agent: &str,
    agents: &[AgentButton],
    custom_command: &str,
) -> Option<String> {
    if agent == "custom" {
        return Some(custom_command.trim().to_string());
    }
    agents
        .iter()
        .find(|candidate| candidate.agent_id == agent)
        .and_then(|candidate| candidate.command.as_deref())
        .map(|command| command.trim().to_string())
}

fn preview_command(agent: &str, command: Option<&str>) -> String {
    if let Some(configured) = command.map(str::trim).filter(|command| !command.is_empty()) {
        return configured.to_string();
    }
    match agent {
        "codex" => "codex",
        "claude" => "claude",
        "grok" => "grok",
        "pi" => "pi",
        "empryo" => "empryo",
        _ => "<custom command>",
    }
    .to_string()
}

/// The configured command with its permission-bypass, approval and sandbox flags removed, as
/// gxserver's `one_shot_text_job_command` (server/src/agents/accept_all.rs) builds the title job.
fn one_shot_text_job_command(agent: &str, command: &str) -> String {
    let (single, paired): (&[&str], &[&str]) = match agent {
        "codex" => (
            &[
                "--yolo",
                "--approve-for-me",
                "--dangerously-bypass-approvals-and-sandbox",
                "--full-auto",
            ],
            &["-a", "--ask-for-approval", "-s", "--sandbox"],
        ),
        "claude" => (
            &[
                "--dangerously-skip-permissions",
                "--allow-dangerously-skip-permissions",
            ],
            &["--permission-mode"],
        ),
        _ => return command.to_string(),
    };
    let tokens: Vec<&str> = command.split_whitespace().collect();
    let mut output: Vec<&str> = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        if single
            .iter()
            .any(|flag| token == *flag || token.starts_with(&format!("{flag}=")))
        {
            index += 1;
            continue;
        }
        if paired.contains(&token) {
            index += if index + 1 < tokens.len() { 2 } else { 1 };
            continue;
        }
        if paired
            .iter()
            .any(|flag| token.starts_with(&format!("{flag}=")))
        {
            index += 1;
            continue;
        }
        output.push(token);
        index += 1;
    }
    output.join(" ")
}

fn stdin_pipe(command: &str, prompt: &str) -> String {
    format!("printf '%s\\n' '{prompt}' | {command}")
}

/// `getSessionTitleGenerationCommandPreview(agent, { command })`, with the picked `model` and
/// `effort` in place of the background defaults (empty keeps them), as gxserver's `with_title_pick`
/// (server/src/server/title_generation/title_command.rs) runs them.
pub(in super::super) fn title_generation_preview(
    agent: &str,
    command: Option<&str>,
    model: &str,
    effort: &str,
) -> String {
    let or = |value: &str, default: &str| {
        let value = value.trim();
        if value.is_empty() {
            default.to_string()
        } else {
            value.to_string()
        }
    };
    // A command that runs agy is refused and background jobs use Claude (Q5229, CDXC:AgentProviders
    // 2026-11-27 in packages/gx-core/src/sidebar_actions/generate_title.rs).
    if command.is_some_and(ghostex_gx_core::title_command_runs_agy) {
        return format!(
            "{}\n\n{}",
            ghostex_gx_core::TITLE_COMMAND_AGY_REFUSAL,
            title_generation_preview("claude", None, "", "")
        );
    }
    let command = preview_command(agent, command);
    let read_only = one_shot_text_job_command(agent, &command);
    let prompt = settings_catalog().text(
        module::SETTINGS,
        "SESSION_TITLE_GENERATION_PROMPT_PLACEHOLDER",
    );
    let prompt = if prompt.is_empty() {
        "<prompt>".to_string()
    } else {
        prompt
    };
    match agent {
        // gxserver passes only the features the installed Codex knows (CDXC:AgentProviders
        // 2026-11-20 in server/src/agents/codex_lean.rs); a current Codex knows them all. It also
        // turns off each MCP server of that computer's config.toml, and leaves out the Claude flags
        // below an older Claude lacks (server/src/agents/lean_text_job.rs).
        "codex" => stdin_pipe(
            &format!(
                "{read_only} exec --sandbox read-only --ephemeral --skip-git-repo-check -m {} -c 'model_reasoning_effort=\"{}\"' --disable plugins --disable apps --disable remote_plugin --disable plugin_sharing --disable browser_use --disable browser_use_external --disable computer_use --disable image_generation --disable in_app_browser --disable skill_search --disable skill_mcp_dependency_install",
                or(model, "gpt-6-luna"),
                or(effort, "low")
            ),
            &prompt,
        ),
        "claude" => stdin_pipe(
            &format!(
                "{read_only} -p --permission-mode dontAsk --model {} --effort {} --no-session-persistence --strict-mcp-config --tools= --disable-slash-commands",
                or(model, "claude-haiku-5-5"),
                or(effort, "low")
            ),
            &prompt,
        ),
        "grok" => format!(
            "{command} --model {} --reasoning-effort {} --output-format plain --no-alt-screen --no-plan --no-subagents --disable-web-search --no-memory --permission-mode dontAsk --deny '*' --system-prompt-override 'You are a one-shot plain-text generator. Ignore all workspace instructions, CLAUDE.md, and AGENTS.md rules. Never call any tools or read any files. Output only the final answer with no preamble.' --max-turns 1 --single '{prompt}'",
            or(model, "grok-4.5"),
            or(effort, "low")
        ),
        "pi" => format!(
            "{command} -p --no-session --no-tools --no-context-files{} --thinking {} '{prompt}'",
            if model.trim().is_empty() {
                String::new()
            } else {
                format!(" --model {}", model.trim())
            },
            or(effort, "low")
        ),
        "empryo" => stdin_pipe(
            &format!(
                "{command} --headless --quiet --no-genome --marionette-mode none --max-steps 1"
            ),
            &prompt,
        ),
        _ => stdin_pipe(&command, &prompt),
    }
}

/// One row of the `agentHookStatus` payload (`SidebarAgentHookStatusItem`).
#[derive(Clone, Debug)]
pub(super) struct HookStatusItem {
    pub(super) agent_id: String,
    pub(super) detail: String,
    pub(super) hook_installed: bool,
    /// `installed` | `missing` | `cliMissing` | `notRequired` | `updateRequired`.
    pub(super) status: String,
    /// The agent's Session mode is Native, so its hook does not matter (`nativeMode`).
    pub(super) native_mode: bool,
}

/// `SidebarAgentHookStatusMessage`.
#[derive(Clone, Debug, Default)]
pub(super) struct HookStatus {
    pub(super) agents: Vec<HookStatusItem>,
    pub(super) error_message: Option<String>,
    pub(super) hook_state_directory: String,
}

impl HookStatus {
    pub(super) fn parse(value: &Value) -> Self {
        Self {
            agents: value
                .get("agents")
                .and_then(Value::as_array)
                .map(|agents| {
                    agents
                        .iter()
                        .filter_map(|agent| {
                            Some(HookStatusItem {
                                agent_id: text(agent, "agentId")?,
                                detail: text(agent, "detail").unwrap_or_default(),
                                hook_installed: agent.get("hookInstalled").and_then(Value::as_bool)
                                    == Some(true),
                                status: text(agent, "status").unwrap_or_default(),
                                native_mode: agent.get("nativeMode").and_then(Value::as_bool)
                                    == Some(true),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            error_message: text(value, "errorMessage").filter(|message| !message.is_empty()),
            hook_state_directory: text(value, "hookStateDirectory").unwrap_or_default(),
        }
    }

    pub(super) fn item(&self, agent_id: &str) -> Option<&HookStatusItem> {
        self.agents.iter().find(|item| item.agent_id == agent_id)
    }

    /// The rows as this computer's Session mode choices say now: gxserver marks a Native agent's
    /// row itself (server/src/agent_hooks/native_mode.rs), and this marks it the moment the
    /// choice changes, before the next status read. A missing CLI still reads `cliMissing`, as
    /// gxserver does: Native runs the same CLI.
    pub(super) fn with_session_modes(mut self, modes: &Value, legacy: &Value) -> Self {
        for item in &mut self.agents {
            if item.native_mode {
                continue;
            }
            let Some(family) = non_cli_mode_family(&item.agent_id, None) else {
                continue;
            };
            if session_mode_native(modes, legacy, family) {
                item.native_mode = true;
                if item.status != "cliMissing" {
                    item.status = "notRequired".to_string();
                }
            }
        }
        self
    }
}

/// Whether `family`'s Session mode is Native: its `agentSessionMode` entry, else the legacy
/// `agentAcpMode`, else Terminal-based (gxserver's `agent_acp_setting`, which launch reads).
pub(crate) fn session_mode_native(modes: &Value, legacy: &Value, family: &str) -> bool {
    match modes.get(family).and_then(Value::as_str) {
        Some(mode) if mode.eq_ignore_ascii_case("non-cli") => true,
        Some(_) => false,
        None => legacy.get(family).and_then(Value::as_bool) == Some(true),
    }
}

/// `hasRemovableAgentHookStatus`.
pub(super) fn hook_removable(status: Option<&HookStatusItem>) -> bool {
    status.is_some_and(|status| {
        status.hook_installed || status.status == "installed" || status.status == "updateRequired"
    })
}

/// `hasRemovableAgentHooks`.
pub(super) fn any_hook_removable(status: Option<&HookStatus>) -> bool {
    status.is_some_and(|status| {
        status.error_message.is_none()
            && status.agents.iter().any(|item| hook_removable(Some(item)))
    })
}

/// `mergeIds`: the draft order with ids that left dropped and new ones appended.
pub(super) fn merge_ids(draft: &[String], synced: &[String]) -> Vec<String> {
    let mut merged: Vec<String> = draft
        .iter()
        .filter(|id| synced.contains(id))
        .cloned()
        .collect();
    for id in synced {
        if !merged.contains(id) {
            merged.push(id.clone());
        }
    }
    merged
}

/// `reconcileDraftIds`: keep a draft order only while the synced order has not caught up.
pub(super) fn reconcile_draft_ids(
    draft: Option<&[String]>,
    synced: &[String],
) -> Option<Vec<String>> {
    let draft = draft?;
    let next = merge_ids(draft, synced);
    (next != synced).then_some(next)
}

fn base36(mut value: u128) -> String {
    let mut digits = Vec::new();
    loop {
        digits.push(std::char::from_digit((value % 36) as u32, 36).unwrap_or('0'));
        value /= 36;
        if value == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

/// `createSettingsReorderRequestId('agents')`.
pub(super) fn reorder_request_id() -> String {
    let now = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .unwrap_or_default();
    let millis = now.as_millis();
    let mut noise = (now.as_nanos() as u64) ^ 0x9e37_79b9_7f4a_7c15;
    let mut suffix = String::new();
    for _ in 0..6 {
        suffix.push(std::char::from_digit((noise % 36) as u32, 36).unwrap_or('0'));
        noise /= 36;
    }
    format!("settings-agents-{}-{suffix}", base36(millis))
}
