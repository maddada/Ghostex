//! `ctx.ai.quick(prompt)`: one answer from the user's Quick tasks model, through the same agent
//! commands Catch Me Up and the session titles use (session_chat_catch_up.rs, title_generation/).

use serde_json::json;

use crate::server::{argument_title_generation_command, stdin_title_generation_command, AppState};

/// The longest prompt a script may send; an agent that takes it as an argument gets less (its
/// command line has a limit, Windows' especially).
const PROMPT_MAX_CHARS: usize = 40_000;
const ARGUMENT_PROMPT_MAX_CHARS: usize = 8_000;

/// The longest prompt today's Background model takes, for a caller that builds its prompt to fit
/// instead of having the end cut off.
pub(crate) fn prompt_max_chars(state: &AppState) -> Result<usize, String> {
    let settings = crate::session_chat_catch_up::read_settings(&state.paths);
    let resolved = crate::server::title_generation::resolve_background_model_for_state(
        state,
        &settings,
        &json!({}),
    )?;
    Ok(
        match stdin_title_generation_command(&resolved.agent, &resolved.command, &resolved.pick) {
            Some(_) => PROMPT_MAX_CHARS,
            None => ARGUMENT_PROMPT_MAX_CHARS,
        },
    )
}

#[crate::one_copy]
pub(crate) async fn ask(state: &AppState, prompt: &str, title: &str) -> Result<String, String> {
    if prompt.trim().is_empty() {
        return Err("ai.quick needs a prompt.".to_string());
    }
    let settings = crate::session_chat_catch_up::read_settings(&state.paths);
    // Off answers QUICK_TASKS_OFF_MESSAGE (title_generation/title_command.rs).
    let resolved = crate::server::title_generation::resolve_background_model_for_state(
        state,
        &settings,
        &json!({}),
    )?;
    let agent = resolved.agent;
    let command = resolved.command;
    let account_command = crate::accounts::launch::one_shot_command(state, &agent, &command, None);
    let pick = resolved.pick;
    let (shell_command, stdin) =
        match stdin_title_generation_command(&agent, &account_command, &pick) {
            Some(shell_command) => (
                shell_command,
                Some(prompt.chars().take(PROMPT_MAX_CHARS).collect::<String>()),
            ),
            None => {
                let prompt: String = prompt.chars().take(ARGUMENT_PROMPT_MAX_CHARS).collect();
                let shell_command = argument_title_generation_command(
                    &agent,
                    &account_command,
                    &pick,
                    &crate::session_chat_catch_up::quote_prompt_argument(&prompt),
                )
                .ok_or_else(|| format!("The Background model {agent} can't answer prompts."))?;
                (shell_command, None)
            }
        };
    let output = crate::session_chat_catch_up::run_agent(
        state,
        None,
        &shell_command,
        stdin,
        &crate::session_chat_catch_up::agent_label(&agent),
        &command,
        title,
    )
    .await
    .map_err(|error| error.message)?;
    let answer = output.trim().to_string();
    if answer.is_empty() {
        return Err("The Background model answered nothing. Try again.".to_string());
    }
    Ok(answer)
}
