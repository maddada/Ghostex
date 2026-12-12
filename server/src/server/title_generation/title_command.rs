use super::*;

/// CDXC:SessionTitles 2026-09-15 WHY:
/// History lookup needs the transcript family, including custom Claude profiles, using the same resolver as chat without changing the session identity helper shared by other callers.
pub(crate) fn session_history_title_source(session: &Value) -> Option<String> {
    let agent = crate::session_chat_follower::session_chat_agent_for_session(session)?;
    if !crate::agent_transcripts::agent_supports_session_history_title_source(Some(agent.as_str()))
    {
        return None;
    }
    let prompts = crate::agent_transcripts::recent_session_user_prompts(
        &agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    );
    build_session_history_title_source(&prompts)
}

pub(crate) fn build_session_history_title_source(prompts: &[String]) -> Option<String> {
    let mut recent: Vec<String> = prompts
        .iter()
        .rev()
        .take(GXSERVER_SESSION_HISTORY_TITLE_SOURCE_MESSAGE_COUNT)
        .map(|prompt| {
            js_string_slice_prefix(
                crate::coordinators::strip_agent_message_header(prompt),
                GXSERVER_SESSION_HISTORY_TITLE_SOURCE_MESSAGE_MAX_LENGTH,
            )
            .trim()
            .to_string()
        })
        .collect();
    recent.reverse();
    let joined = recent.join("\n\n");
    let trimmed = joined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub(crate) async fn generate_first_prompt_session_title(
    state: &AppState,
    cwd: Option<&str>,
    prompt: &str,
    source_max_length: usize,
    session: &Value,
) -> Result<String, String> {
    let source_text = js_string_slice_prefix(prompt, source_max_length);
    run_title_generation(
        state,
        cwd,
        build_first_prompt_title_generation_prompt(&source_text),
        session,
    )
    .await
}

/// Names an untitled board task with the Title Generation Agent, using a prompt for task names
/// rather than the session-title one.
pub(crate) async fn generate_task_title(
    state: &AppState,
    cwd: Option<&str>,
    prompt: &str,
    source_max_length: usize,
    session: &Value,
) -> Result<String, String> {
    let source_text = js_string_slice_prefix(prompt, source_max_length);
    run_title_generation(
        state,
        cwd,
        build_task_title_generation_prompt(&source_text),
        session,
    )
    .await
}

/// The `sessionTitleGenerationAgent` value that turns the Quick tasks model off.
pub(crate) const QUICK_TASKS_OFF: &str = "off";
/// What a quick task answers while the Quick tasks model is off.
pub(crate) const QUICK_TASKS_OFF_MESSAGE: &str =
    "Quick tasks are off. Turn them on in Settings > Agents > Quick tasks model.";

/// Whether the Quick tasks model is off in `settings`.
///
/// CDXC:SessionTitles 2026-12-09 DECISION:
/// User (Q974, "Add an explicit Off choice"): the Quick tasks model gets an Off choice in its picker, instead of only reading "Unavailable (<name>)" when its agent is switched off. Off is the value `off` of the same key, so older apps keep the key; an older gxserver reads it as the default agent. gxserver checks this computer's settings before every quick task: the automatic names are skipped quietly, and Generate name, Catch me up and untitled board items answer [`QUICK_TASKS_OFF_MESSAGE`].
pub(crate) fn quick_tasks_off(settings: &Value) -> bool {
    settings
        .get("sessionTitleGenerationAgent")
        .and_then(Value::as_str)
        == Some(QUICK_TASKS_OFF)
}

/// [`quick_tasks_off`] for this computer's settings file.
pub(crate) fn quick_tasks_off_here(paths: &GxserverPaths) -> bool {
    quick_tasks_off(&crate::session_chat_catch_up::read_settings(paths))
}

pub(crate) async fn run_title_generation(
    state: &AppState,
    cwd: Option<&str>,
    generation_prompt: String,
    session: &Value,
) -> Result<String, String> {
    if quick_tasks_off_here(&state.paths) {
        return Err(QUICK_TASKS_OFF_MESSAGE.to_string());
    }
    let agent = normalize_title_generation_agent(
        read_runtime_text(session, "firstPromptTitleGenerationAgent").as_deref(),
    );
    let command = read_title_generation_command(session, &agent)?;
    let (agent, command) = without_agy_title_command(agent, command);
    // The job names its own account; see `one_shot_command` in accounts/launch.rs.
    let command = crate::accounts::launch::one_shot_command(state, &agent, &command, Some(session));
    let pick = title_model_pick(&state.paths, &agent);
    // See CDXC:SessionTitles 2026-10-17 on `title_generation_shell_command`.
    let (shell_command, stdin) =
        title_generation_shell_command(&agent, &command, &pick, generation_prompt)?;
    let shell = command_shell();
    let (shell_args, stdout_marker) = shell.interactive_command_output_args(&shell_command);
    let mut child = Command::new(&shell.executable);
    crate::platform::process::NoConsoleWindow::no_console_window(&mut child);
    child.args(shell_args);
    child.current_dir(cwd.unwrap_or_else(|| state.paths.home_dir.to_str().unwrap_or(".")));
    child.envs(internal_prompt_generation_environment(
        &state.paths.home_dir,
    ));
    child.stdin(if stdin.is_some() {
        std::process::Stdio::piped()
    } else {
        std::process::Stdio::null()
    });
    child.stdout(std::process::Stdio::piped());
    child.stderr(std::process::Stdio::piped());
    child.kill_on_drop(true);
    let mut process = child
        .spawn()
        .map_err(|error| format!("title generation failed: {error}"))?;
    if let (Some(prompt), Some(mut pipe)) = (stdin, process.stdin.take()) {
        use tokio::io::AsyncWriteExt;
        // A CLI that exits before reading its prompt closes the pipe; its exit status says why.
        let _ = pipe.write_all(prompt.as_bytes()).await;
        drop(pipe);
    }
    let output = tokio::time::timeout(
        Duration::from_millis(GXSERVER_FIRST_PROMPT_TITLE_GENERATION_TIMEOUT_MS),
        process.wait_with_output(),
    )
    .await
    .map_err(|_| "title generation timed out".to_string())?
    .map_err(|error| format!("title generation failed: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "title generation exited {:?}",
            output.status.code()
        ));
    }
    // See CDXC:SessionTitles 2026-12-08 on `interactive_command_output_args` and `strip_terminal_escapes`.
    parse_generated_session_title_text(&crate::platform::shell::extract_interactive_command_stdout(
        &String::from_utf8_lossy(&output.stdout),
        &stdout_marker,
    ))
}

/// CDXC:SessionTitles 2026-09-11 WHY:
/// Pi generates titles through its non-interactive print mode (`pi -p`), verified against the real binary; before that a machine with only that CLI fell back to the Codex default, which was not installed (GitHub issue #125).
/// Pi gets `--no-tools --no-context-files --no-session` so a title prompt never runs tools, loads AGENTS.md, or leaves a session behind.
/// CDXC:AgentProviders 2026-11-27 DECISION: User (Q5212, "Remove it"): Antigravity is no longer a
/// Title Generation Agent (titles and Catch me up). `agy -p` is a model call on the user's account
/// outside ACP; a saved Antigravity pick reads as the default.
/// CDXC:SessionTitles 2026-10-07 WHY:
/// Empryo generates titles through `empryo --headless` (verified against 3.9.1-beta: a one-line title in about ten seconds, read from stdin); `--no-genome` and `--marionette-mode none` skip the repo map and the prompt pre-pass, `--max-steps 1` keeps it from running tools, and it saves no session without `--save-session`. Without it the Rename dialog offered Empryo, remembered it, and every Generate Name failed with "Choose a configured agent that supports name generation" (seen live 2026-10-07). It passes no `--effort`: the title runs on the user's default model, and Empryo rejects an effort that model lacks.
/// SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/agents/model.rs `title_generation_preview`, which must preview the same commands.
pub(crate) fn normalize_title_generation_agent(value: Option<&str>) -> String {
    match value {
        Some(agent) if is_title_generation_agent(agent) => agent.to_string(),
        _ => "claude".to_string(),
    }
}

/// The agents that can generate a title (no Antigravity since 2026-11-27, Q5212).
pub(crate) fn is_title_generation_agent(agent: &str) -> bool {
    matches!(
        agent,
        "codex" | "cursor" | "claude" | "grok" | "pi" | "empryo" | "custom"
    )
}

/// The title agent and command to run: Claude's when `command` runs agy (Q5229, "Refuse it":
/// CDXC:AgentProviders 2026-11-27 in packages/gx-core/src/sidebar_actions/generate_title.rs).
pub(crate) fn without_agy_title_command(agent: String, command: String) -> (String, String) {
    if ghostex_gx_core::title_command_runs_agy(&command) {
        ("claude".to_string(), "claude".to_string())
    } else {
        (agent, command)
    }
}

/// CDXC:AgentProviders 2026-11-27 WHY: A session saved before Antigravity left the Title
/// Generation Agents holds `antigravity` plus `agy`; the agent read as `claude` but the saved
/// `agy` still ran with Claude's flags, outside ACP. The saved command is the binary of the saved
/// agent, so it is used only when that agent is the one the job runs.
pub(crate) fn read_title_generation_command(
    session: &Value,
    agent: &str,
) -> Result<String, String> {
    let saved_agent = read_runtime_text(session, "firstPromptTitleGenerationAgent");
    if saved_agent.as_deref() == Some(agent) {
        if let Some(command) = read_runtime_text(session, "firstPromptTitleGenerationCommand") {
            return Ok(command);
        }
    }
    match agent {
        "codex" => Ok("codex".to_string()),
        "cursor" => Ok("cursor-agent".to_string()),
        "claude" => Ok("claude".to_string()),
        "grok" => Ok("grok".to_string()),
        "pi" => Ok("pi".to_string()),
        "empryo" => Ok("empryo".to_string()),
        "custom" => Err("Custom title generation command is not configured.".to_string()),
        _ => Ok("claude".to_string()),
    }
}

/// CDXC:SessionTitles 2026-10-17 WHY:
/// The title job gave Codex, Claude, Empryo and a custom command their prompt through a POSIX heredoc (`codex exec … <<'DELIM'`), which PowerShell, the Windows command shell, cannot run, so Generate Name and the automatic title failed silently for them on Windows (seen with Codex 0.163 on 2026-10-17). The prompt now goes to the CLI's stdin, as Catch me up does (session_chat_catch_up.rs), and an argument prompt is quoted for the shell that runs it.
fn title_generation_shell_command(
    agent: &str,
    command: &str,
    pick: &TitleModelPick,
    prompt: String,
) -> Result<(String, Option<String>), String> {
    if let Some(stdin_command) = stdin_title_generation_command(agent, command, pick) {
        return Ok((stdin_command, Some(prompt)));
    }
    argument_title_generation_command(
        agent,
        command,
        pick,
        &crate::session_chat_catch_up::quote_prompt_argument(&prompt),
    )
    .map(|command| (command, None))
    .ok_or_else(|| format!("Unsupported title generation agent: {agent}"))
}

/// The model and effort picked for the Title Generation Agent (`sessionTitleGenerationModel` and
/// `sessionTitleGenerationEffort`), each `None` when the agent's own title default applies.
///
/// CDXC:SessionTitles 2026-12-08 DECISION:
/// User, on the Title Generation Agent row: "i want this to also use the picker we have that offers all agents and all efforts (the one we show in the chat box of the app)". The row opens the new session's model picker (server/src/server/title_agent_menu.rs) and saves an agent, a model and an effort; the title job, Generate Name, Catch me up and board item titles run on that model and effort. An empty pick keeps each agent's cheap title default (Haiku 5.5 low, GPT 6 Luna low, Grok 4.5 low, Pi's thinking low). The pick applies only while its agent is the saved Title Generation Agent, so a session created on another agent keeps that agent's default. Empryo's headless run takes neither (its flags are unverified) and Cursor takes the model only (its effort lives in the model id).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TitleModelPick {
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
}

/// The saved pick for `agent` (`TitleModelPick::default()` when another agent is saved).
pub(crate) fn title_model_pick(paths: &GxserverPaths, agent: &str) -> TitleModelPick {
    let settings = crate::session_chat_catch_up::read_settings(paths);
    title_model_pick_from_settings(&settings, agent)
}

pub(crate) fn title_model_pick_from_settings(settings: &Value, agent: &str) -> TitleModelPick {
    if settings
        .get("sessionTitleGenerationAgent")
        .and_then(Value::as_str)
        != Some(agent)
    {
        return TitleModelPick::default();
    }
    let read = |key: &str| {
        settings
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    TitleModelPick {
        model: read("sessionTitleGenerationModel"),
        effort: read("sessionTitleGenerationEffort"),
    }
}

/// `command` with the pick's model and effort in place of the title default's (Empryo and a custom
/// command take neither, Cursor the model only). A command the override cannot rewrite keeps the
/// default rather than failing the title.
fn with_title_pick(command: String, agent: &str, pick: &TitleModelPick) -> String {
    let (model, effort) = match agent {
        "claude" | "codex" | "grok" | "pi" => (pick.model.as_deref(), pick.effort.as_deref()),
        "cursor" => (pick.model.as_deref(), None),
        _ => return command,
    };
    if model.is_none() && effort.is_none() {
        return command;
    }
    crate::agents::with_agent_model_options(&command, agent, model, effort).unwrap_or(command)
}

/// The command for an agent that takes its prompt as an argument (Cursor, Grok and Pi), with
/// `quoted_prompt` already quoted for the shell that runs it.
pub(crate) fn argument_title_generation_command(
    agent: &str,
    command: &str,
    pick: &TitleModelPick,
    quoted_prompt: &str,
) -> Option<String> {
    let command = match agent {
        "cursor" => format!(
            "{} --print --mode ask --trust --model cursor-grok-4.5-low --output-format text",
            one_shot_text_job_command(command, "cursor")
        ),
        "grok" => format!(
            "{command} --model grok-4.5 --reasoning-effort low --output-format plain --no-alt-screen --no-plan --no-subagents --disable-web-search --no-memory --permission-mode dontAsk --deny '*' --system-prompt-override 'You are a one-shot plain-text generator. Ignore all workspace instructions, CLAUDE.md, and AGENTS.md rules. Never call any tools or read any files. Output only the final answer with no preamble.' --max-turns 1 --single"
        ),
        "pi" => format!(
            "{command} -p --no-session --no-tools --no-context-files --thinking low"
        ),
        _ => return None,
    };
    Some(format!(
        "{} {quoted_prompt}",
        with_title_pick(command, agent, pick)
    ))
}

/// The command for an agent that reads its prompt from stdin (Codex, Claude, Empryo and a custom
/// command), without the prompt; `None` for the agents that take it as an argument.
pub(crate) fn stdin_title_generation_command(
    agent: &str,
    command: &str,
    pick: &TitleModelPick,
) -> Option<String> {
    let command = match agent {
        "codex" => {
            let command = one_shot_text_job_command(command, "codex");
            // Without the tools a title never needs (CDXC:AgentProviders 2026-11-20 in
            // agents/codex_lean.rs).
            let lean = crate::agents::lean_codex_flags();
            format!(
                "{command} exec --sandbox read-only --ephemeral --skip-git-repo-check -m gpt-6-luna -c 'model_reasoning_effort=\"low\"'{lean}"
            )
        }
        "claude" => {
            let command = one_shot_text_job_command(command, "claude");
            // CDXC:SessionTitles 2026-10-08 DECISION: User: "I want you to switch from haiku 4.5 to 5.5 for anything we used haiku for in this app (auto title etc)". The explicit id keeps an older CLI, whose `haiku` alias still means 4.5, from titling with 4.5.
            // `--no-session-persistence`: like Codex's `--ephemeral`, no transcript is written, so
            // the job never comes back as a sidebar session (`external_sessions` imports Claude
            // transcripts by their folder).
            format!("{command} -p --permission-mode dontAsk --model claude-haiku-5-5 --effort low --no-session-persistence")
        }
        "empryo" => {
            format!("{command} --headless --quiet --no-genome --marionette-mode none --max-steps 1")
        }
        "custom" => command.to_string(),
        _ => return None,
    };
    Some(with_title_pick(command, agent, pick))
}

pub(crate) fn build_first_prompt_title_generation_prompt(source_text: &str) -> String {
    [
        "Write a concise session title that summarizes the user's text.",
        "Return plain text only.",
        "Rules:",
        "- keep it specific and scannable",
        "- prefer 2 to 4 words when possible",
        &format!(
            "- must be fewer than {} characters",
            GXSERVER_GENERATED_SESSION_TITLE_MAX_LENGTH + 1
        ),
        "- do not abbreviate with ellipses",
        "- do not use quotes, markdown, or commentary",
        "- do not end with punctuation",
        "- focus on the task, bug, feature, or topic",
        "",
        "User text:",
        source_text,
        "",
        "Output handling:",
        "- Produce only the final session title.",
        "- Do not wrap the result in backticks.",
        "- Print only the final result to stdout.",
    ]
    .join("\n")
}

pub(crate) fn build_task_title_generation_prompt(source_text: &str) -> String {
    [
        "Write a short task name for the to-do item described in the text below.",
        "Return plain text only.",
        "Rules:",
        "- start with an imperative verb (Fix, Add, Remove, Update, Investigate)",
        "- prefer 3 to 6 words",
        &format!(
            "- must be fewer than {} characters",
            GXSERVER_GENERATED_SESSION_TITLE_MAX_LENGTH + 1
        ),
        "- name the work to be done, not a conversation or session",
        "- do not abbreviate with ellipses",
        "- do not use quotes, markdown, or commentary",
        "- do not end with punctuation",
        "",
        "Task text:",
        source_text,
        "",
        "Output handling:",
        "- Produce only the final task name.",
        "- Do not wrap the result in backticks.",
        "- Print only the final result to stdout.",
    ]
    .join("\n")
}

pub(crate) fn parse_generated_session_title_text(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    let normalized = if trimmed.starts_with("```") && trimmed.ends_with("```") {
        trimmed
            .trim_start_matches('`')
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end_matches('`')
            .trim()
            .to_string()
    } else {
        trimmed.to_string()
    };
    let Some(line) = normalized.lines().find(|line| {
        let trimmed = line.trim();
        !trimmed.is_empty() && !crate::agents::is_shell_warning_title(trimmed)
    }) else {
        return Err("Title generation returned an empty session title.".to_string());
    };
    let sanitized = line
        .trim()
        .trim_matches(['"', '\'', '`'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(['.', '…'])
        .trim()
        .to_string();
    if sanitized.is_empty() || crate::agents::is_shell_warning_title(&sanitized) {
        return Err("Title generation returned an empty session title.".to_string());
    }
    Ok(clamp_generated_session_title_length(&sanitized))
}

pub(crate) fn clamp_generated_session_title_length(value: &str) -> String {
    if js_string_length(value) <= GXSERVER_GENERATED_SESSION_TITLE_MAX_LENGTH {
        return value.to_string();
    }
    let mut candidate = String::new();
    for word in value.split_whitespace() {
        let next = if candidate.is_empty() {
            word.to_string()
        } else {
            format!("{candidate} {word}")
        };
        if js_string_length(&next) > GXSERVER_GENERATED_SESSION_TITLE_MAX_LENGTH {
            break;
        }
        candidate = next;
    }
    if candidate.is_empty() {
        js_string_slice_prefix(value, GXSERVER_GENERATED_SESSION_TITLE_MAX_LENGTH)
            .trim()
            .to_string()
    } else {
        candidate
    }
}

/*
CDXC:SessionTitles 2026-06-22-07:21:
TypeScript title caps use JavaScript string length and slice semantics, so Rust must count UTF-16 code units rather than Unicode scalar values for first-prompt source text and generated session titles. Rust strings cannot store lone surrogate halves; when a JS slice would expose one, use the replacement character that Node writes at the UTF-8 boundary.
*/
pub(crate) fn js_string_length(text: &str) -> usize {
    text.encode_utf16().count()
}

pub(crate) fn js_string_slice_prefix(text: &str, max_code_units: usize) -> String {
    let mut output = String::new();
    let mut code_units = 0usize;
    for ch in text.chars() {
        let width = ch.len_utf16();
        if code_units + width > max_code_units {
            if code_units < max_code_units {
                output.push(char::REPLACEMENT_CHARACTER);
            }
            break;
        }
        output.push(ch);
        code_units += width;
        if code_units == max_code_units {
            break;
        }
    }
    output
}

pub(crate) fn internal_prompt_generation_environment(
    home_dir: &std::path::Path,
) -> Vec<(String, String)> {
    /*
    CDXC:SessionTitles 2026-06-24-16:11:
    Background title and commit-message generation must not inherit active
    Ghostex session identity. Clear session-binding variables and mark the
    process as internal so installed agent hooks do not attach generated prompt
    runs to user-restorable terminal sessions.
    */
    let mut environment = std::env::vars().collect::<std::collections::HashMap<_, _>>();
    for key in [
        "ANSI_COLORS_DISABLED",
        "NO_COLOR",
        "NODE_DISABLE_COLORS",
        "GHOSTEX_GLOBAL_SESSION_REF",
        "GHOSTEX_GXSERVER_AUTH_TOKEN_FILE",
        "GHOSTEX_GXSERVER_BASE_URL",
        "GHOSTEX_GXSERVER_PROTOCOL_VERSION",
        "GHOSTEX_SESSION_ID",
        "GHOSTEX_SESSION_STATE_FILE",
        "GHOSTEX_WORKSPACE_ID",
        "GHOSTEX_WORKSPACE_ROOT",
        "VSMUX_SESSION_ID",
        "VSMUX_SESSION_STATE_FILE",
        "VSMUX_WORKSPACE_ID",
        "VSMUX_WORKSPACE_ROOT",
        "ghostex_SESSION_STATE_FILE",
        "ghostex_WORKSPACE_ID",
        "ghostex_WORKSPACE_ROOT",
    ] {
        environment.remove(key);
    }
    environment.insert("HOME".to_string(), home_dir.to_string_lossy().to_string());
    environment.insert(
        "GHOSTEX_INTERNAL_PROMPT_GENERATION".to_string(),
        "1".to_string(),
    );
    environment.insert(
        "GHOSTEX_INTERNAL_TITLE_GENERATION".to_string(),
        "1".to_string(),
    );
    // CDXC:AgentProviders 2026-11-02 WHY: See `AGY_BACKGROUND_AUTO_UPDATE_OFF` (issue #397): these
    // jobs ran `agy -p` out of sight. Antigravity is no Title Generation Agent since 2026-11-27
    // (Q5212); the switch stays so a custom command that runs agy still doesn't update it.
    let (key, value) = crate::agent_hooks::probing::AGY_BACKGROUND_AUTO_UPDATE_OFF;
    environment.insert(key.to_string(), value.to_string());
    environment.into_iter().collect()
}

pub(crate) fn quote_shell_arg(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod agy_update_tests {
    use super::internal_prompt_generation_environment;

    #[test]
    fn background_prompt_jobs_turn_agy_auto_update_off() {
        let environment = internal_prompt_generation_environment(std::path::Path::new("/home/x"));
        assert!(environment.contains(&(
            "AGY_CLI_DISABLE_AUTO_UPDATE".to_string(),
            "true".to_string()
        )));
    }
}

#[cfg(test)]
mod saved_command_tests {
    use super::{normalize_title_generation_agent, read_title_generation_command};
    use crate::server::title_generation::manual_title_generator;
    use serde_json::{json, Map, Value};

    fn session(agent: &str, command: &str) -> Value {
        json!({"runtimeSettings": {
            "firstPromptTitleGenerationAgent": agent,
            "firstPromptTitleGenerationCommand": command,
        }})
    }

    fn job_command(session: &Value) -> Result<String, String> {
        let agent = normalize_title_generation_agent(
            session["runtimeSettings"]["firstPromptTitleGenerationAgent"].as_str(),
        );
        read_title_generation_command(session, &agent)
    }

    #[test]
    fn saved_antigravity_agy_command_never_runs_for_titles() {
        assert_eq!(
            job_command(&session("antigravity", "agy")).unwrap(),
            "claude"
        );
        assert_eq!(
            job_command(&session("antigravity", "/opt/bin/agy --profile x")).unwrap(),
            "claude"
        );
    }

    #[test]
    fn saved_command_of_the_saved_agent_is_kept() {
        assert_eq!(
            job_command(&session("claude", "claude-wrapper --profile work")).unwrap(),
            "claude-wrapper --profile work"
        );
        assert_eq!(
            job_command(&session("custom", "my-titler")).unwrap(),
            "my-titler"
        );
        assert_eq!(job_command(&json!({})).unwrap(), "claude");
    }

    fn params(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn generate_name_drops_an_antigravity_request() {
        assert_eq!(
            manual_title_generator(&params(json!({"agentId": "antigravity", "command": "agy"}))),
            (None, None)
        );
        assert_eq!(
            manual_title_generator(&params(json!({"command": "agy"}))),
            (None, None)
        );
        assert_eq!(
            manual_title_generator(&params(json!({"agentId": "codex", "command": "codex"}))),
            (Some("codex".to_string()), Some("codex".to_string()))
        );
    }
}

#[cfg(test)]
mod summary_agent_tests {
    use crate::session_chat_catch_up::summary_agent;
    use serde_json::json;

    #[test]
    fn a_custom_command_that_runs_agy_titles_with_claude() {
        for typed in [
            "agy -p",
            "/usr/local/bin/agy -p --model x",
            "sh -c 'agy -p'",
        ] {
            let settings = json!({
                "sessionTitleGenerationAgent": "custom",
                "customSessionTitleGenerationCommand": typed,
            });
            let (agent, command) = summary_agent(&settings, &json!({})).unwrap();
            assert_eq!(
                (agent.as_str(), command.as_str()),
                ("claude", "claude"),
                "{typed}"
            );
        }
        let (agent, command) =
            super::without_agy_title_command("custom".to_string(), "agy -p".to_string());
        assert_eq!((agent.as_str(), command.as_str()), ("claude", "claude"));
    }

    #[test]
    fn custom_setting_runs_the_typed_command() {
        let settings = json!({
            "sessionTitleGenerationAgent": "custom",
            "customSessionTitleGenerationCommand": "my-titler --short",
        });
        let (agent, command) = summary_agent(&settings, &json!({})).unwrap();
        assert_eq!(
            (agent.as_str(), command.as_str()),
            ("custom", "my-titler --short")
        );
    }

    #[test]
    fn saved_antigravity_session_titles_with_claude() {
        let session = json!({"runtimeSettings": {
            "firstPromptTitleGenerationAgent": "antigravity",
            "firstPromptTitleGenerationCommand": "agy",
        }});
        let (agent, command) = summary_agent(&json!({}), &session).unwrap();
        assert_eq!((agent.as_str(), command.as_str()), ("claude", "claude"));
    }
}

#[cfg(test)]
mod agy_title_command_tests {
    use ghostex_gx_core::title_command_runs_agy;

    /// Q5229: a title command that runs agy anywhere in it is refused (the same table as
    /// packages/gx-core/src/sidebar_actions/generate_title.rs).
    #[test]
    fn a_title_command_that_runs_agy_is_found() {
        for command in [
            "agy",
            "agy -p --model x",
            "/opt/homebrew/bin/agy -p",
            "C:\\Users\\sam\\AppData\\Local\\agy\\bin\\agy.exe -p",
            "& 'C:\\agy\\bin\\agy.cmd' -p",
            "FOO=1 agy -p",
            "env AGY_X=1 agy",
            "sh -c 'agy -p'",
            "cat | AGY -p",
        ] {
            assert!(title_command_runs_agy(command), "{command}");
        }
        for command in [
            "claude -p",
            "my-titler --short",
            "agyle",
            "python3 titles.py",
            "",
        ] {
            assert!(!title_command_runs_agy(command), "{command}");
        }
    }
}
