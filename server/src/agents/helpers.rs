use serde_json::{json, Map, Value};

use super::*;

use crate::domain::{read_project_id, read_session_id, DomainRepository, DomainStateError};

/// The CLI an agent row's icon says it is, as a start reads it: the icon's own agent, else the
/// agent a name of that spelling means (`kiro-cli`, `claude code`, `open-claude`, any case).
/// An icon that names no agent comes back as its own cleaned-up text.
///
/// CDXC:Security 2026-11-30 WHY:
/// One function for the start of a session (`resume_agent_family_id`), Switch Account (`configured_agent_family_id`) and the rules on what a caller other than the user's own devices may save on an agent row (`acp::approval::agent_row_icon_change_refused`, `agent_command_widens_reach`). When the rules compared only the plain names, an icon in another spelling was a CLI's row to a start and "another program" to the rules.
pub(crate) fn agent_icon_family(icon: &str) -> Option<String> {
    default_agent_icon_to_id(icon)
        .map(str::to_string)
        .or_else(|| normalize_agent_id(Some(icon)))
}

pub(crate) fn default_agent_icon_to_id(icon: &str) -> Option<&'static str> {
    match icon {
        "amp-cli" => Some("amp"),
        "antigravity-cli" => Some("antigravity"),
        "claude" => Some("claude"),
        "claude-cloud" => Some("claude-cloud"),
        "codebuddy" => Some("codebuddy"),
        "codex" => Some("codex"),
        "command-code" => Some("command-code"),
        "copilot" => Some("copilot"),
        "cursor-cli" => Some("cursor"),
        "mastra" => Some("mastra"),
        // Neon Hub (its logo, and its id where a row has no icon) runs OpenCode.
        "neon" | "neon-hub" => Some("opencode"),
        "devin" => Some("devin"),
        // CDXC:AgentProviders 2026-10-06 DECISION: "`empryo` is a built-in agent id, with `em` as a command alias. Custom agents whose icon is Empryo resolve to the `empryo` family." The alias folds live in normalize_agent_id (agents/identity/agent_ids.rs) and the hook and process tables.
        "empryo" => Some("empryo"),
        "dsh" => Some("dsh"),
        "factory-droid" => Some("droid"),
        "freebuff" => Some("freebuff"),
        "fx" => Some("fx"),
        "grok-build" => Some("grok"),
        "hermes-agent" => Some("hermes-agent"),
        "kimi" => Some("kimi"),
        "kiro" => Some("kiro"),
        "muse" => Some("muse"),
        "omp" => Some("omp"),
        "openclaude" => Some("openclaude"),
        "opencode" => Some("opencode"),
        "pi" => Some("pi"),
        "qoder" => Some("qoder"),
        "rovo-dev" => Some("rovodev"),
        "zcode" => Some("zcode"),
        _ => None,
    }
}

pub(crate) fn default_agent_command(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        "amp" => Some("amp"),
        "antigravity" => Some("agy"),
        "claude" => Some("claude"),
        "claude-cloud" => Some(crate::claude_cloud::CLAUDE_CLOUD_COMMAND),
        "codebuddy" => Some("codebuddy"),
        "codex" => Some("codex"),
        "command-code" => Some("commandcode"),
        "copilot" => Some("copilot"),
        "mastra" => Some("mastracode"),
        "neon-hub" => Some("opencode"),
        "devin" => Some("devin"),
        "droid" => Some("droid"),
        "dsh" => Some("dsh-tui"),
        "empryo" => Some("empryo"),
        "freebuff" => Some("freebuff"),
        "fx" => Some("fx"),
        "grok" => Some("grok"),
        "hermes-agent" => Some("hermes"),
        "kimi" => Some("kimi"),
        "kiro" => Some("kiro-cli chat --agent ghostex"),
        "muse" => Some("muse"),
        "omp" => Some("omp"),
        "openclaude" => Some("openclaude"),
        "opencode" => Some("opencode"),
        "pi" => Some("pi"),
        "qoder" => Some("qodercli"),
        "rovodev" => Some("rovo run"),
        "zcode" => Some("zcode"),
        _ => None,
    }
}

#[derive(Clone)]
pub(crate) struct LifecycleParams {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
}

pub(crate) fn read_lifecycle(
    params: &Map<String, Value>,
) -> Result<LifecycleParams, DomainStateError> {
    Ok(LifecycleParams {
        project_id: read_project_id(params)?,
        session_id: read_session_id(params)?,
    })
}

pub(crate) fn lifecycle_update(lifecycle: &LifecycleParams) -> Map<String, Value> {
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(lifecycle.project_id));
    update.insert("sessionId".to_string(), json!(lifecycle.session_id));
    update
}

pub(crate) fn require_project(
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> Result<Value, DomainStateError> {
    repository
        .get_project(project_id)?
        .ok_or_else(|| DomainStateError::not_found(format!("Project {project_id} does not exist.")))
}

pub(crate) fn require_session(
    repository: &DomainRepository<'_>,
    lifecycle: &LifecycleParams,
) -> Result<Value, DomainStateError> {
    repository
        .get_session(&lifecycle.project_id, &lifecycle.session_id)?
        .ok_or_else(|| {
            DomainStateError::not_found(format!(
                "Session {}/{} does not exist.",
                lifecycle.project_id, lifecycle.session_id
            ))
        })
}

pub(crate) fn read_required_text(
    value: Option<&Value>,
    field: &str,
) -> Result<String, DomainStateError> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::bad_request(format!("{field} is required.")))
}

pub(crate) fn read_text(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(crate) fn read_text_value(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(crate) fn read_text_from_map(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// The staged first input draft, kept exactly as written. Every other runtime
/// text is trimmed, but the draft's trailing space (`@/path/export.md `) is
/// what separates the mention from the prompt the user types after it.
pub(crate) fn read_first_user_input_draft(session: &Value) -> Option<String> {
    session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get(FIRST_USER_INPUT_DRAFT_KEY))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
}

pub(crate) fn object_field(value: &Value, key: &str) -> Map<String, Value> {
    value
        .get(key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn object_from_value(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

pub(crate) fn insert_optional_string(
    map: &mut Map<String, Value>,
    key: &str,
    value: Option<String>,
) {
    if let Some(value) = value {
        map.insert(key.to_string(), Value::String(value));
    }
}

pub(crate) fn insert_optional_from_params(
    target: &mut Map<String, Value>,
    params: &Map<String, Value>,
    key: &str,
) {
    if let Some(value) = params.get(key).cloned().filter(|value| !value.is_null()) {
        target.insert(key.to_string(), value);
    }
}

pub(crate) fn insert_truthy_from_params(
    target: &mut Map<String, Value>,
    params: &Map<String, Value>,
    key: &str,
) {
    if let Some(value) = params.get(key).cloned().filter(js_truthy_value) {
        target.insert(key.to_string(), value);
    }
}

pub(crate) fn js_truthy_value(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

pub(crate) fn read_session_target(session: &Value) -> Option<(String, String)> {
    Some((
        read_text_value(session, "projectId")?,
        read_text_value(session, "sessionId")?,
    ))
}

pub(crate) fn quote_shell_double_arg(value: &str) -> String {
    #[cfg(windows)]
    return crate::platform::shell::powershell_single_quote(value);
    #[cfg(not(windows))]
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`")
    )
}

/// `value` as one argument to a program on the shell line an agent's command runs in. On Windows a
/// value holding a double quote becomes a PowerShell expression, so write it as a whole word (see
/// `powershell_native_arg`); text for a cmdlet such as `Write-Host` takes `powershell_single_quote`.
pub(crate) fn quote_shell_arg(value: &str) -> String {
    #[cfg(windows)]
    return crate::platform::shell::powershell_native_arg(value);
    #[cfg(not(windows))]
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// CDXC:AgentProviders 2026-09-22 WHY:
/// Interrupting a restored CLI during an account switch is an intentional exit, not a failed resume. POSIX signal exit statuses must not launch the old account's fallback command while the switch is returning to the shell.
/// CDXC:PlatformSupport 2026-11-18 WHY:
/// GitHub #666: on Windows this runs while PowerShell 7's own module folder is out of `PSModulePath` (`agent_without_powershell7_modules` in zmx/scripts_windows.rs), and `Write-Host` was the first Microsoft.PowerShell.Utility cmdlet the shell met, so PowerShell 7 loaded Windows PowerShell 5.1's copy through a compatibility process that lived as long as the terminal (about 55 MB per restored agent). The two lines are written through the shell's own host, which needs no module.
pub(crate) fn wrap_restored_terminal_resume_command(
    command: &str,
    display_command: &str,
    fallback_command: Option<&str>,
) -> String {
    // CDXC:AgentProviders 2026-11-18 WHY:
    // On Windows the fallback never ran: `$?` after `& { … }` stays true in PowerShell 7 when the
    // agent exits 1 and when a resume lookup fails with Write-Error (checked in pwsh 7.6). The block
    // records its own last statement's `$?` together with `$LASTEXITCODE`, since `$?` also stays
    // true after a PowerShell function that ran the native CLI (the `codex` function in
    // zmx/codex_wrapper.rs, the default-login block in accounts/default_login.rs) and Write-Error
    // leaves `$LASTEXITCODE` at 0. A terminating error still stops the script, as before. As on
    // POSIX, an exit that is an interrupt (128 and up, or a negative NTSTATUS such as Ctrl+C's
    // 0xC000013A) is not a failed resume, and the same line announces the fallback.
    #[cfg(windows)]
    {
        let banner = format!(
            "$Host.UI.WriteLine('Restoring session...'); $Host.UI.WriteLine({}); ",
            crate::platform::shell::powershell_single_quote(display_command),
        );
        return match fallback_command.filter(|fallback| *fallback != command) {
            Some(fallback) => format!(
                "{banner}$global:LASTEXITCODE = 0; $ghostexRestore = @{{ Ok = $true }}; try {{ & {{ {command}\n$ghostexRestore.Ok = $? -and $LASTEXITCODE -eq 0 }}; if (-not $ghostexRestore.Ok -and $LASTEXITCODE -ge 0 -and $LASTEXITCODE -lt 128) {{ $Host.UI.WriteLine('Exact resume failed; trying saved fallback resume command.'); & {{ {fallback} }} }} }} finally {{ Remove-Item -LiteralPath Variable:ghostexRestore -ErrorAction Ignore }}"
            ),
            None => format!("{banner}& {{ {command} }}"),
        };
    }
    #[cfg(not(windows))]
    {
        let mut lines = vec![
            format!("printf '%s\\n' {}", quote_shell_arg("Restoring session...")),
            format!("printf '> %s\\n\\n' {}", quote_shell_arg(display_command)),
            "__ghostex_restore_resume_status=0".to_string(),
            "__ghostex_restore_resume_primary() {".to_string(),
            command.to_string(),
            "}".to_string(),
            "__ghostex_restore_resume_primary || __ghostex_restore_resume_status=$?".to_string(),
            "unset -f __ghostex_restore_resume_primary".to_string(),
        ];
        if let Some(fallback_command) = fallback_command.filter(|fallback| *fallback != command) {
            lines.extend([
                "if [ \"$__ghostex_restore_resume_status\" -ne 0 ] && [ \"$__ghostex_restore_resume_status\" -lt 128 ]; then".to_string(),
                format!(
                    "  printf '%s\\n' {}",
                    quote_shell_arg("Exact resume failed; trying saved fallback resume command.")
                ),
                "  __ghostex_restore_resume_status=0".to_string(),
                "  __ghostex_restore_resume_fallback() {".to_string(),
                fallback_command.to_string(),
                "  }".to_string(),
                "  __ghostex_restore_resume_fallback || __ghostex_restore_resume_status=$?".to_string(),
                "  unset -f __ghostex_restore_resume_fallback".to_string(),
                "fi".to_string(),
            ]);
        }
        lines.push("unset __ghostex_restore_resume_status".to_string());
        lines.join("\n")
    }
}

pub(crate) fn as_atuin_ignored_shell_input(command: &str) -> String {
    let text = command.trim_end_matches(['\r', '\n']);
    if text.starts_with(' ') {
        format!("{text}\r")
    } else {
        format!(" {text}\r")
    }
}

pub(crate) fn parse_json_object(text: &str) -> Value {
    serde_json::from_str::<Value>(text).unwrap_or(Value::Null)
}

pub(crate) fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn sql_error(error: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite agent-state error: {error}"),
    }
}

/// CDXC:AgentLauncher 2026-10-28 DECISION:
/// Ghostex starts DeepSeek Harness without dsh-tui's launchpad (`DSH_TUI_NO_LAUNCHPAD=1`), on new sessions and resumes alike (coordinator for the user, who said to decide small things: "yes, start DeepSeek Harness sessions with DSH_TUI_NO_LAUNCHPAD=1"). The launchpad's input box is one line, so a multi-line first message sent from the chat arrived with its lines joined (seen live 2026-10-28); without it dsh-tui opens on its chat page, whose input keeps them.
/// Without the launchpad a fresh launch opened dsh-tui's one-time workspace home instead (also seen live): dsh-tui shows it unless the launch names a workspace, which its own `dst` launchers do with `DSH_TUI_WORKSPACE_TARGET` set to the current folder. Ghostex starts the session in its folder already, so it names `.`.
/// The variables are set for this command only, the way a Claude or Codex resume sets its profile folder (`env NAME=value` on macOS and Linux, `$env:NAME=value;` in PowerShell), and a command that already names the launchpad switch is left alone.
pub(crate) fn with_dsh_launch_env(command: &str) -> String {
    // Every DeepSeek Harness launch passes here, so its chat plugin is current before dsh-tui
    // reads its profile (CDXC:DshChatChannel 2026-11-05 in dsh_chat_plugin.rs).
    crate::dsh_chat_plugin::ensure_dsh_chat_plugin();
    if command.trim().is_empty() || command.contains("DSH_TUI_NO_LAUNCHPAD") {
        return command.to_string();
    }
    if cfg!(windows) {
        format!("$env:DSH_TUI_NO_LAUNCHPAD='1'; $env:DSH_TUI_WORKSPACE_TARGET='.'; {command}")
    } else {
        format!("env DSH_TUI_NO_LAUNCHPAD=1 DSH_TUI_WORKSPACE_TARGET=. {command}")
    }
}

#[cfg(test)]
mod dsh_launch_tests {
    use super::*;

    #[test]
    fn deepseek_harness_starts_without_its_launchpad_once() {
        let command = with_dsh_launch_env("dsh-tui --resume abc");
        if cfg!(windows) {
            assert_eq!(
                command,
                "$env:DSH_TUI_NO_LAUNCHPAD='1'; $env:DSH_TUI_WORKSPACE_TARGET='.'; dsh-tui --resume abc"
            );
        } else {
            assert_eq!(
                command,
                "env DSH_TUI_NO_LAUNCHPAD=1 DSH_TUI_WORKSPACE_TARGET=. dsh-tui --resume abc"
            );
        }
        assert_eq!(with_dsh_launch_env(&command), command);
        assert_eq!(
            crate::agents::infer_agent_id_from_command(&command).as_deref(),
            Some("dsh")
        );
    }
}
