//! Per-agent ACP adapter specs. Adding another ACP-capable agent (such as Codex)
//! only requires registering its spec here.

use std::path::{Path, PathBuf};

/// Static capabilities and CLI bridge metadata for one ACP-capable agent family.
#[derive(Clone, Copy, Debug)]
pub struct AcpAgentSpec {
    pub family: &'static str,
    pub display_name: &'static str,
    /// Default command + arguments to start the agent's stdio ACP server.
    pub acp_argv: &'static [&'static str],
    /// Executable name used when switching in-place to the interactive CLI terminal.
    pub default_cli_bin: &'static str,
    /// Flag passed to the interactive CLI to resume the conversation id created over ACP.
    pub cli_resume_flag: &'static str,
    /// Optional flag added to the interactive CLI when accept-all permissions are enabled.
    pub cli_accept_all_flag: Option<&'static str>,
    /// Whether the Native protocol supports sending a follow-up user message while a turn is
    /// already running without cancelling the active turn.
    pub supports_mid_turn_prompt: bool,
}

const ANTIGRAVITY_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "antigravity",
    display_name: "Antigravity",
    // `--cli_dir_name ghostex-acp` keeps `agy acp` on its default `request-review` policy
    // (isolated from any `toolPermission: always-proceed` in the user's CLI settings.json) while
    // sharing the user's existing login and `~/.gemini/antigravity-cli/brain/` transcripts so
    // Ghostex's four live approval levels (Ask, Auto-edits, Auto, Full access) are authoritative.
    // The user's saved permission rules are copied into that folder (acp/antigravity_rules.rs).
    acp_argv: &["agy", "acp", "--stdio", "--cli_dir_name", "ghostex-acp"],
    default_cli_bin: "agy",
    cli_resume_flag: "--conversation",
    cli_accept_all_flag: Some("--dangerously-skip-permissions"),
    supports_mid_turn_prompt: true,
};

/// The argv Native Antigravity chats run (`agy acp ...`), for Settings > Accounts' Switch account,
/// which signs out through the same agy (accounts/usage_only/antigravity.rs).
pub(crate) fn antigravity_acp_argv() -> &'static [&'static str] {
    ANTIGRAVITY_SPEC.acp_argv
}

const CLAUDE_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "claude",
    display_name: "Claude Code",
    // Native bidirectional stream-json control protocol with stdio permission routing.
    // `--permission-mode` is added by `driver_claude/` only when Ghostex enforces an explicit
    // approval level or `--read-only`; omitting it under Keep default lets Claude resolve its own
    // `permissions.defaultMode` across user, project, local, and managed settings.
    acp_argv: &[
        "claude",
        "--output-format",
        "stream-json",
        "--verbose",
        "--input-format",
        "stream-json",
        "--permission-prompt-tool=stdio",
        "--include-partial-messages",
    ],
    default_cli_bin: "claude",
    cli_resume_flag: "--resume",
    cli_accept_all_flag: Some("--dangerously-skip-permissions"),
    supports_mid_turn_prompt: true,
};

const CODEX_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "codex",
    display_name: "Codex",
    // Native Codex app-server JSON-RPC over stdio.
    acp_argv: &[
        "codex",
        "app-server",
        "--stdio",
        "-c",
        "thread_unload_delay_secs=0",
    ],
    default_cli_bin: "codex",
    cli_resume_flag: "resume",
    cli_accept_all_flag: Some("--dangerously-bypass-approvals-and-sandbox"),
    supports_mid_turn_prompt: true,
};

const OPENCODE_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "opencode",
    display_name: "OpenCode",
    // Native OpenCode 2 local HTTP+SSE server (`opencode serve`).
    acp_argv: &["opencode", "serve"],
    default_cli_bin: "opencode",
    cli_resume_flag: "--session",
    cli_accept_all_flag: Some("--auto"),
    supports_mid_turn_prompt: true,
};

const GROK_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "grok",
    display_name: "Grok Build",
    // Native Grok CLI ACP server over stdio with xAI extensions (`driver_grok`).
    acp_argv: &["grok", "--permission-mode", "default", "agent", "stdio"],
    default_cli_bin: "grok",
    cli_resume_flag: "-r",
    cli_accept_all_flag: Some("--always-approve"),
    supports_mid_turn_prompt: true,
};

const HERMES_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "hermes",
    display_name: "Hermes Agent",
    // Native Hermes ACP server over stdio, sharing the Hermes profile gateway and state.db.
    acp_argv: &["hermes", "acp"],
    default_cli_bin: "hermes",
    cli_resume_flag: "--resume",
    cli_accept_all_flag: Some("--yolo"),
    supports_mid_turn_prompt: true,
};

const PI_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "pi",
    display_name: "Pi Agent",
    // Native Pi RPC JSONL protocol over stdio (`driver_pi`).
    acp_argv: &["pi", "--mode", "rpc"],
    default_cli_bin: "pi",
    cli_resume_flag: "--session",
    cli_accept_all_flag: None,
    supports_mid_turn_prompt: true,
};

const OMP_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "omp",
    display_name: "OMP",
    // Native OMP ACP server over stdio (`omp acp`).
    acp_argv: &["omp", "acp"],
    default_cli_bin: "omp",
    cli_resume_flag: "--session",
    cli_accept_all_flag: None,
    supports_mid_turn_prompt: true,
};

const KIRO_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "kiro",
    display_name: "Kiro CLI",
    // Kiro's V3 engine over ACP (its default engine speaks a v2 server); `--auth-method=cli`
    // keeps the access tokens inside Kiro. Model, effort, agent and autopilot are session config
    // options (`family_options.rs`).
    acp_argv: &["kiro-cli", "acp", "--agent-engine=v3", "--auth-method=cli"],
    default_cli_bin: "kiro-cli",
    cli_resume_flag: "--resume-id",
    cli_accept_all_flag: Some("--trust-all-tools"),
    // Kiro joins a follow-up to the running turn after its current step.
    supports_mid_turn_prompt: true,
};

const FX_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "fx",
    display_name: "fx",
    // fx 0.0.13+ ACP server over stdio.
    acp_argv: &["fx", "acp"],
    default_cli_bin: "fx",
    cli_resume_flag: "",
    cli_accept_all_flag: None,
    // A second `session/prompt` stops fx's running turn, so follow-ups wait for it to end.
    supports_mid_turn_prompt: false,
};

const MUSE_SPEC: AcpAgentSpec = AcpAgentSpec {
    family: "muse",
    display_name: "Muse Code",
    // Native Muse Session Protocol (MSP, JSON-RPC 2.0) over stdio (`driver_muse`).
    acp_argv: &["muse", "serve"],
    default_cli_bin: "muse",
    // `muse resume <session id>` reopens a conversation in Muse Code's own terminal UI.
    cli_resume_flag: "resume",
    // Skips Muse Code's approval prompts but keeps its sandbox (`--yolo` would drop both).
    cli_accept_all_flag: Some("--disable-approval"),
    // MSP joins a message sent mid-turn to the running turn (`ifBusy: "steer"`).
    supports_mid_turn_prompt: true,
};

pub fn spec_for_family(family: &str) -> Option<&'static AcpAgentSpec> {
    let family = ghostex_gx_protocol::agent_presets::agent_cli_family(family);
    match family.trim().to_ascii_lowercase().as_str() {
        "kiro" | "kiro-cli" => Some(&KIRO_SPEC),
        "fx" => Some(&FX_SPEC),
        "antigravity" | "antigravity-cli" | "agy" => Some(&ANTIGRAVITY_SPEC),
        "claude" | "claude-code" => Some(&CLAUDE_SPEC),
        "codex" | "codex-cli" => Some(&CODEX_SPEC),
        "opencode" | "opencode-cli" => Some(&OPENCODE_SPEC),
        "grok" | "grok-build" => Some(&GROK_SPEC),
        "hermes" | "hermes-agent" => Some(&HERMES_SPEC),
        "pi" | "pi-agent" => Some(&PI_SPEC),
        "omp" | "oh-my-pi" => Some(&OMP_SPEC),
        "muse" | "muse-code" => Some(&MUSE_SPEC),
        other => super::local_command::spec_for(other),
    }
}

/// Resolve the local plain-text transcript path for an ACP session when the agent
/// writes one alongside its encrypted/internal conversation store.
pub fn transcript_path_for_session(family: &str, native_session_id: &str) -> Option<PathBuf> {
    if native_session_id.trim().is_empty() {
        return None;
    }
    if super::acp_mirror::uses_ghostex_mirror(family) {
        return super::acp_mirror::mirror_path(native_session_id);
    }
    match family {
        "antigravity" => {
            if !crate::session_chat_antigravity_mirror::is_safe_antigravity_session_id(
                native_session_id,
            ) {
                return None;
            }
            let logs = crate::session_chat_antigravity_mirror::antigravity_app_data_dir_for(
                native_session_id,
            )
            .join("brain")
            .join(native_session_id)
            .join(".system_generated")
            .join("logs");
            let full = logs.join("transcript_full.jsonl");
            if full.is_file() {
                return Some(full);
            }
            let plain = logs.join("transcript.jsonl");
            if plain.is_file() {
                return Some(plain);
            }
            // Return the expected path so the follower binds as soon as the first step lands.
            Some(full)
        }
        "claude" => crate::session_chat_paths::resolve_session_chat_transcript_path(
            crate::session_chat::SessionChatTranscriptAgent::Claude,
            Some(native_session_id),
            None,
        ),
        "codex" => crate::session_chat_paths::resolve_session_chat_transcript_path(
            crate::session_chat::SessionChatTranscriptAgent::Codex,
            Some(native_session_id),
            None,
        ),
        "opencode" => crate::session_chat_opencode::safe_id(native_session_id)
            .then(|| super::driver_opencode::mirror_path(native_session_id)),
        "grok" => crate::session_chat_paths::resolve_session_chat_transcript_path(
            crate::session_chat::SessionChatTranscriptAgent::Grok,
            Some(native_session_id),
            None,
        ),
        "hermes" => super::hermes::expected_transcript_mirror_path(native_session_id),
        "cursor" => super::cursor_history::cursor_native_transcript_path(native_session_id)
            .filter(|p| p.is_file())
            .or_else(|| {
                crate::session_chat_paths::resolve_session_chat_transcript_path(
                    crate::session_chat::SessionChatTranscriptAgent::Cursor,
                    Some(native_session_id),
                    None,
                )
            })
            .or_else(|| super::cursor_history::cursor_native_transcript_path(native_session_id)),
        "pi" | "omp" => crate::session_chat_paths::resolve_session_chat_transcript_path(
            crate::session_chat::SessionChatTranscriptAgent::Pi,
            Some(native_session_id),
            None,
        ),
        "muse" => super::driver_muse::mirror::is_safe_session_id(native_session_id)
            .then(|| super::driver_muse::mirror::mirror_path(native_session_id)),
        _ => None,
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn shell_single_quote(value: &str) -> String {
    if !value.is_empty()
        && value.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'_' | b'-' | b'.' | b'/' | b':' | b'=' | b'@' | b'+')
        })
    {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn quote_acp_launch_arg(value: &str, windows: bool) -> String {
    if windows {
        crate::platform::shell::powershell_native_arg(value)
    } else {
        shell_single_quote(value)
    }
}

/// Validated `cswap` / `xswap` account wrapper extracted from Ghostex's account launch command
/// (never carrying arbitrary flags or leading environment assignments).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AcpAccountWrapper {
    pub bin: String,
    pub slot: String,
    pub require_session: bool,
}

/// Server-generated structured launch profile for `ghostex acp-host`. Native launches of the
/// built-in agents build the agent subprocess argv from these Ghostex-owned fields and Ghostex's
/// own settings, not from flags or leading env vars in a user- or agent-supplied command string.
/// Four things are read out of the owner's saved command, by name and nothing else: a bypass
/// flag as the Full permissions choice (`owner_command_requests_full_access`), Claude's
/// `--add-dir` folders (`claude_add_dirs`, acp/claude_add_dirs.rs), Claude's leading
/// `CLAUDE_CONFIG_DIR=` (`claude_config_dir`, acp/claude_config_dir.rs) and Kiro's `--agent`
/// (`kiro_agent`). A saved local ACP agent (`acp-<id>`) is the exception: its whole command,
/// variables included, is the agent, run from the ACP store (acp/local_command.rs). Only the
/// user's own devices can save any of these (`approval::command_widens_agent_reach`,
/// server/src/server/security_gates/acp_agent_commands.rs).
#[derive(Clone, Debug, Default)]
pub struct AcpLaunchProfile {
    pub account_wrapper: Option<AcpAccountWrapper>,
    pub hub_id: Option<String>,
    pub connector_envs: Vec<(String, String)>,
    pub append_system_prompt_file: Option<String>,
    pub developer_instructions: Option<String>,
    pub gbot_chat: bool,
    /// The source session qualifies for the bundled gateway on a switch to Terminal.
    pub full_gbot_connectors: bool,
    pub gbot_api_chat: bool,
    pub gbot_computer_use_off: bool,
    pub lean_worker: bool,
    /// Settings > Agents > Claude Code > Claude in Chrome is on (`--chrome`, claude_chrome.rs).
    pub claude_chrome: bool,
    /// That setting is off (`--no-chrome`), whatever the account's own default.
    pub claude_chrome_off: bool,
    pub hermes_profile: Option<String>,
    /// The Kiro agent a Native Kiro session runs (`--agent <name>` in the owner's Kiro command).
    pub kiro_agent: Option<String>,
    /// The folders `--add-dir` names in the owner's Claude command, as typed (claude_add_dirs.rs).
    pub claude_add_dirs: Vec<String>,
    /// The project's extra folders (server/src/agents/extra_folders.rs): writable roots for every
    /// agent, and Claude's own `--add-dir` as well.
    pub project_extra_folders: Vec<String>,
    /// The `CLAUDE_CONFIG_DIR` in front of the owner's Claude command, as typed
    /// (claude_config_dir.rs).
    pub claude_config_dir: Option<String>,
    /// The custom agent whose own saved Command the host runs (acp/custom_command.rs).
    pub custom_agent: Option<String>,
    /// That agent, or the chat's own launch, is set to Ask for everything; false for one that
    /// follows this computer's or its project's level.
    pub custom_agent_asks: bool,
    /// The chat itself names Ask (its Mode menu, a GBot's own level), told by gxserver with the
    /// switch to Terminal-based; false for a chat that only follows.
    pub chat_asks: bool,
}

/// Build the `ghostex acp-host` launch command with Ghostex's server-generated structured profile.
///
/// CDXC:AgentProviders 2026-11-24 WHY: `_cli_command` (the session's terminal-mode command) is no
/// longer written as `--cli-command`. acp-host has ignored its value since the ACP account-wrapper
/// fix (`build_acp_server_argv` and `build_cli_switch_argv_with_options` take `_cli_command`), so
/// it only repeated `--model`/`--effort` and carried the terminal's `--dangerously-skip-permissions`
/// into an Ask session's stored command, where `command_has_accept_all_flag` read the session as
/// having run with accept-all (restore and launch-settings gates refused it from other devices).
/// The approval level a Native session runs at is `--approval-level` alone.
#[allow(clippy::too_many_arguments)]
pub fn build_acp_host_launch_command_with_profile(
    family: &str,
    _cli_command: Option<&str>,
    resume_session_id: Option<&str>,
    approval_level: Option<super::AcpApprovalLevel>,
    writable_roots: &[String],
    model: Option<&str>,
    effort: Option<&str>,
    fork_session: bool,
    read_only: bool,
    profile: &AcpLaunchProfile,
) -> String {
    build_acp_host_launch_command_for_platform(
        family,
        resume_session_id,
        approval_level,
        writable_roots,
        model,
        effort,
        fork_session,
        read_only,
        profile,
        cfg!(windows),
    )
}

#[allow(clippy::too_many_arguments)]
fn build_acp_host_launch_command_for_platform(
    family: &str,
    resume_session_id: Option<&str>,
    approval_level: Option<super::AcpApprovalLevel>,
    writable_roots: &[String],
    model: Option<&str>,
    effort: Option<&str>,
    fork_session: bool,
    read_only: bool,
    profile: &AcpLaunchProfile,
    windows: bool,
) -> String {
    let mut parts = if windows {
        vec![
            "& $(if ($env:GHOSTEX_CLI_EXECUTABLE) { $env:GHOSTEX_CLI_EXECUTABLE } else { 'ghostex' })"
                .to_string(),
            "acp-host".to_string(),
            "--agent".to_string(),
            quote_acp_launch_arg(family, true),
        ]
    } else {
        vec![
            "\"${GHOSTEX_CLI_EXECUTABLE:-ghostex}\"".to_string(),
            "acp-host".to_string(),
            "--agent".to_string(),
            quote_acp_launch_arg(family, false),
        ]
    };
    if let Some(id) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--resume".to_string());
        parts.push(quote_acp_launch_arg(id, windows));
        if fork_session {
            parts.push("--fork-session".to_string());
        }
    }
    if read_only {
        parts.push("--read-only".to_string());
    }
    if let Some(level) = approval_level {
        parts.push("--approval-level".to_string());
        parts.push(quote_acp_launch_arg(level.as_str(), windows));
    }
    let mut roots: Vec<&str> = writable_roots
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    for folder in profile.project_extra_folders.iter().map(|f| f.trim()) {
        if !folder.is_empty() && !roots.contains(&folder) {
            roots.push(folder);
        }
    }
    for root in roots {
        parts.push("--writable-root".to_string());
        parts.push(quote_acp_launch_arg(root, windows));
    }
    if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--model".to_string());
        parts.push(quote_acp_launch_arg(m, windows));
    }
    if let Some(e) = effort.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--effort".to_string());
        parts.push(quote_acp_launch_arg(e, windows));
    }
    if let Some(wrapper) = profile.account_wrapper.as_ref() {
        if is_valid_account_wrapper(family, wrapper) {
            parts.push("--account-wrapper-slot".to_string());
            parts.push(quote_acp_launch_arg(&wrapper.slot, windows));
            if family == "claude" && wrapper.require_session {
                parts.push("--account-require-session".into());
            }
        }
    }
    if let Some(hub_id) = profile
        .hub_id
        .as_deref()
        .map(str::trim)
        .filter(|id| is_safe_hub_id(id))
    {
        parts.push("--hub-id".to_string());
        parts.push(quote_acp_launch_arg(hub_id, windows));
    }
    for (k, v) in &profile.connector_envs {
        // The mark of the workspace's Slack goes no further than the host (`slack_args`).
        if is_allowed_connector_env_key(k) || k == crate::connectors::CLAUDE_SLACK_ENV {
            parts.push("--connector-env".to_string());
            parts.push(quote_acp_launch_arg(&format!("{k}={v}"), windows));
        }
    }
    if let Some(path) = profile
        .append_system_prompt_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push("--append-system-prompt-file".to_string());
        parts.push(quote_acp_launch_arg(path, windows));
    }
    if let Some(instr) = profile
        .developer_instructions
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        // Keep the `ghostex acp-host` launch line strictly single-line (no control chars like
        // `\n`) so account switches (`account_switch_resume_command`) and raw shell writes never
        // reject or split multiline Codex developer instructions.
        if instr.chars().any(char::is_control) {
            if let Ok(encoded) = serde_json::to_string(instr) {
                parts.push("--developer-instructions-json".to_string());
                parts.push(quote_acp_launch_arg(&encoded, windows));
            }
        } else {
            parts.push("--developer-instructions".to_string());
            parts.push(quote_acp_launch_arg(instr, windows));
        }
    }
    if profile.gbot_chat {
        parts.push("--gbot-chat".to_string());
    }
    if profile.full_gbot_connectors {
        parts.push("--full-gbot-connectors".to_string());
    }
    if profile.gbot_api_chat {
        parts.push(super::GBOT_API_CHAT_FLAG.to_string());
    }
    if profile.gbot_computer_use_off {
        parts.push("--gbot-computer-use-off".to_string());
    }
    if profile.lean_worker {
        parts.push("--lean-worker".to_string());
    }
    if family == "claude" && profile.claude_chrome {
        parts.push("--chrome".to_string());
    } else if family == "claude" && profile.claude_chrome_off {
        parts.push("--no-chrome".to_string());
    }
    if let Some(hermes_profile) = profile
        .hermes_profile
        .as_deref()
        .map(str::trim)
        .filter(|p| super::hermes::is_valid_hermes_profile(p))
    {
        parts.push("--hermes-profile".to_string());
        parts.push(quote_acp_launch_arg(hermes_profile, windows));
    }
    if let Some(agent) = profile
        .kiro_agent
        .as_deref()
        .map(str::trim)
        .filter(|a| family == "kiro" && super::family_options::is_valid_kiro_agent_name(a))
    {
        parts.push("--kiro-agent".to_string());
        parts.push(quote_acp_launch_arg(agent, windows));
    }
    if family == "claude" {
        let mut add_dirs: Vec<&String> = profile.claude_add_dirs.iter().collect();
        for folder in &profile.project_extra_folders {
            if !add_dirs.contains(&folder) {
                add_dirs.push(folder);
            }
        }
        for folder in add_dirs {
            parts.push("--add-dir".to_string());
            parts.push(quote_acp_launch_arg(folder, windows));
        }
        if let Some(folder) = profile
            .claude_config_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push("--claude-config-dir".to_string());
            parts.push(quote_acp_launch_arg(folder, windows));
        }
    }
    if let Some(id) = profile
        .custom_agent
        .as_deref()
        .filter(|id| super::custom_command::is_valid_custom_agent_id(id))
    {
        parts.push("--custom-agent".to_string());
        parts.push(quote_acp_launch_arg(id, windows));
        if profile.custom_agent_asks {
            parts.push("--custom-agent-asks".to_string());
        }
    }
    parts.join(" ")
}

/// Apply the chat's own Ask to the host lines in a saved start, including a restore's fallback.
/// Match the fixed header emitted above, before any model, folder or instruction arguments.
pub(crate) fn asking_host_launch(text: &str) -> String {
    static HEADER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        // One host per line, or per & { ... } block on PowerShell. The restore banner
        // quotes the same command for display, doubling single quotes on PowerShell.
        let word = r#"(?:''[^'\r\n]+''|'[^'\r\n]+'|"[^"\r\n]+"|[^\s'";]+)"#;
        regex::Regex::new(&format!(
            r"(?m)((?:^|& \{{ )[^\r\n]*? acp-host --agent {word}(?: --resume {word})?(?: --fork-session)?(?: --read-only)?)(?: --approval-level {word}| --accept-all)?"
        ))
        .expect("Native host command header")
    });
    HEADER
        .replace_all(text, "${1} --approval-level ask")
        .into_owned()
}

/// Shell-aware tokenizer for a stored CLI command line (handles single/double quotes, escaped
/// spaces on POSIX, PowerShell doubled quotes and statement separators, Windows CRT backslash
/// rules before double quotes, and preserves Windows paths with spaces).
pub(crate) fn tokenize_cli_command(command: &str) -> Vec<String> {
    tokenize_cli_command_for_platform(command, cfg!(windows))
}

fn tokenize_cli_command_for_platform(command: &str, is_windows: bool) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut chars = command.trim().chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                in_token = true;
                while let Some(inner) = chars.next() {
                    if inner == '\'' {
                        // PowerShell escapes a literal single quote inside '...' by doubling it (`''`),
                        // whereas POSIX closes and reopens; if the next char is also `'` and the
                        // token looks PowerShell-quoted (on Windows), emit one `'`.
                        if is_windows && chars.peek() == Some(&'\'') {
                            chars.next();
                            current.push('\'');
                        } else {
                            break;
                        }
                    } else {
                        current.push(inner);
                    }
                }
            }
            '"' => {
                in_token = true;
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => {
                            if is_windows && chars.peek() == Some(&'"') {
                                chars.next();
                                current.push('"');
                            } else {
                                break;
                            }
                        }
                        '\\' if is_windows => {
                            // Windows CRT CommandLineToArgvW rule: 2n backslashes before `"` emit n
                            // backslashes and close the quote; 2n+1 backslashes before `"` emit n
                            // backslashes and a literal `"`; backslashes not before `"` are literal.
                            let mut backslashes = 1usize;
                            while chars.peek() == Some(&'\\') {
                                chars.next();
                                backslashes += 1;
                            }
                            if chars.peek() == Some(&'"') {
                                for _ in 0..(backslashes / 2) {
                                    current.push('\\');
                                }
                                if backslashes % 2 == 1 {
                                    chars.next();
                                    current.push('"');
                                }
                            } else {
                                for _ in 0..backslashes {
                                    current.push('\\');
                                }
                            }
                        }
                        '\\' => match chars.peek().copied() {
                            Some(esc @ ('"' | '\\' | '$' | '`')) => {
                                chars.next();
                                current.push(esc);
                            }
                            _ => current.push('\\'),
                        },
                        other => current.push(other),
                    }
                }
            }
            '\\' if !is_windows => {
                in_token = true;
                if let Some(escaped) = chars.next() {
                    current.push(escaped);
                } else {
                    current.push('\\');
                }
            }
            ';' if is_windows => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
                tokens.push(";".to_string());
            }
            ch if ch.is_whitespace() => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            other => {
                in_token = true;
                current.push(other);
            }
        }
    }
    if in_token {
        tokens.push(current);
    }
    // Drop a leading PowerShell call operator (`& 'C:\Program Files\...\agy.exe'`).
    if tokens.len() >= 2 && tokens[0] == "&" {
        tokens.remove(0);
    }
    tokens
}

fn is_valid_env_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn strip_ps_env_prefix(token: &str) -> Option<&str> {
    if token
        .as_bytes()
        .get(..5)
        .is_some_and(|head| head.eq_ignore_ascii_case(b"$env:"))
    {
        token.get(5..).filter(|rest| !rest.is_empty())
    } else {
        None
    }
}

pub(crate) fn split_leading_env_assignments(
    tokens: Vec<String>,
) -> (Vec<(String, String)>, Vec<String>) {
    let mut envs = Vec::new();
    let mut idx = 0;
    let mut saw_env_cmd = false;

    while idx < tokens.len() {
        let token = &tokens[idx];

        if token == ";" {
            idx += 1;
            continue;
        }

        // PowerShell `$env:KEY=VAL` (with optional trailing `;` or spaces around `=`).
        if let Some(rest) = strip_ps_env_prefix(token) {
            if let Some((k, v)) = rest.split_once('=') {
                if is_valid_env_name(k) {
                    let val = v.strip_suffix(';').unwrap_or(v);
                    envs.push((k.to_string(), val.to_string()));
                    idx += 1;
                    continue;
                }
            } else if is_valid_env_name(rest) && idx + 1 < tokens.len() {
                if tokens[idx + 1] == "=" && idx + 2 < tokens.len() {
                    let val = tokens[idx + 2]
                        .strip_suffix(';')
                        .unwrap_or(&tokens[idx + 2]);
                    envs.push((rest.to_string(), val.to_string()));
                    idx += 3;
                    continue;
                }
                if let Some(after_eq) = tokens[idx + 1].strip_prefix('=') {
                    let val = after_eq.strip_suffix(';').unwrap_or(after_eq);
                    envs.push((rest.to_string(), val.to_string()));
                    idx += 2;
                    continue;
                }
            }
            break;
        }

        // POSIX `KEY=VAL` assignment.
        if let Some((k, v)) = token.split_once('=') {
            if is_valid_env_name(k) {
                envs.push((k.to_string(), v.to_string()));
                idx += 1;
                continue;
            }
        }

        // POSIX `env` / `/usr/bin/env` wrapper (with optional `--`) when followed by a target.
        if !saw_env_cmd && (token == "env" || token == "/usr/bin/env") && idx + 1 < tokens.len() {
            saw_env_cmd = true;
            idx += 1;
            if idx < tokens.len() && tokens[idx] == "--" && idx + 1 < tokens.len() {
                idx += 1;
            }
            continue;
        }

        break;
    }

    // Drop a PowerShell call operator `&` that followed leading `$env:` assignments.
    if idx + 1 < tokens.len() && tokens[idx] == "&" {
        idx += 1;
    }

    (envs, tokens[idx..].to_vec())
}

pub(crate) fn is_safe_hub_id(id: &str) -> bool {
    let trimmed = id.trim();
    !trimmed.is_empty()
        && !trimmed.contains("..")
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub(crate) fn is_allowed_connector_env_key(key: &str) -> bool {
    matches!(
        key,
        "GH_CONFIG_DIR"
            | "GOOGLE_WORKSPACE_CLI_CONFIG_DIR"
            | "GWS_CONFIG_DIR"
            | "GWS_CREDENTIALS_FILE"
    ) || key.starts_with("GH_CONFIG_")
        || key.starts_with("GWS_")
        || key.starts_with("GOOGLE_WORKSPACE_")
}

/// The flags that give a Claude chat its workspace's Slack (connectors/claude_slack/).
pub(crate) fn slack_args(profile: &AcpLaunchProfile) -> Vec<String> {
    profile
        .connector_envs
        .iter()
        .find(|(key, _)| key == crate::connectors::CLAUDE_SLACK_ENV)
        .map(|(_, workspace)| crate::connectors::claude_slack_args(workspace))
        .unwrap_or_default()
}

pub(crate) fn is_valid_account_wrapper_slot(slot: &str) -> bool {
    !slot.is_empty()
        && slot
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && !slot.contains("..")
        && slot
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub(crate) fn account_wrapper_helper_name(family: &str) -> Option<&'static str> {
    match family {
        "claude" => Some("cswap"),
        "codex" => Some("xswap"),
        // An account of Grok Build is a folder (accounts/grok_homes.rs), not another program.
        "grok" => Some("grok"),
        _ => None,
    }
}

/// Resolve Ghostex's installed `cswap` or `xswap` executable strictly from Ghostex's own accounts
/// helper (never from a caller-supplied command path). Falls back to the bare helper name on PATH.
pub(crate) fn resolve_account_wrapper_executable(family: &str) -> Option<String> {
    let helper = account_wrapper_helper_name(family)?;
    let resolved = match crate::accounts::launch::home() {
        Ok(home) => crate::accounts::helpers::executable(&home, helper),
        Err(_) => {
            if helper == "cswap" {
                crate::accounts::claude_swap_switch::wait_for_switch();
            }
            crate::platform::live_path::find(helper, &[])
        }
    }
    .map(|p| p.to_string_lossy().to_string())
    .unwrap_or_else(|| helper.to_string());
    Some(resolved)
}

/// How many leading words of a command are Ghostex's own account wrapper for the family
/// (`<path/>cswap|xswap run <slot> [--share-history|--no-share-history [--require-session]] --`, as accounts/launch.rs writes an
/// account's command); 0 when the command does not start with one.
///
/// CDXC:NativeApprovals 2026-12-10 WHY:
/// A Native Claude chat ("Maestro PM") showed "Custom flags ignored" naming `cswap run 3 --share-history --`: its saved command was an account's command Ghostex itself wrote, and the card read the wrapper as a custom binary and flags. Native runs a chat on its own account (`account_wrapper_from_ghostex_account`), so the wrapper is never a user's flag; only the CLI words after `--` are checked.
pub(crate) fn account_wrapper_width<S: AsRef<str>>(family: &str, words: &[S]) -> usize {
    let Some(helper) = account_wrapper_helper_name(family).filter(|_| family != "grok") else {
        return 0;
    };
    let word = |at: usize| words.get(at).map(|w| w.as_ref());
    let Some(first) = word(0) else {
        return 0;
    };
    let base = first
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(first)
        .to_ascii_lowercase();
    if base != helper && base != format!("{helper}.exe") {
        return 0;
    }
    if word(1) != Some("run") || !word(2).is_some_and(is_valid_account_wrapper_slot) {
        return 0;
    }
    let mut at = 3;
    if matches!(word(at), Some("--share-history" | "--no-share-history")) {
        at += 1;
    }
    if family == "claude"
        && word(at - 1) == Some("--no-share-history")
        && word(at) == Some("--require-session")
    {
        at += 1;
    }
    if word(at) != Some("--") {
        return 0;
    }
    at + 1
}

/// The folder a Native Grok chat's account runs in, or why it can't run there: `None` for a chat
/// on no account.
pub(super) fn grok_account_folder(
    family: &str,
    profile: &AcpLaunchProfile,
) -> Option<Result<String, String>> {
    let wrapper = profile
        .account_wrapper
        .as_ref()
        .filter(|w| family == "grok" && is_valid_account_wrapper(family, w))?;
    Some(
        crate::accounts::grok_homes::native_folder(&wrapper.slot)
            .map(|folder| folder.to_string_lossy().into_owned()),
    )
}

pub(crate) fn is_valid_account_wrapper(family: &str, wrapper: &AcpAccountWrapper) -> bool {
    matches!(family, "claude" | "codex" | "grok") && is_valid_account_wrapper_slot(&wrapper.slot)
}

/// Derive a validated `AcpAccountWrapper` strictly from Ghostex's own server-side account state
/// (`account_command` produced by `accounts::launch::apply_new_session` / `runtimeSettings.accountCommand`,
/// or `runtimeSettings.accountSlot`) and resolve the helper executable through `accounts::helpers::executable`.
/// NEVER parses an untrusted `agentCommand` or `cli_command`.
pub(crate) fn account_wrapper_from_ghostex_account(
    family: &str,
    runtime_settings: Option<&serde_json::Map<String, serde_json::Value>>,
    account_command: Option<&str>,
) -> Option<AcpAccountWrapper> {
    let expected_helper = match family {
        "claude" => "cswap",
        "codex" => "xswap",
        "grok" => {
            let runtime = runtime_settings?;
            // The number stays behind when a chat goes back to the computer's own sign-in.
            runtime.get("accountId")?.as_str()?;
            let slot = runtime.get("accountSlot")?.as_str()?.trim();
            return is_valid_account_wrapper_slot(slot).then(|| AcpAccountWrapper {
                bin: "grok".to_string(),
                require_session: false,
                slot: slot.to_string(),
            });
        }
        _ => return None,
    };
    let mut require_session = false;
    let slot_from_cmd = account_command
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|cmd| {
            let tokens = tokenize_cli_command(cmd);
            let (_, base_tokens) = split_leading_env_assignments(tokens);
            let base_tokens = match base_tokens.as_slice() {
                [first, rest @ ..] if first == "&" => rest,
                words => words,
            };
            let first = base_tokens.first()?;
            let base = first
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(first)
                .to_ascii_lowercase();
            let matches_helper =
                base == expected_helper || base == format!("{expected_helper}.exe");
            if !matches_helper || base_tokens.get(1).map(String::as_str) != Some("run") {
                return None;
            }
            let slot = base_tokens.get(2)?.trim();
            require_session = family == "claude"
                && base_tokens
                    .get(3)
                    .is_some_and(|word| word == "--no-share-history");
            is_valid_account_wrapper_slot(slot).then(|| slot.to_string())
        });
    let slot = slot_from_cmd.or_else(|| {
        runtime_settings
            .and_then(|rt| rt.get("accountSlot"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| is_valid_account_wrapper_slot(s))
            .map(str::to_string)
    })?;
    let bin = resolve_account_wrapper_executable(family)?;
    Some(AcpAccountWrapper {
        bin,
        slot,
        require_session,
    })
}

fn is_safe_model_or_effort_token(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty()
        && !trimmed.starts_with('-')
        && !trimmed.contains("..")
        && trimmed.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.' | ':' | '/' | '@' | '[' | ']' | '=' | '+')
        })
}

/// Extract safe `--model` / `-m` and `--effort` values from an owner-configured agent command
/// (used only as a fallback when no explicit create param or remembered model pin is present).
pub(crate) fn extract_safe_model_and_effort_from_command(
    family: &str,
    cmd: &str,
) -> (Option<String>, Option<String>) {
    if !matches!(
        family,
        "claude"
            | "codex"
            | "antigravity"
            | "opencode"
            | "grok"
            | "hermes"
            | "pi"
            | "omp"
            | "kiro"
            | "fx"
            | "muse"
    ) {
        return (None, None);
    }
    let tokens = tokenize_cli_command(cmd);
    let (_, base_tokens) = split_leading_env_assignments(tokens);
    let mut model = None;
    let mut effort = None;
    let mut i = 1;
    while i < base_tokens.len() {
        let tok = base_tokens[i].as_str();
        if let Some(v) = tok
            .strip_prefix("--model=")
            .or_else(|| tok.strip_prefix("-m="))
        {
            if model.is_none() && is_safe_model_or_effort_token(v) {
                model = Some(v.trim().to_string());
            }
        } else if matches!(tok, "--model" | "-m") {
            if let Some(next) = base_tokens.get(i + 1) {
                if model.is_none() && is_safe_model_or_effort_token(next) {
                    model = Some(next.trim().to_string());
                }
                i += 1;
            }
        } else if let Some(v) = tok
            .strip_prefix("--effort=")
            .or_else(|| {
                matches!(family, "grok" | "muse")
                    .then(|| tok.strip_prefix("--reasoning-effort="))
                    .flatten()
            })
            .or_else(|| {
                (family == "hermes")
                    .then(|| tok.strip_prefix("--reasoning="))
                    .flatten()
            })
            .or_else(|| {
                matches!(family, "pi" | "omp")
                    .then(|| tok.strip_prefix("--thinking="))
                    .flatten()
            })
        {
            if effort.is_none() && is_safe_model_or_effort_token(v) {
                effort = Some(v.trim().to_string());
            }
        } else if tok == "--effort"
            || (matches!(family, "grok" | "muse") && tok == "--reasoning-effort")
            || (family == "hermes" && tok == "--reasoning")
            || (matches!(family, "pi" | "omp") && tok == "--thinking")
        {
            if let Some(next) = base_tokens.get(i + 1) {
                if effort.is_none() && is_safe_model_or_effort_token(next) {
                    effort = Some(next.trim().to_string());
                }
                i += 1;
            }
        }
        i += 1;
    }
    (model, effort)
}

/// Inspect an owner-configured raw agent command (`agent_config.command` / `launchSettings.agentCommand`
/// BEFORE Ghostex appends its own wrappers or flags) and return any leading env vars, custom binary
/// paths/wrappers, or extra flags that Non-CLI mode does not forward (excluding the bare default
/// family CLI and honored `--model` / `-m` / `--effort`).
pub(crate) fn ignored_owner_command_tokens(
    family: &str,
    owner_command: Option<&str>,
) -> Vec<String> {
    let default_cli_bin = match family {
        "claude" => "claude",
        "codex" => "codex",
        "antigravity" => "agy",
        "opencode" => "opencode",
        "grok" => "grok",
        "hermes" => "hermes",
        "pi" => "pi",
        "omp" => "omp",
        "kiro" => "kiro-cli",
        "fx" => "fx",
        "muse" => "muse",
        _ => return Vec::new(),
    };
    let Some(raw) = owner_command.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let tokens = tokenize_cli_command(raw);
    let (envs, base_tokens) = split_leading_env_assignments(tokens);
    // Claude's `CLAUDE_CONFIG_DIR` is honored as the chat's profile folder (claude_config_dir.rs).
    let mut ignored: Vec<String> = envs
        .into_iter()
        .filter(|(k, _)| !super::claude_config_dir::is_honored_variable(family, k))
        // An account's folder is Ghostex's own word, and the host starts Grok Build in it.
        .filter(|(k, folder)| {
            !(family == "grok"
                && k == "GROK_HOME"
                && crate::accounts::grok_homes::is_account_folder(folder))
        })
        .map(|(k, _)| format!("{k}=..."))
        .collect();
    let Some(first) = base_tokens.first() else {
        return ignored;
    };
    // Ghostex's own account wrapper is the CLI itself, followed by the CLI's own words.
    let wrapper_width = account_wrapper_width(family, &base_tokens);
    // Plain bare CLI binary (or `command claude`) is normal; a path-qualified or custom wrapper
    // binary is ignored in Non-CLI mode.
    let rest_start = if wrapper_width > 0 {
        wrapper_width
    } else {
        let (cmd_tok, rest_start) = if first == "command" && base_tokens.len() > 1 {
            (base_tokens[1].as_str(), 2usize)
        } else {
            (first.as_str(), 1usize)
        };
        let lower_cmd = cmd_tok.to_ascii_lowercase();
        let is_plain_default = !cmd_tok.contains('/')
            && !cmd_tok.contains('\\')
            && (lower_cmd == default_cli_bin || lower_cmd == format!("{default_cli_bin}.exe"));
        if !is_plain_default {
            ignored.push(cmd_tok.to_string());
        }
        rest_start
    };
    let mut i = rest_start;
    // Terminal Kiro's saved command is `kiro-cli chat --agent <name>`; Native honors the agent.
    if family == "kiro" && base_tokens.get(i).map(String::as_str) == Some("chat") {
        i += 1;
    }
    while i < base_tokens.len() {
        let tok = base_tokens[i].as_str();
        if family == "kiro" && (tok == "--agent" || tok.starts_with("--agent=")) {
            if tok == "--agent" {
                i += 1;
            }
            i += 1;
            continue;
        }
        if let Some(v) = tok
            .strip_prefix("--model=")
            .or_else(|| tok.strip_prefix("-m="))
            .or_else(|| tok.strip_prefix("--effort="))
            .or_else(|| {
                matches!(family, "grok" | "muse")
                    .then(|| tok.strip_prefix("--reasoning-effort="))
                    .flatten()
            })
            .or_else(|| {
                (family == "hermes")
                    .then(|| tok.strip_prefix("--reasoning="))
                    .flatten()
            })
            .or_else(|| {
                matches!(family, "pi" | "omp")
                    .then(|| tok.strip_prefix("--thinking="))
                    .flatten()
            })
        {
            if !is_safe_model_or_effort_token(v) {
                ignored.push(tok.to_string());
            }
        } else if matches!(tok, "--model" | "-m" | "--effort")
            || (matches!(family, "grok" | "muse") && tok == "--reasoning-effort")
            || (family == "hermes" && tok == "--reasoning")
            || (matches!(family, "pi" | "omp") && tok == "--thinking")
        {
            if let Some(next) = base_tokens.get(i + 1) {
                if !is_safe_model_or_effort_token(next) {
                    ignored.push(tok.to_string());
                    ignored.push(next.clone());
                }
                i += 1;
            } else {
                ignored.push(tok.to_string());
            }
        } else if family == "hermes" && tok.starts_with("--profile=") {
            let v = tok.trim_start_matches("--profile=");
            if !super::hermes::is_valid_hermes_profile(v) {
                ignored.push(tok.to_string());
            }
        } else if family == "hermes" && matches!(tok, "-p" | "--profile") {
            if let Some(next) = base_tokens.get(i + 1) {
                if !super::hermes::is_valid_hermes_profile(next) {
                    ignored.push(tok.to_string());
                    ignored.push(next.clone());
                }
                i += 1;
            } else {
                ignored.push(tok.to_string());
            }
        } else if let width @ 1.. =
            full_access_flag_width(family, tok, base_tokens.get(i + 1).map(String::as_str))
        {
            // Honored as Full permissions (`owner_command_requests_full_access`), not ignored.
            i += width - 1;
        } else if let (true, width @ 1..) = (
            family == "claude",
            super::claude_add_dirs::flag_width(&base_tokens, i),
        ) {
            // Honored as the chat's extra folders (claude_add_dirs.rs), not ignored.
            i += width - 1;
        } else {
            ignored.push(tok.to_string());
        }
        i += 1;
    }
    ignored
}

/// How many tokens at `tok` (1, or 2 for `--permission-mode bypassPermissions`) start the
/// family's CLI with approvals off; 0 when `tok` is not such a flag.
pub(crate) fn full_access_flag_width(family: &str, tok: &str, next: Option<&str>) -> usize {
    match family {
        "claude" => match tok {
            "--dangerously-skip-permissions" | "--permission-mode=bypassPermissions" => 1,
            "--permission-mode" if next == Some("bypassPermissions") => 2,
            _ => 0,
        },
        "codex" => match tok {
            "--dangerously-bypass-approvals-and-sandbox" | "--yolo" => 1,
            _ => 0,
        },
        "opencode" => match tok {
            "--auto" | "--yolo" | "--dangerously-skip-permissions" => 1,
            _ => 0,
        },
        "grok" => match tok {
            "--always-approve" | "--permission-mode=bypassPermissions" => 1,
            "--permission-mode" if next == Some("bypassPermissions") => 2,
            _ => 0,
        },
        "hermes" => match tok {
            "--yolo" => 1,
            _ => 0,
        },
        "kiro" => match tok {
            "--trust-all-tools" => 1,
            _ => 0,
        },
        _ => 0,
    }
}

/// True when the owner's saved agent command (Settings > Agents, `agent_config.command`) starts
/// the CLI with approvals off: Claude `--dangerously-skip-permissions` (or `--permission-mode
/// bypassPermissions`), Codex `--dangerously-bypass-approvals-and-sandbox` (or `--yolo`).
///
/// CDXC:NativeApprovals 2026-11-25 DECISION:
/// Brief (12.1.1 patch, Discord report "with 12.0 it keeps asking permission for every single tool call since i turned it to native mode"): a bypass flag typed into the agent's command in Settings > Agents was dropped by Native with only an "ignored" note, so Native asked before every tool while the same command ran without asking in Terminal mode. Native now reads that flag as the agent's Full permissions choice at launch and resume, in the same place and order Terminal mode applies it (`resolve_session_launch_command_for_workspace`): a per-chat or per-agent Permission mode of Keep default or Auto still wins (Terminal strips the flag for those), as does a level picked in the chat's Mode menu. Chosen over a one-time migration into Permission mode: Full permissions because it rewrites nothing the user typed, keeps the command identical in both modes, and needs no settings sync or phone change; only the owner's own devices can save such a command (`sidebar_hud/mutations.rs` refuses it from agents and peers).
pub(crate) fn owner_command_requests_full_access(
    family: &str,
    owner_command: Option<&str>,
) -> bool {
    let Some(raw) = owner_command.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let tokens = tokenize_cli_command(raw);
    let (_, base_tokens) = split_leading_env_assignments(tokens);
    (1..base_tokens.len()).any(|i| {
        full_access_flag_width(
            family,
            base_tokens[i].as_str(),
            base_tokens.get(i + 1).map(String::as_str),
        ) > 0
    })
}

/// Resolve Ghostex's own CLIProxyAPI hub profile directory (`~/.claude-profiles/ghostex-<id>` or
/// `~/.codex-profiles/ghostex-<id>`) for a Non-CLI session. Returns `None` if `hub_id` is invalid.
pub(crate) fn resolve_hub_profile_dir(family: &str, hub_id: &str) -> Option<PathBuf> {
    if !is_safe_hub_id(hub_id) {
        return None;
    }
    let provider = match family {
        "claude" => crate::accounts::model::Provider::Claude,
        "codex" => crate::accounts::model::Provider::Codex,
        _ => return None,
    };
    // The home `apply` wrote the folder under (accounts/hub/launch.rs): a separate profile's own
    // home, else the user's. With no home at all there is no folder to name, as before.
    let home = crate::paths::get_gxserver_paths(None)
        .agent_config_home_dir()
        .to_path_buf();
    if !home.is_absolute() {
        return None;
    }
    Some(crate::accounts::hub::launch::profile_dir(
        &home,
        provider,
        hub_id.trim(),
    ))
}

/// CDXC:AgentProviders 2026-11-26 WHY:
/// GitHub #773: Claude Code labels a run started with `--output-format stream-json` (or `-p`) `sdk-cli` unless `CLAUDE_CODE_ENTRYPOINT` already names one, so every Native Claude chat went out as `sdk-cli`, in its transcript (`"entrypoint":"sdk-cli"`) and in the `cc_entrypoint` of its requests' billing header, while a Terminal-based chat is `cli`. An open Claude Code issue (anthropics/claude-code#97074) reports that `sdk-cli` and Agent SDK usage counts about 1.8x against the 5-hour limit. A host that names itself keeps its own name: Claude 2.1.332 only rewrites an inherited `cli` to `sdk-cli`, and its own SDK sets `sdk-ts` only when the variable is unset. So Native Claude runs under Ghostex's own name, over whatever the host process inherited. Anthropic does not document how each name weighs against the limit; the label is what this changes.
/// SEE-ALSO: server/src/agent_hooks/nested_agent.rs `is_headless_claude_entrypoint` (a Native Claude's hooks, and a `claude -p` its tools start, inherit this name and stay headless).
pub(crate) const GHOSTEX_CLAUDE_ENTRYPOINT: &str = "ghostex";

/// Build `(envs, program, args)` to launch the agent's stdio ACP/SDK subprocess from Ghostex's
/// static per-agent spec and server-generated `AcpLaunchProfile`.
///
/// For the built-in agents it does not forward arbitrary flags, leading environment assignments,
/// custom binary paths, or account wrappers parsed from a user- or agent-supplied command string
/// (`cli_command`); the profile carries the few values read from the owner's saved command by
/// name. A saved local ACP agent runs its stored command as it is (`local_command::argv_for`),
/// which only the user's own devices can save.
pub fn build_acp_server_argv(
    spec: &AcpAgentSpec,
    _cli_command: Option<&str>,
    profile: &AcpLaunchProfile,
) -> Option<(Vec<(String, String)>, String, Vec<String>)> {
    if super::local_command::is_local_family(spec.family) {
        return super::local_command::argv_for(spec.family);
    }
    let (default_prog, acp_args) = spec.acp_argv.split_first()?;
    // A custom agent's own Command, then the agent's Native arguments (acp/custom_command.rs).
    if let Some(id) = profile.custom_agent.as_deref() {
        let (mut envs, program, mut args) = super::custom_command::command_argv(id)?;
        args.extend(acp_args.iter().map(|s| (*s).to_string()));
        // A wrapper's Claude is still a Native Claude (agent_hooks/nested_agent.rs), whatever
        // entrypoint the Command sets.
        if spec.family == "claude" {
            envs.retain(|(key, _)| key != "CLAUDE_CODE_ENTRYPOINT");
            envs.push((
                "CLAUDE_CODE_ENTRYPOINT".to_string(),
                GHOSTEX_CLAUDE_ENTRYPOINT.to_string(),
            ));
        }
        return Some((envs, program, args));
    }

    let wrapper = profile
        .account_wrapper
        .as_ref()
        .filter(|w| spec.family != "grok" && is_valid_account_wrapper(spec.family, w))
        .and_then(|w| {
            let bin = resolve_account_wrapper_executable(spec.family)?;
            Some(AcpAccountWrapper {
                bin,
                slot: w.slot.clone(),
                require_session: w.require_session,
            })
        });

    let mut envs: Vec<(String, String)> = Vec::new();
    // An account whose folder is gone starts nothing, rather than another account.
    if let Some(folder) = grok_account_folder(spec.family, profile) {
        envs.push(("GROK_HOME".to_string(), folder.ok()?));
    }
    if spec.family == "claude" {
        envs.push((
            "CLAUDE_CODE_ENTRYPOINT".to_string(),
            GHOSTEX_CLAUDE_ENTRYPOINT.to_string(),
        ));
    }
    if wrapper.is_none() {
        if let Some(hub_id) = profile.hub_id.as_deref() {
            if let Some(dir) = resolve_hub_profile_dir(spec.family, hub_id) {
                let env_key = match spec.family {
                    "claude" => Some("CLAUDE_CONFIG_DIR"),
                    "codex" => Some("CODEX_HOME"),
                    _ => None,
                };
                if let Some(key) = env_key {
                    envs.push((key.to_string(), dir.to_string_lossy().to_string()));
                }
            }
        }
        envs.extend(super::claude_config_dir::launch_env(
            spec.family,
            profile,
            &envs,
        ));
    }

    if let Some(wrapper) = wrapper {
        if spec.family == "codex" {
            if let Some(real_codex) = xswap_real_codex_bin() {
                envs.push(("XSWAP_CODEX_BIN".to_string(), real_codex));
            }
        }
        let mut args = vec!["run".to_string(), wrapper.slot];
        if spec.family == "claude" {
            args.extend(
                crate::accounts::launch::claude_history_flags(wrapper.require_session)
                    .iter()
                    .map(|flag| flag.to_string()),
            );
        }
        args.push("--".to_string());
        args.extend(acp_args.iter().map(|s| (*s).to_string()));
        return Some((envs, wrapper.bin, args));
    }

    let program = windows_batch_program(default_prog)
        .or_else(|| installed_off_process_path(default_prog))
        .unwrap_or_else(|| (*default_prog).to_string());
    let mut args: Vec<String> = Vec::with_capacity(acp_args.len() + 2);
    if spec.family == "hermes" {
        if let Some(hermes_profile) = profile
            .hermes_profile
            .as_deref()
            .map(str::trim)
            .filter(|p| super::hermes::is_valid_hermes_profile(p))
        {
            args.push("-p".to_string());
            args.push(hermes_profile.to_string());
        }
    }
    args.extend(acp_args.iter().map(|s| (*s).to_string()));
    Some((envs, program, args))
}

/// Whether a configured `codex` command (from `XSWAP_CODEX_BIN` or xswap's `codex-bin` setting)
/// would still resolve through Ghostex's session-bin `codex` wrapper.
fn codex_bin_needs_real_override(value: &std::ffi::OsStr) -> bool {
    let trimmed = value.to_str().map(str::trim);
    if trimmed.is_some_and(str::is_empty) {
        return true;
    }
    let path = std::path::Path::new(value);
    let is_bare_codex = path.components().count() <= 1
        && trimmed.is_some_and(|s| {
            s.eq_ignore_ascii_case("codex")
                || s.eq_ignore_ascii_case("codex.cmd")
                || s.eq_ignore_ascii_case("codex.bat")
        });
    is_bare_codex || crate::zmx::is_codex_wrapper(path)
}

/// Reads xswap's saved `codex-bin` preference from its registry file (`xswap config path` ->
/// `<xswap_root>/accounts.json`, `preferences.codexBin`) without spawning a subprocess.
fn read_xswap_codex_bin_from_registry(path: &std::path::Path) -> Option<String> {
    let raw = std::fs::read(path).ok()?;
    let data: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    let prefs = data.get("preferences")?;
    prefs
        .get("codexBin")
        .or_else(|| prefs.get("codex-bin"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Real `codex` executable to hand `xswap` via `XSWAP_CODEX_BIN` for Native Codex sessions.
///
/// CDXC:PlatformSupport 2026-11-29 WHY:
/// GitHub #825: every session puts `<state>/session-bin` first on `PATH` so interactive `codex`
/// runs add `--no-daemon`. On Windows, `session-bin\codex.cmd` hands every call to Windows
/// PowerShell 5.1 (`-File codex-wrapper.ps1 %*`), whose argument parsing merges Ghostex's quoted
/// connector `-c` list arguments (`connectors/agent/launch.rs`) so `codex app-server` fails at
/// startup with "invalid type: string ..., expected a sequence". Native Codex (`app-server`) never
/// needs the wrapper, so both direct launches (`windows_batch_program`) and saved-account launches
/// (`xswap run`) bypass it and start the real `codex` directly. Terminal Codex keeps using the
/// wrapper. Preserves an explicit `XSWAP_CODEX_BIN` env var or xswap `codex-bin` config choice
/// (read from `<xswap_root>/accounts.json` with no subprocess per launch) unless it names bare
/// `codex` or our own wrapper.
fn xswap_real_codex_bin() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    if let Some(existing) =
        std::env::var_os("XSWAP_CODEX_BIN").filter(|v| !v.to_string_lossy().trim().is_empty())
    {
        if !codex_bin_needs_real_override(&existing) {
            return None;
        }
    } else if let Some(configured) = crate::accounts::launch::home()
        .ok()
        .map(|home| crate::accounts::launch::xswap_root(&home).join("accounts.json"))
        .and_then(|registry| read_xswap_codex_bin_from_registry(&registry))
    {
        if !codex_bin_needs_real_override(std::ffi::OsStr::new(&configured)) {
            return None;
        }
    }
    crate::zmx::find_real_codex_on_path().map(|path| path.to_string_lossy().into_owned())
}

/// The `codex` a saved account's `xswap run` starts for a Native session: the one the user chose
/// for xswap, else the real one on PATH.
pub(super) fn account_codex_bin() -> Option<String> {
    xswap_real_codex_bin().or_else(|| {
        std::env::var("XSWAP_CODEX_BIN")
            .ok()
            .filter(|chosen| !chosen.trim().is_empty())
            .or_else(|| {
                let home = crate::accounts::launch::home().ok()?;
                let registry = crate::accounts::launch::xswap_root(&home).join("accounts.json");
                read_xswap_codex_bin_from_registry(&registry)
            })
    })
}

/// The full path of `name`'s `.cmd` or `.bat` launcher on Windows, when that is what the PATH has.
///
/// CDXC:PlatformSupport 2026-11-24 WHY:
/// GitHub #737: Rust's `Command::new("claude")` on Windows looks only for `claude.exe`, so on a PC where Claude Code came from npm (only `claude.cmd` on PATH) every Native session failed with "program not found". A batch file found this way is run by its path; Rust escapes its arguments for `cmd`, which carried Ghostex's `--settings` JSON through npm's `%*` intact (checked with Claude Code 2.1.331 on 2026-11-24).
/// The full path of an agent CLI that gxserver's own PATH can't find but the install state does
/// (the user's login PATH, then the folders its installer uses: `~/.local/bin`, mise and asdf
/// shims, Homebrew), or `None` when a bare name already starts it.
///
/// CDXC:AgentProviders 2026-12-09 WHY:
/// The 12.14.0 smoke: setup installed and signed in Claude Code, then its first Native chat failed with "Failed to start `claude --output-format stream-json …`" instead of the sign-in card. Setup, Settings > Agents and the sign-in find a CLI through those folders (`accounts::helpers::executable`), but a Native chat spawned the bare name from gxserver's own PATH, which a launchd or freshly installed setup does not extend with them. The chat now starts the same CLI the install state found.
fn installed_off_process_path(name: &str) -> Option<String> {
    if cfg!(test) || std::path::Path::new(name).components().count() != 1 {
        return None;
    }
    let process_path: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if crate::platform::live_path::find_in(name, &process_path).is_some() {
        return None;
    }
    let home = crate::accounts::launch::home().ok()?;
    crate::accounts::helpers::executable(&home, name)
        .filter(|path| !crate::zmx::is_codex_wrapper(path))
        .map(|path| path.to_string_lossy().into_owned())
}

pub(super) fn windows_batch_program(name: &str) -> Option<String> {
    if !cfg!(windows) || cfg!(test) {
        return None;
    }
    // The PATH `Command` searches: this process's own, not the registry's (`live_path::find`).
    // For `codex`, skip Ghostex's session-bin `codex.cmd` wrapper (CDXC:PlatformSupport 2026-11-29).
    let path = if name == "codex" {
        crate::zmx::find_real_codex_on_path()?
    } else {
        let directories: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).collect())
            .unwrap_or_default();
        crate::platform::live_path::find_in(name, &directories)?
    };
    let extension = path.extension().and_then(|extension| extension.to_str())?;
    (extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat"))
        .then(|| path.to_string_lossy().into_owned())
}

/// Build Ghostex's own server-side Claude `--settings` JSON strictly from Ghostex's structured
/// profile and Ghostex settings (never from any caller-supplied `--settings`, never containing
/// caller hooks, command helpers, `permissions.allow`, `permissions.defaultMode`, or
/// `permissions.additionalDirectories`). In `native_stream` mode, adds Ghostex's own built-in
/// `SessionStart` hook (`acp-claude-session-start`) so standing roles and post-clear/compaction
/// reminders reach Native Claude without installing global hooks in `~/.claude/settings.json`.
pub(crate) fn build_ghostex_claude_settings_json(
    profile: &AcpLaunchProfile,
    envs: &[(String, String)],
    cwd: Option<&str>,
    effort: Option<&str>,
    skip_dangerous_prompt: bool,
    native_stream: bool,
) -> Option<String> {
    let mut settings = serde_json::Map::new();
    // In stream-json mode Claude Code omits thinking text unless thinking summaries are asked
    // for (`showThinkingSummaries`, Claude Code 2.1.3xx), so a Native chat's thinking rows came
    // back empty. Only the Native stream sets it; a terminal session keeps the user's setting.
    if native_stream {
        settings.insert(
            "showThinkingSummaries".to_string(),
            serde_json::Value::Bool(true),
        );
        if let Some(hooks) = super::claude_session_start_hook::hook_settings_value() {
            settings.insert("hooks".to_string(), hooks);
        }
    }
    let mut env_map = serde_json::Map::new();
    for (k, v) in &profile.connector_envs {
        if is_allowed_connector_env_key(k) {
            env_map.insert(k.clone(), serde_json::Value::String(v.clone()));
        }
    }
    if !env_map.is_empty() {
        settings.insert("env".to_string(), serde_json::Value::Object(env_map));
    }
    crate::agents::write_compaction_into_settings(&mut settings);
    if crate::coordinators::launched_as_coordinator() || crate::coordinators::launched_as_worker() {
        crate::agents::claude_managed_settings::write_into(&mut settings);
    }
    crate::model_switch_question::write_into_settings(
        &mut settings,
        profile,
        envs,
        cwd,
        native_stream,
    );
    if effort
        .map(str::trim)
        .is_some_and(|e| matches!(e, "low" | "medium" | "high" | "xhigh" | "max"))
    {
        settings.insert("ultracode".to_string(), serde_json::Value::Bool(false));
    }
    if skip_dangerous_prompt {
        settings.insert(
            "skipDangerousModePermissionPrompt".to_string(),
            serde_json::Value::Bool(true),
        );
    }
    if crate::coordinators::launched_as_v2_coordinator() {
        let excludes = crate::coordinators::claude_v2_coordinator_md_excludes(cwd);
        if !excludes.is_empty() {
            settings.insert(
                "claudeMdExcludes".to_string(),
                serde_json::Value::Array(excludes),
            );
        }
        let home = crate::resume_lookup::home_dir();
        let overrides = crate::coordinators::claude_v2_coordinator_skill_overrides(&home);
        if !overrides.is_empty() {
            settings.insert(
                "skillOverrides".to_string(),
                serde_json::Value::Object(overrides),
            );
        }
    } else {
        crate::agent_skills_session::write_ghostex_skills_into_settings(&mut settings);
    }

    let mut deny_rules = crate::agents::claude_deny_rules_for_session(cwd, profile.gbot_api_chat);
    if profile.gbot_computer_use_off {
        for rule in crate::agents::claude_screen_deny_rules() {
            if !deny_rules.contains(&rule) {
                deny_rules.push(rule);
            }
        }
    }
    if !deny_rules.is_empty() {
        let mut perms = serde_json::Map::new();
        perms.insert("deny".to_string(), serde_json::Value::Array(deny_rules));
        settings.insert("permissions".to_string(), serde_json::Value::Object(perms));
    }
    if settings.is_empty() {
        None
    } else {
        serde_json::to_string(&serde_json::Value::Object(settings)).ok()
    }
}

/// Accept an `--append-system-prompt-file` path ONLY when it is a regular file living inside
/// Ghostex's own root/state directory (`GxserverPaths::root_dir`).
pub(crate) fn validated_ghostex_prompt_file(raw: Option<&str>) -> Option<String> {
    let candidate = PathBuf::from(raw?.trim());
    if !candidate.is_file() {
        return None;
    }
    let root = crate::paths::get_gxserver_paths(None).root_dir;
    let canon_root = std::fs::canonicalize(&root).ok()?;
    let canon_file = std::fs::canonicalize(&candidate).ok()?;
    if canon_file.starts_with(&canon_root) {
        Some(canon_file.to_string_lossy().to_string())
    } else {
        None
    }
}

/// The interactive CLI's flags for a Native session's Auto or Auto-edits level, on a switch to
/// Terminal-based. Ask (and an agent without these modes) keeps the CLI's own default, except for a
/// Claude chat that names Ask itself (`AcpLaunchProfile::chat_asks`); Full access is the agent's
/// accept-all flag.
///
/// CDXC:AgentProviders 2026-11-25 WHY:
/// The mirror of GitHub #746 (`terminal_approval_level` in channel.rs, Terminal -> Native): a Native chat in Auto or Auto-edits switched to Terminal-based restarted its CLI in the agent's default mode and asked before each edit or command. The flags are the ones Terminal-based launches already use for these levels: Auto is Settings > Agents Permission mode "Auto" (`apply_auto_permission_mode` in agents/accept_all.rs: Claude `--permission-mode auto`, Codex `--approve-for-me`), Auto-edits is a GBot chat's "edits" launch (`apply_approval` in gbots/session.rs: Claude `--permission-mode acceptEdits`, Codex `--sandbox workspace-write --ask-for-approval on-request`).
fn cli_switch_permission_args(
    family: &str,
    level: super::AcpApprovalLevel,
) -> &'static [&'static str] {
    use super::AcpApprovalLevel::{Ask, Auto, AutoEdits};
    match (family, level) {
        // Muse Code asks before anything its policy does not allow (the Native host's
        // `promptUnmatched`, driver_muse/mod.rs); Auto keeps its own default.
        ("muse", Ask | AutoEdits) => &["--approval-mode", "untrusted"],
        ("claude", Auto) => &["--permission-mode", "auto"],
        ("claude", AutoEdits) => &["--permission-mode", "acceptEdits"],
        ("grok", Auto) => &["--permission-mode", "auto"],
        ("grok", AutoEdits) => &["--permission-mode", "acceptEdits"],
        ("codex", Auto) => &["--approve-for-me"],
        ("codex", AutoEdits) => &[
            "--sandbox",
            "workspace-write",
            "--ask-for-approval",
            "on-request",
        ],
        _ => &[],
    }
}

/// [`cli_switch_permission_args`] for a chat that itself names Ask. Claude hears it too, behind
/// the agent's own command, so a mode named in there doesn't win over the chat's.
pub(crate) fn chats_ask_args(family: &str) -> &'static [&'static str] {
    match family {
        "claude" => &["--permission-mode", "default"],
        _ => cli_switch_permission_args(family, super::AcpApprovalLevel::Ask),
    }
}

/// Whether the Claude folder this chat runs on holds conversation `id`: a hub's profile of a
/// separate Ghostex profile lies outside the folders `find_claude_transcript` reads.
fn claude_folder_holds(config_dir: &Path, id: &str) -> bool {
    std::fs::read_dir(config_dir.join("projects"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|project| project.path().join(format!("{id}.jsonl")).is_file())
}

/// How interactive Claude opens a Native chat's conversation on a switch to Terminal-based.
///
/// CDXC:AgentProviders 2026-12-22 WHY:
/// Claude writes a conversation only with its first message, so `--resume` on a new Native chat nobody had written in printed "No conversation found with session ID" and quit: the switch answered that it worked and the chat was left at a shell prompt with no agent. Such a chat starts fresh under the same id, as every wake and account switch already does (CDXC:AgentProviders 2026-10-04 in agents/resume_plan.rs).
fn claude_conversation_args(id: &str, written: bool) -> [String; 2] {
    let flag = if written { "--resume" } else { "--session-id" };
    [flag.to_string(), id.to_string()]
}

/// Build `(envs, program, args)` to exec in-place inside `zmx`/`wmx` when the user switches an ACP
/// session to the interactive CLI terminal. Builds the interactive CLI strictly from Ghostex's
/// structured `AcpLaunchProfile`, preserving `--permission-mode plan` /
/// `--sandbox read-only --ask-for-approval on-request` for `--read-only` threads and re-applying
/// Ghostex's own deny profiles cleanly for the session's current approval level (never leaking
/// untrusted command flags, arbitrary binary paths, or a full-write `ghostex-home` profile on
/// downgrade). The session's approval level picks the CLI's permission flags
/// ([`cli_switch_permission_args`]).
pub fn build_cli_switch_argv_with_options(
    spec: &AcpAgentSpec,
    _cli_command: Option<&str>,
    native_session_id: Option<&str>,
    approval_level: super::AcpApprovalLevel,
    read_only: bool,
    profile: &AcpLaunchProfile,
    cwd: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
) -> (Vec<(String, String)>, String, Vec<String>) {
    let accept_all = approval_level.implies_cli_accept_all();
    let model = model.map(str::trim).filter(|m| {
        !m.is_empty() && !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
    });
    let effort = effort.map(str::trim).filter(|e| !e.is_empty());
    let wrapper = profile
        .account_wrapper
        .as_ref()
        .filter(|w| spec.family != "grok" && is_valid_account_wrapper(spec.family, w))
        .and_then(|w| {
            let bin = resolve_account_wrapper_executable(spec.family)?;
            Some(AcpAccountWrapper {
                bin,
                slot: w.slot.clone(),
                require_session: w.require_session,
            })
        });

    let mut envs: Vec<(String, String)> = Vec::new();
    // One that can't run was refused in words by the caller (host/entry.rs).
    if let Some(Ok(folder)) = grok_account_folder(spec.family, profile) {
        envs.push(("GROK_HOME".to_string(), folder));
    }
    if wrapper.is_none() {
        if let Some(hub_id) = profile.hub_id.as_deref() {
            if let Some(dir) = resolve_hub_profile_dir(spec.family, hub_id) {
                let env_key = match spec.family {
                    "claude" => Some("CLAUDE_CONFIG_DIR"),
                    "codex" => Some("CODEX_HOME"),
                    _ => None,
                };
                if let Some(key) = env_key {
                    envs.push((key.to_string(), dir.to_string_lossy().to_string()));
                }
            }
        }
        envs.extend(super::claude_config_dir::launch_env(
            spec.family,
            profile,
            &envs,
        ));
    }

    let mut inner_args: Vec<String> = Vec::new();
    if spec.family == "kiro" {
        // Terminal Kiro runs `kiro-cli chat` with Ghostex's hooks agent (or the session's own).
        inner_args.push("chat".to_string());
        inner_args.push("--agent".to_string());
        inner_args.push(
            profile
                .kiro_agent
                .clone()
                .filter(|a| super::family_options::is_valid_kiro_agent_name(a))
                .unwrap_or_else(|| "ghostex".to_string()),
        );
    }
    if spec.family == "hermes" {
        if let Some(hermes_profile) = profile
            .hermes_profile
            .as_deref()
            .map(str::trim)
            .filter(|p| super::hermes::is_valid_hermes_profile(p))
        {
            inner_args.push("-p".to_string());
            inner_args.push(hermes_profile.to_string());
        }
    }
    if let Some(id) = native_session_id.map(str::trim).filter(|s| !s.is_empty()) {
        if spec.family == "pi" {
            let existing_path = if std::path::Path::new(id).is_file() {
                Some(id.to_string())
            } else {
                transcript_path_for_session("pi", id)
                    .filter(|p| p.is_file())
                    .map(|p| p.to_string_lossy().to_string())
            };
            if let Some(path) = existing_path {
                inner_args.push("--session".to_string());
                inner_args.push(path);
            } else if crate::agents::pi_session_id::is_pi_session_id(id) {
                inner_args.push("--session-id".to_string());
                inner_args.push(id.to_string());
            } else {
                inner_args.push(spec.cli_resume_flag.to_string());
                inner_args.push(id.to_string());
            }
        } else if spec.family == "claude" {
            let written = crate::agent_transcripts::find_claude_transcript(id).is_some()
                || envs.iter().any(|(key, dir)| {
                    key == "CLAUDE_CONFIG_DIR" && claude_folder_holds(Path::new(dir), id)
                });
            inner_args.extend(claude_conversation_args(id, written));
        } else {
            inner_args.push(spec.cli_resume_flag.to_string());
            inner_args.push(id.to_string());
        }
    }

    if spec.family == "claude" {
        if let Some(m) = model {
            inner_args.push("--model".to_string());
            inner_args.push(m.to_string());
        }
        if let Some(e) = effort {
            inner_args.push("--effort".to_string());
            inner_args.push(e.to_string());
        }
        if let Some(settings_json) = build_ghostex_claude_settings_json(
            profile,
            &envs,
            cwd,
            effort,
            accept_all && !read_only,
            false,
        ) {
            inner_args.push("--settings".to_string());
            inner_args.push(settings_json);
        }
        if let Some(path) =
            validated_ghostex_prompt_file(profile.append_system_prompt_file.as_deref())
        {
            inner_args.push("--append-system-prompt-file".to_string());
            inner_args.push(path);
        }
        if let Some(flag) = super::claude_chrome::cli_switch_flag(profile) {
            inner_args.push(flag.to_string());
        }
        // A coordinator switched to its terminal stays without its question tool and built-in
        // subagent/workflow tools (coordinators/question_ping.rs). Coordinator v2 also keeps its
        // slim built-in tool whitelist, user-only setting sources, and strict MCP config (Q1094).
        if crate::coordinators::launched_as_v2_coordinator() {
            if super::claude_chrome::claude_cli_supports_setting_sources(None) {
                inner_args.push("--setting-sources".to_string());
                inner_args.push("user".to_string());
            }
            if super::claude_chrome::claude_cli_supports_strict_mcp_config(None) {
                inner_args.push("--strict-mcp-config".to_string());
            }
            if super::claude_chrome::claude_cli_supports_tools(None) {
                inner_args.push("--tools".to_string());
                inner_args.push(crate::coordinators::CLAUDE_V2_COORDINATOR_TOOLS.to_string());
            }
            inner_args.push("--disallowedTools".to_string());
            inner_args
                .push(crate::coordinators::CLAUDE_V2_COORDINATOR_DISALLOWED_TOOLS.to_string());
        } else if crate::coordinators::launched_as_coordinator() {
            inner_args.push("--disallowedTools".to_string());
            inner_args.push(crate::coordinators::CLAUDE_COORDINATOR_DISALLOWED_TOOLS.to_string());
        }
    } else if spec.family == "codex" {
        if let Some(m) = model {
            inner_args.push("-m".to_string());
            inner_args.push(m.to_string());
        }
        if let Some(e) = effort {
            inner_args.push("-c".to_string());
            inner_args.push(format!(
                "model_reasoning_effort={}",
                crate::agents::codex_toml_string(e)
            ));
        }
        for (k, v) in &profile.connector_envs {
            if is_allowed_connector_env_key(k) {
                inner_args.push("-c".to_string());
                inner_args.push(format!(
                    "shell_environment_policy.set.{k}={}",
                    serde_json::to_string(v).unwrap_or_default()
                ));
            }
        }
        if profile.gbot_computer_use_off {
            let codex_home = envs
                .iter()
                .find(|(k, _)| k == "CODEX_HOME")
                .map(|(_, v)| PathBuf::from(v));
            for srv in crate::agents::codex_disabled_screen_servers(codex_home.as_deref()) {
                inner_args.push("-c".to_string());
                inner_args.push(format!("mcp_servers.{srv}.enabled=false"));
            }
        }
        if profile.lean_worker {
            for feat in crate::agents::lean_codex_disabled_features_if_enabled() {
                inner_args.push("--disable".to_string());
                inner_args.push(feat);
            }
        }
        // A Codex coordinator switched to its terminal stays without native subagents
        // (CDXC:Coordinators 2026-12-09 in coordinators/question_ping.rs), and v2 coordinators
        // also drop unused lean Codex features (Q1094).
        if crate::coordinators::launched_as_coordinator() {
            let disabled = if crate::coordinators::launched_as_v2_coordinator() {
                crate::agents::coordinator_v2_codex_disabled_features()
            } else {
                crate::agents::coordinator_codex_disabled_features()
            };
            for feat in disabled {
                if !inner_args
                    .windows(2)
                    .any(|pair| pair[0] == "--disable" && pair[1] == feat)
                {
                    inner_args.push("--disable".to_string());
                    inner_args.push(feat);
                }
            }
            if crate::coordinators::launched_as_v2_coordinator()
                && !inner_args
                    .iter()
                    .any(|arg| arg.contains("project_doc_max_bytes"))
            {
                inner_args.push("-c".to_string());
                inner_args.push(crate::coordinators::CODEX_SKIP_PROJECT_DOC_CONFIG.to_string());
            }
        }
        if let Some(instr) = profile
            .developer_instructions
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            inner_args.push("-c".to_string());
            inner_args.push(format!(
                "developer_instructions={}",
                crate::agents::codex_toml_string(instr)
            ));
        }
    } else if spec.family == "antigravity" {
        if let Some(m) = model {
            inner_args.push("--model".to_string());
            inner_args.push(m.to_string());
        }
        if let Some(e) = effort {
            inner_args.push("--effort".to_string());
            inner_args.push(e.to_string());
        }
    } else if spec.family == "grok" {
        if let Some(m) = model {
            inner_args.push("--model".to_string());
            inner_args.push(m.to_string());
        }
        if let Some(e) = effort {
            inner_args.push("--reasoning-effort".to_string());
            inner_args.push(e.to_string());
        }
    } else if matches!(spec.family, "pi" | "omp") {
        if let Some(m) = model {
            inner_args.push("--model".to_string());
            inner_args.push(m.to_string());
        }
        if let Some(e) = effort {
            inner_args.push("--thinking".to_string());
            inner_args.push(e.to_string());
        }
    } else if spec.family == "hermes" {
        // Hermes refuses `-m/--model` and `--reasoning` when `--resume` is passed because
        // the gateway session already retains its switched model and reasoning policy.
        let is_resume = native_session_id
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        if !is_resume {
            if let Some(m) = model {
                let bare = super::hermes::strip_hermes_provider_prefix(m);
                inner_args.push("--model".to_string());
                inner_args.push(bare.to_string());
                let profile = profile.hermes_profile.as_deref().unwrap_or("default");
                if let Some(provider) = crate::session_chat_hermes_status::hermes_launch_provider(
                    &format!("hermes -p {profile}"),
                    bare,
                ) {
                    inner_args.push("--provider".to_string());
                    inner_args.push(provider);
                }
            }
            if let Some(e) = effort.filter(|e| !e.eq_ignore_ascii_case("default")) {
                inner_args.push("--reasoning".to_string());
                inner_args.push(e.to_string());
            }
        }
    } else if spec.family == "kiro" {
        if let Some(m) = model {
            inner_args.push("--model".to_string());
            inner_args.push(m.to_string());
        }
    } else if spec.family == "muse" {
        if let Some(m) = model {
            inner_args.push("--model".to_string());
            inner_args.push(m.to_string());
        }
        if let Some(e) = effort {
            inner_args.push("--reasoning-effort".to_string());
            inner_args.push(e.to_string());
        }
    }

    let codex_deny = if spec.family == "codex" {
        crate::agents::codex_deny_paths_for_session(cwd, profile.gbot_chat, profile.gbot_api_chat)
    } else {
        None
    };

    if read_only {
        if spec.family == "claude" || spec.family == "grok" {
            inner_args.push("--permission-mode".to_string());
            inner_args.push("plan".to_string());
        } else if spec.family == "codex" {
            inner_args.push("--sandbox".to_string());
            inner_args.push("read-only".to_string());
            inner_args.push("--ask-for-approval".to_string());
            inner_args.push("on-request".to_string());
        } else if spec.family == "muse" {
            inner_args.push("--approval-mode".to_string());
            inner_args.push("untrusted".to_string());
        }
    } else if accept_all {
        if let Some(flag) = spec.cli_accept_all_flag {
            if !(spec.family == "codex" && codex_deny.is_some()) {
                inner_args.push(flag.to_string());
            }
        }
    } else {
        let args = if profile.chat_asks && approval_level == super::AcpApprovalLevel::Ask {
            chats_ask_args(spec.family)
        } else {
            cli_switch_permission_args(spec.family, approval_level)
        };
        inner_args.extend(args.iter().map(|arg| arg.to_string()));
    }

    let full_gbot_terminal = profile.full_gbot_connectors
        && profile.gbot_chat
        && !profile.gbot_api_chat
        && accept_all
        && !read_only
        && codex_deny.is_some()
        && !profile
            .custom_agent
            .as_deref()
            .is_some_and(|cmd| cmd.contains(crate::connectors::CONNECTORS_MCP_SERVER_NAME));
    if let Some((is_api, deny_paths)) = codex_deny {
        // The same profiles a Terminal-based launch gets (server/src/agents/home_secret_folders.rs),
        // with the roots each one lists on Linux (server/src/agents/codex_profile_roots.rs).
        let linux = cfg!(target_os = "linux");
        let denies: Vec<String> = deny_paths
            .iter()
            .map(|p| format!("{}=\"deny\"", crate::agents::codex_toml_string(p)))
            .collect();
        let (prof_name, prof_val) = if is_api {
            let filesystem = if read_only {
                let mut fs_entries = vec!["\"/\"=\"read\"".to_string()];
                fs_entries.extend(denies);
                fs_entries.join(", ")
            } else {
                let roots = crate::agents::codex_api_workspace_roots(cwd, &deny_paths, linux);
                crate::agents::codex_api_workspace_filesystem(cwd, &roots, &deny_paths)
            };
            (
                "ghostex-gbot-api",
                format!(
                    "{{filesystem={{{filesystem}}}, network={{enabled={}}}}}",
                    if read_only { "false" } else { "true" }
                ),
            )
        } else if read_only {
            let mut fs_entries = vec!["\"/\"=\"read\"".to_string()];
            fs_entries.extend(denies);
            (
                "ghostex-home",
                format!(
                    "{{filesystem={{{}}}, network={{enabled=false}}}}",
                    fs_entries.join(", ")
                ),
            )
        } else if accept_all {
            inner_args.push("--ask-for-approval".to_string());
            inner_args.push("never".to_string());
            // CDXC:AgentSandbox 2026-11-30 WHY:
            // Security review of PR #896, finding 3: this wrote `"/"="write"` on every platform. On Linux Codex cannot build that sandbox ("bwrap: Can't create file /.git", GitHub #726, the reason `codex_bypass_filesystem` exists), so a Native chat at the full level in the home folder, switched to Terminal there, got a Codex that could not open a conversation. It is the launch plan's own full-access profile now.
            let filesystem = crate::agents::codex_bypass_filesystem(cwd, &deny_paths, linux);
            (
                "ghostex-home",
                format!("{{filesystem={{{filesystem}}}, network={{enabled=true}}}}"),
            )
        } else {
            let roots = crate::agents::codex_workspace_roots(cwd, &deny_paths, linux);
            (
                "ghostex-home",
                crate::agents::codex_workspace_profile(&roots, &deny_paths, true),
            )
        };
        // Under a name of its own for this launch, so no config file can add to the profile
        // (`codex_profile_run_name` in server/src/agents/home_secret_folders.rs).
        let prof_name = crate::agents::codex_profile_run_name(prof_name);
        inner_args.push("-c".to_string());
        inner_args.push(format!("permissions.{prof_name}={prof_val}"));
        inner_args.push("-c".to_string());
        inner_args.push(format!("default_permissions=\"{prof_name}\""));
        if linux {
            inner_args.push("-c".to_string());
            inner_args.push(crate::agents::CODEX_TMPDIR_FLAG.to_string());
        }
    }
    // Last, as on a Terminal-based launch: Claude's `--mcp-config` takes several values.
    inner_args.extend(crate::connectors::cli_connector_tool_args(
        spec.family,
        full_gbot_terminal,
    ));
    if let Some(cwd) = cwd {
        inner_args.extend(crate::connectors::when_used_args(
            spec.family,
            profile,
            &envs,
            &inner_args,
            Path::new(cwd),
        ));
    }
    if spec.family == "claude" {
        inner_args.extend(slack_args(profile));
    }

    // A custom agent's terminal runs its own Command, as its Terminal-based launch does.
    if let Some((custom_envs, program, mut args)) = profile
        .custom_agent
        .as_deref()
        .and_then(super::custom_command::command_argv)
    {
        envs.extend(custom_envs);
        if read_only || !accept_all {
            super::custom_command::keep_own_mode(spec.family, profile.custom_agent_asks, &mut args);
        }
        args.extend(inner_args);
        return (envs, program, args);
    }

    if let Some(wrapper) = wrapper {
        let mut args = vec!["run".to_string(), wrapper.slot];
        if spec.family == "claude" {
            args.extend(
                crate::accounts::launch::claude_history_flags(wrapper.require_session)
                    .iter()
                    .map(|flag| flag.to_string()),
            );
        }
        if !inner_args.is_empty() {
            args.push("--".to_string());
            args.extend(inner_args);
        }
        return (envs, wrapper.bin, args);
    }

    let cli_bin = if spec.family == "opencode" {
        let home = crate::resume_lookup::home_dir();
        crate::agent_cli::opencode::opencode2_program(&home)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| spec.default_cli_bin.to_string())
    } else {
        spec.default_cli_bin.to_string()
    };

    (envs, cli_bin, inner_args)
}

#[cfg(test)]
mod claude_conversation_tests {
    use super::*;

    #[test]
    fn a_private_claude_wrapper_keeps_its_profile_on_a_terminal_switch() {
        let command = "cswap run 2 --no-share-history --require-session --";
        assert_eq!(
            account_wrapper_width("claude", &tokenize_cli_command(command)),
            6
        );
        let profile = AcpLaunchProfile {
            account_wrapper: account_wrapper_from_ghostex_account("claude", None, Some(command)),
            ..Default::default()
        };
        let (_, _, args) = build_cli_switch_argv_with_options(
            spec_for_family("claude").unwrap(),
            None,
            None,
            crate::acp::AcpApprovalLevel::Ask,
            false,
            &profile,
            None,
            None,
            None,
        );
        assert_eq!(
            &args[..4],
            ["run", "2", "--no-share-history", "--require-session"]
        );
    }

    fn switch_args(id: &str) -> Vec<String> {
        build_cli_switch_argv_with_options(
            spec_for_family("claude").expect("claude spec"),
            None,
            Some(id),
            crate::acp::AcpApprovalLevel::Ask,
            false,
            &AcpLaunchProfile::default(),
            None,
            None,
            None,
        )
        .2
    }

    #[test]
    fn a_native_chat_nobody_wrote_in_starts_fresh_under_its_own_id() {
        let id = uuid::Uuid::new_v4().to_string();
        let args = switch_args(&id);
        assert!(args
            .windows(2)
            .any(|pair| pair == ["--session-id", id.as_str()]));
        assert!(!args.iter().any(|arg| arg == "--resume"));
    }

    #[test]
    fn a_conversation_in_the_chats_own_claude_folder_counts_as_written() {
        let folder = std::env::temp_dir().join(format!("gx-claude-{}", uuid::Uuid::new_v4()));
        let project = folder.join("projects").join("-tmp-project");
        std::fs::create_dir_all(&project).expect("project folder");
        std::fs::write(project.join("abc.jsonl"), "{}\n").expect("transcript");
        assert!(claude_folder_holds(&folder, "abc"));
        assert!(!claude_folder_holds(&folder, "other"));
        std::fs::remove_dir_all(&folder).expect("remove the test folder");
    }

    #[test]
    fn a_written_conversation_is_resumed() {
        assert_eq!(claude_conversation_args("abc", true), ["--resume", "abc"]);
        assert_eq!(
            claude_conversation_args("abc", false),
            ["--session-id", "abc"]
        );
    }
}
