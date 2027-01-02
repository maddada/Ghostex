//! The command line and settings Claude starts with.

use super::*;

/// Whether Quick Compact is on (Settings > Extensions > Beta).
pub(in crate::acp) fn background_compaction_enabled() -> bool {
    background::enabled()
}

/// Whether the user turned Quick Compact on themselves, rather than having it by default.
pub(in crate::acp) fn background_compaction_saved_on() -> bool {
    background::saved_on()
}

#[allow(clippy::too_many_arguments)]
/// CDXC:SessionChat 2026-12-03 DECISION:
/// User (build page Q5820 "faint", Q5821 ["claude"]; note: "Keep in mind all care about is native chat no need support this for terminal based"): after a reply, a Native chat shows the agent's guess at the next message as faint text in the empty chat box, Tab puts it in the box and Esc dismisses it, for Claude only (Codex would need an extra request per reply). Native Claude asks Claude Code for it with `--prompt-suggestions true`, and it arrives as a `prompt_suggestion` message after each `result`. Claude Code also drops it when the account's `promptSuggestionEnabled` setting is false, so this variable turns it on for the Claude Ghostex starts in Native chats only; Terminal-based chats are left alone.
/// Since Q5936 Ghostex's own switch decides, on or off, whatever the account's setting says
/// (CDXC:SessionChat 2026-12-03 DECISION in server/src/agents/claude_prompt_suggestions.rs).
/// SEE-ALSO: `promptSuggestion` in server/src/session_chat_options/detection.rs, packages/gx-chat-core/src/composer/next_message.rs.
pub(super) const PROMPT_SUGGESTION_ENV: &str = "CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION";

/// What starts a Native Claude: its program, flags and extra environment. The live chat and its
/// background compaction copy (driver_claude_background_compaction.rs) start from the same flags,
/// so the copy reads the same tools and settings and its summary hits the chat's prompt cache.
pub(super) struct ClaudeLaunch {
    pub(super) acp_envs: Vec<(String, String)>,
    pub(super) prog: String,
    pub(super) argv: Vec<String>,
    pub(super) prompt_suggestions: bool,
    pub(super) suggestions_on: bool,
    /// The level to enforce once Claude is up; always Ask for a `--read-only` chat.
    pub(super) explicit_approval_level: Option<AcpApprovalLevel>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn claude_launch(
    spec: &AcpAgentSpec,
    parsed: &HostArgs,
    cwd: &str,
    resume_session_id: Option<&str>,
    fork_session: bool,
    model: Option<&str>,
    effort: Option<&str>,
    read_only: bool,
    explicit_approval_level: Option<AcpApprovalLevel>,
    state: &Arc<Mutex<ClaudeState>>,
) -> Result<ClaudeLaunch, String> {
    let Some((acp_envs, prog, mut argv)) =
        build_acp_server_argv(spec, parsed.cli_command.as_deref(), &parsed.profile)
    else {
        return Err("Invalid Claude Native command.".to_string());
    };
    let explicit_approval_level = if read_only {
        Some(AcpApprovalLevel::Ask)
    } else {
        explicit_approval_level
    };
    if parsed.profile.custom_agent.is_some()
        && explicit_approval_level != Some(AcpApprovalLevel::FullAccess)
    {
        super::custom_command::keep_own_mode(
            spec.family,
            parsed.profile.custom_agent_asks,
            &mut argv,
        );
    }
    // Only pass `--permission-mode` when Ghostex is enforcing `--read-only` (`plan`) or an
    // explicit approval level (`default`, then synced to `auto` if requested). Under Keep default
    // (`explicit_approval_level == None`), omit `--permission-mode` so Claude resolves its own
    // `permissions.defaultMode` across ~/.claude/settings.json, project, local, and managed files.
    if read_only {
        argv.push("--permission-mode".to_string());
        argv.push("plan".to_string());
    } else if explicit_approval_level.is_some() {
        argv.push("--permission-mode".to_string());
        argv.push("default".to_string());
    }
    // The extra folders of the owner's own command (claude_add_dirs.rs), one flag each so the
    // next flag ends its list.
    let home = crate::resume_lookup::home_dir();
    let (add_dirs, skipped_add_dirs) = super::claude_add_dirs::resolve(
        &parsed.profile.claude_add_dirs,
        Path::new(cwd),
        home.is_absolute().then_some(home.as_path()),
    );
    for folder in &skipped_add_dirs {
        println!("\r\n[Claude Native] Skipped --add-dir {folder}: not a folder on this computer, or the whole computer or home folder.");
    }
    for folder in add_dirs {
        argv.push("--add-dir".to_string());
        argv.push(folder.to_string_lossy().into_owned());
    }
    // Synthesize Ghostex's own `--settings` JSON strictly from server-generated fields (never
    // from untrusted command strings, never containing hooks, command helpers, or allow rules).
    if let Some(settings_json) = build_ghostex_claude_settings_json(
        &parsed.profile,
        &acp_envs,
        Some(cwd),
        effort,
        false,
        true,
    ) {
        argv.push("--settings".to_string());
        argv.push(settings_json);
    }
    if let Some(prompt_file) =
        validated_ghostex_prompt_file(parsed.profile.append_system_prompt_file.as_deref())
    {
        argv.push("--append-system-prompt-file".to_string());
        argv.push(prompt_file);
    }
    if let Some(resume_id) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
        argv.extend(rewind::claude_resume_flags(state, resume_id));
        if fork_session {
            argv.push("--fork-session".to_string());
        }
    }
    if let Some(model) = model
        .map(str::trim)
        .filter(|s| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(s))
    {
        argv.push("--model".to_string());
        argv.push(model.to_string());
    }
    if let Some(effort) = effort.map(str::trim).filter(|s| !s.is_empty()) {
        argv.push("--effort".to_string());
        argv.push(effort.to_string());
    }
    let v2_coordinator = crate::coordinators::launched_as_v2_coordinator();
    if let Some(flag) =
        super::claude_chrome::native_chrome_flag(&parsed.profile, &prog, v2_coordinator)
    {
        argv.push(flag.to_string());
    }
    let suggestions_on = !crate::coordinators::launched_as_worker()
        && crate::agents::claude_prompt_suggestions::enabled();
    let prompt_suggestions =
        suggestions_on && super::claude_chrome::claude_cli_supports_prompt_suggestions(Some(&prog));
    if prompt_suggestions {
        // The value is required: a bare flag takes the next argument as its value.
        argv.push("--prompt-suggestions".to_string());
        argv.push("true".to_string());
    }
    // A coordinator's Claude starts without its own question tool or built-in subagent/workflow
    // tools: questions go to Needs you and delegated work goes to Ghostex worker threads
    // (CDXC:Coordinators 2026-12-03 & 2026-12-09 in coordinators/question_ping.rs). Coordinator v2
    // also trims the post-compaction floor via `--setting-sources user`, `--strict-mcp-config`,
    // and the slim `--tools` whitelist while preserving Ghostex connectors and `/compact` (Q1094).
    if v2_coordinator {
        if super::claude_chrome::claude_cli_supports_setting_sources(Some(&prog)) {
            argv.push("--setting-sources".to_string());
            argv.push("user".to_string());
        }
        if super::claude_chrome::claude_cli_supports_strict_mcp_config(Some(&prog)) {
            argv.push("--strict-mcp-config".to_string());
        }
        if super::claude_chrome::claude_cli_supports_tools(Some(&prog)) {
            argv.push("--tools".to_string());
            argv.push(crate::coordinators::CLAUDE_V2_COORDINATOR_TOOLS.to_string());
        }
        argv.push("--disallowedTools".to_string());
        argv.push(crate::coordinators::CLAUDE_V2_COORDINATOR_DISALLOWED_TOOLS.to_string());
    } else if crate::coordinators::launched_as_coordinator() {
        argv.push("--disallowedTools".to_string());
        argv.push(crate::coordinators::CLAUDE_COORDINATOR_DISALLOWED_TOOLS.to_string());
    }
    // Last: `--mcp-config` and `--allowedTools` each take several values.
    argv.extend(crate::connectors::native_connector_tool_args("claude"));
    argv.extend(crate::connectors::when_used_args(
        "claude",
        &parsed.profile,
        &acp_envs,
        &argv,
        Path::new(cwd),
    ));
    argv.extend(crate::acp::spec::slack_args(&parsed.profile));
    Ok(ClaudeLaunch {
        acp_envs,
        prog,
        argv,
        prompt_suggestions,
        suggestions_on,
        explicit_approval_level,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The arguments Claude starts with for a custom agent that runs `command`; `asks` is
    /// `AcpLaunchProfile::custom_agent_asks`.
    fn started(
        command: &str,
        asks: bool,
        read_only: bool,
        level: Option<AcpApprovalLevel>,
    ) -> String {
        let _store = custom_command::tests::save("custom-work", command);
        let mut args = vec!["--agent", "claude", "--custom-agent", "custom-work"];
        args.extend(asks.then_some("--custom-agent-asks"));
        let args = args.into_iter().map(str::to_string).collect::<Vec<_>>();
        let parsed = host::parse_args(&args).expect("host arguments");
        let state = ClaudeState::new(level, read_only, PathBuf::from("/"), vec![], None, None);
        claude_launch(
            crate::acp::spec::spec_for_family("claude").expect("claude"),
            &parsed,
            "/",
            None,
            false,
            None,
            None,
            read_only,
            level,
            &Arc::new(Mutex::new(state)),
        )
        .map(|launch| launch.argv.join(" "))
        .unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn a_chats_level_decides_how_a_custom_agent_starts() {
        use AcpApprovalLevel::{Ask, Auto, AutoEdits, FullAccess};
        let command = "/opt/none/work --dangerously-skip-permissions --verbose";
        for level in [None, Some(Ask), Some(AutoEdits), Some(Auto)] {
            let argv = started(command, false, false, level);
            assert!(argv.starts_with("--verbose "), "{level:?}: {argv}");
            assert!(!argv.contains("--dangerously"), "{level:?}: {argv}");
        }
        assert!(!started(command, false, true, Some(FullAccess)).contains("--dangerously"));
        // An agent that follows starts at the level of its command.
        assert!(started(command, false, false, Some(FullAccess)).contains("--dangerously"));
    }

    #[test]
    fn an_agents_own_mode_decides_how_a_custom_agent_starts() {
        for mode in ["auto", "acceptEdits"] {
            let command = format!("/opt/none/work --permission-mode {mode} --verbose");
            let argv = started(&command, true, false, None);
            assert!(argv.starts_with("--verbose "), "{argv}");
            assert!(!argv.contains("--permission-mode"), "{argv}");
            let follows = started(&command, false, false, None);
            assert!(
                follows.contains(&format!("--permission-mode {mode}")),
                "{follows}"
            );
        }
    }
}
