//! What `ghostex acp-host` is started with.

use super::*;

#[derive(Clone)]
pub(in crate::acp) struct HostArgs {
    pub(in crate::acp) family: String,
    pub(in crate::acp) cli_command: Option<String>,
    pub(in crate::acp) resume_session_id: Option<String>,
    pub(in crate::acp) fork_session: bool,
    pub(in crate::acp) read_only: bool,
    pub(in crate::acp) approval_level: Option<AcpApprovalLevel>,
    pub(in crate::acp) writable_roots: Vec<PathBuf>,
    pub(in crate::acp) model: Option<String>,
    pub(in crate::acp) effort: Option<String>,
    pub(in crate::acp) channel_secret_file: Option<String>,
    /// Open a resumed conversation now instead of at the first message (`driver_codex/`).
    pub(in crate::acp) open_now: bool,
    pub(in crate::acp) profile: AcpLaunchProfile,
}

pub(in crate::acp) fn parse_args(args: &[String]) -> Result<HostArgs, String> {
    let mut family = String::new();
    let mut cli_command = None;
    let mut resume_session_id = None;
    let mut fork_session = false;
    let mut read_only = false;
    let mut approval_level: Option<AcpApprovalLevel> = None;
    let mut writable_roots = Vec::new();
    let mut model = None;
    let mut effort = None;
    let mut channel_secret_file = None;
    let mut open_now = false;
    let mut wrapper_bin: Option<String> = None;
    let mut require_session = false;
    let mut wrapper_slot: Option<String> = None;
    let mut profile = AcpLaunchProfile::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--agent" => {
                i += 1;
                family = args.get(i).cloned().unwrap_or_default();
            }
            "--cli-command" => {
                i += 1;
                cli_command = args.get(i).cloned();
            }
            "--resume" => {
                i += 1;
                resume_session_id = args.get(i).cloned();
            }
            "--fork-session" => fork_session = true,
            "--read-only" => read_only = true,
            "--accept-all" => approval_level = Some(AcpApprovalLevel::FullAccess),
            "--approval-level" => {
                i += 1;
                let raw = args.get(i).map(String::as_str).unwrap_or_default();
                approval_level = Some(
                    AcpApprovalLevel::parse(raw)
                        .ok_or_else(|| format!("Unknown --approval-level value: {raw}"))?,
                );
            }
            "--writable-root" => {
                i += 1;
                if let Some(root) = args.get(i).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    writable_roots.push(PathBuf::from(root));
                }
            }
            "--model" => {
                i += 1;
                model = args.get(i).cloned();
            }
            "--effort" => {
                i += 1;
                effort = args.get(i).cloned();
            }
            "--account-wrapper-bin" => {
                i += 1;
                wrapper_bin = args.get(i).cloned();
            }
            "--account-require-session" => require_session = true,
            "--account-wrapper-slot" => {
                i += 1;
                wrapper_slot = args.get(i).cloned();
            }
            "--hub-id" => {
                i += 1;
                profile.hub_id = args.get(i).cloned();
            }
            "--connector-env" => {
                i += 1;
                if let Some(pair) = args.get(i) {
                    if let Some((k, v)) = pair.split_once('=') {
                        profile.connector_envs.push((k.to_string(), v.to_string()));
                    }
                }
            }
            "--append-system-prompt-file" => {
                i += 1;
                profile.append_system_prompt_file = args.get(i).cloned();
            }
            "--developer-instructions" => {
                i += 1;
                profile.developer_instructions = args.get(i).cloned();
            }
            "--developer-instructions-json" => {
                i += 1;
                if let Some(raw) = args.get(i) {
                    let decoded: String = serde_json::from_str(raw).map_err(|err| {
                        format!("Invalid --developer-instructions-json value: {err}")
                    })?;
                    profile.developer_instructions = Some(decoded);
                }
            }
            "--gbot-chat" => profile.gbot_chat = true,
            "--full-gbot-connectors" => profile.full_gbot_connectors = true,
            crate::acp::GBOT_API_CHAT_FLAG => profile.gbot_api_chat = true,
            "--gbot-computer-use-off" => profile.gbot_computer_use_off = true,
            "--lean-worker" => profile.lean_worker = true,
            "--chrome" => profile.claude_chrome = true,
            "--no-chrome" => profile.claude_chrome_off = true,
            "--hermes-profile" => {
                i += 1;
                if let Some(raw) = args
                    .get(i)
                    .map(|s| s.trim())
                    .filter(|s| super::hermes::is_valid_hermes_profile(s))
                {
                    profile.hermes_profile = Some(raw.to_string());
                }
            }
            "--kiro-agent" => {
                i += 1;
                if let Some(raw) = args
                    .get(i)
                    .map(|s| s.trim())
                    .filter(|s| super::family_options::is_valid_kiro_agent_name(s))
                {
                    profile.kiro_agent = Some(raw.to_string());
                }
            }
            "--add-dir" => {
                i += 1;
                if let Some(folder) = args.get(i).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    profile.claude_add_dirs.push(folder.to_string());
                }
            }
            "--claude-config-dir" => {
                i += 1;
                profile.claude_config_dir = args
                    .get(i)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
            "--custom-agent" => {
                i += 1;
                if let Some(id) = args
                    .get(i)
                    .map(|s| s.trim())
                    .filter(|s| super::custom_command::is_valid_custom_agent_id(s))
                {
                    profile.custom_agent = Some(id.to_string());
                }
            }
            "--custom-agent-asks" => profile.custom_agent_asks = true,
            "--channel-secret-file" => {
                i += 1;
                channel_secret_file = args.get(i).cloned();
            }
            super::OPEN_NOW_FLAG => open_now = true,
            other => return Err(format!("Unknown acp-host option: {other}")),
        }
        i += 1;
    }
    if family.is_empty() {
        return Err("acp-host requires --agent <family>.".to_string());
    }
    if let Some(slot) = wrapper_slot.filter(|s| super::spec::is_valid_account_wrapper_slot(s)) {
        // Ignore any caller-supplied `--account-wrapper-bin` path; `build_acp_server_argv` and
        // `build_cli_switch_argv_with_options` resolve the installed `cswap` / `xswap` binary
        // through Ghostex's own accounts helper after `host_lock` is acquired, so waiting on a
        // Windows `cswap` switch never delays acquiring the per-session host lock.
        let _ = wrapper_bin;
        if let Some(bin) = super::spec::account_wrapper_helper_name(&family) {
            profile.account_wrapper = Some(AcpAccountWrapper {
                bin: bin.to_string(),
                slot,
                require_session: family == "claude" && require_session,
            });
        }
    }
    Ok(HostArgs {
        family,
        cli_command,
        resume_session_id,
        fork_session,
        read_only,
        approval_level,
        writable_roots,
        model,
        effort,
        channel_secret_file,
        open_now,
        profile,
    })
}

/// CDXC:SideChats 2026-12-09 WHY:
/// A fork (a side chat or Fork) of a Native chat on the generic host opens a copy of the conversation through ACP `session/fork` (Antigravity 1.5 advertises `sessionCapabilities.fork`), which answers with the copy's id, ready for prompts. An agent without it is refused, never resumed in place: the side chat's questions would land in the main conversation.
/// SEE-ALSO: server/src/agents/fork.rs (the Antigravity arm), acp/driver_grok/process.rs (Grok's own fork call).
pub(super) fn fork_conversation(
    transport: &AcpTransport,
    supported: bool,
    source_id: &str,
    cwd: &str,
    params: Value,
) -> Result<Value, String> {
    if !supported {
        return Err(
            "This agent can't copy a conversation, so the side chat or fork could not start."
                .to_string(),
        );
    }
    let result = transport.call("session/fork", params, ACP_LOAD_TIMEOUT)?;
    let fork_id = result
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty() && *id != source_id);
    if fork_id.is_none() {
        return Err(format!(
            "The agent did not return a new conversation for the fork of {source_id} in {cwd}."
        ));
    }
    Ok(result)
}
