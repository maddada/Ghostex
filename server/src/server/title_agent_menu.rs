//! Settings > Background model (the `sessionTitleGeneration*` keys): the new session's model picker
//! (gx-chat-core `menus/picker/standalone.rs`), over the agents background jobs can run on, as
//! Settings > Autopilot's supervisor rows draw it (autopilot_supervisor_menu.rs).
//!
//! - `op: "menu"`: `agent`, `model`, `effort`, the view the client keeps (`tab`, `query`,
//!   `legacyOpen`) and its starred models (`favorites`); answers `{ menu, custom, off, auto }`.
//! - `op: "pick"`: the same, plus one of `key` (a row of the open tab, with `effort` when the
//!   keyboard or the Reasoning list moved one), `trait: { id, value }` (Reasoning or Context
//!   Window), `custom: true` (the Custom command row), `off: true` (the Off row) or `auto: true`
//!   (Automatic); answers `{ pick, menu, custom, off, auto, label }`.
//! - `op: "label"`: `agent`, `model`, `effort`; answers how the pick reads on the row's button,
//!   with `warning` when the pick is a big model or a high effort, plus optional `fallback` and
//!   `activity`.
//! - `op: "status"`: reads this computer's Background model settings, label, active fallback (if
//!   the chosen agent is off or not installed here), and today's activity counter.
//! - `op: "test"`: sends a tiny 1-line check through the resolved Background model and returns
//!   `{ ok, durationMs, agent, agentLabel, reply?, error?, fallbackUsed, fallbackFrom? }`.
//!
//! See CDXC:SessionTitles 2026-12-08 on `TitleModelPick` (title_generation/title_command.rs).
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/background_model.rs.

use std::time::{Duration, Instant};

use ghostex_gx_chat_core::menus::picker::model_menu::MODEL_MENU_PROVIDERS;
use ghostex_gx_chat_core::menus::picker::model_picker::{
    model_picker_provider, ModelPickerProvider,
};
use ghostex_gx_chat_core::menus::picker::standalone::{
    standalone_model_menu, standalone_pick_row, standalone_pick_trait, StandalonePick,
};
use serde_json::{json, Map, Value};

use super::autopilot_supervisor_menu::{catalog, favorites, model_pick_label, view};
use super::title_generation::{
    background_job_enabled, clear_background_model_last_error, is_title_generation_agent,
    read_background_model_activity, resolve_background_model_for_state,
    title_generation_shell_command, BACKGROUND_MODEL_AUTO, BACKGROUND_MODEL_AUTO_NAME_SESSIONS_KEY,
    BACKGROUND_MODEL_COMMIT_MESSAGES_KEY, BACKGROUND_MODEL_FLOW_LANES_KEY,
    BACKGROUND_MODEL_GBOT_MEMORY_KEY, BACKGROUND_MODEL_NAME_BOARD_ITEMS_KEY, QUICK_TASKS_OFF,
    QUICK_TASKS_OFF_MESSAGE,
};
use super::*;

pub(crate) const TITLE_AGENT_MENU_ENDPOINT: &str = "/api/titleAgentMenu";
const TEST_MODEL_TIMEOUT: Duration = Duration::from_secs(25);

/// The model each agent's background job runs when no model is picked, as the picker shows it (the
/// job itself keeps its own default command, title_generation/title_command.rs).
fn default_pick(agent: &str) -> (&'static str, &'static str) {
    match agent {
        "claude" => ("haiku", "low"),
        "codex" => ("gpt-6-luna", "low"),
        "grok" => ("grok-4.5", "low"),
        "pi" => ("", "low"),
        _ => ("", ""),
    }
}

fn text(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// The saved pick the call carries, with the agent's background default when nothing is picked.
fn saved_pick(params: &Map<String, Value>) -> Option<StandalonePick> {
    let agent = text(params, "agent");
    if agent.is_empty()
        || agent == "custom"
        || agent == QUICK_TASKS_OFF
        || agent == BACKGROUND_MODEL_AUTO
    {
        return None;
    }
    // A retired agent reads as the default. Its model and effort belong to that agent.
    let (agent, model, effort) = if is_title_generation_agent(&agent) {
        (agent, text(params, "model"), text(params, "effort"))
    } else {
        (
            super::title_generation::normalize_title_generation_agent(None),
            String::new(),
            String::new(),
        )
    };
    let (default_model, default_effort) = default_pick(&agent);
    let (model, effort) = if model.is_empty() && effort.is_empty() {
        (default_model.to_string(), default_effort.to_string())
    } else {
        (model, effort)
    };
    Some(StandalonePick {
        agent,
        model,
        effort,
    })
}

/// The agents the picker offers: the picker's own that background jobs can run, turned on and
/// installed here (the agent list every project stores).
fn providers(state: &AppState) -> Vec<ModelPickerProvider> {
    let enabled = open_gxserver_database(&state.paths).ok().and_then(|db| {
        DomainRepository::new(&db, state.metadata.server_id.as_str())
            .first_project_metadata()
            .ok()
            .flatten()
            .map(|project| crate::agents::enabled_agent_icons(&project))
    });
    MODEL_MENU_PROVIDERS
        .into_iter()
        .filter(|provider| is_title_generation_agent(provider.as_str()))
        .filter(|provider| {
            enabled.as_ref().is_none_or(|icons| {
                icons
                    .iter()
                    .any(|icon| model_picker_provider(Some(icon.as_str())) == Some(*provider))
            })
        })
        .collect()
}

fn menu_for(
    state: &AppState,
    pick: Option<&StandalonePick>,
    params: &Map<String, Value>,
) -> Option<Value> {
    catalog().map(|catalog| {
        standalone_model_menu(
            &catalog,
            &providers(state),
            pick,
            &view(params),
            &favorites(params),
        )
    })
}

fn custom_label() -> Value {
    json!({ "agent": "custom", "agentName": "Custom command", "label": "Custom command" })
}

fn off_label() -> Value {
    json!({ "agent": QUICK_TASKS_OFF, "agentName": "Off", "label": "Off" })
}

fn auto_label(state: &AppState) -> Value {
    let settings = json!({ "sessionTitleGenerationAgent": BACKGROUND_MODEL_AUTO });
    if let Ok(resolved) = resolve_background_model_for_state(state, &settings, &json!({})) {
        let agent_name = crate::session_chat_catch_up::agent_label(&resolved.agent);
        return json!({
            "agent": BACKGROUND_MODEL_AUTO,
            "agentName": "Automatic",
            "label": format!("Automatic ({agent_name})"),
            "resolvedAgent": resolved.agent,
            "resolvedAgentName": agent_name,
        });
    }
    json!({ "agent": BACKGROUND_MODEL_AUTO, "agentName": "Automatic", "label": "Automatic" })
}

/// Computes whether the given agent would trigger auto-fallback on this computer.
fn fallback_info(state: &AppState, agent: &str) -> Option<Value> {
    if agent.is_empty()
        || agent == "custom"
        || agent == QUICK_TASKS_OFF
        || agent == BACKGROUND_MODEL_AUTO
    {
        return None;
    }
    let settings = json!({ "sessionTitleGenerationAgent": agent });
    let resolved = resolve_background_model_for_state(state, &settings, &json!({})).ok()?;
    let from = resolved.fallback_from?;
    let from_label = crate::session_chat_catch_up::agent_label(&from);
    let to_label = crate::session_chat_catch_up::agent_label(&resolved.agent);
    let reason = resolved
        .fallback_reason
        .unwrap_or_else(|| "unavailable".to_string());
    let (default_model, default_effort) = default_pick(&resolved.agent);
    let fallback_pick_label = model_pick_label(&StandalonePick {
        agent: resolved.agent.clone(),
        model: default_model.to_string(),
        effort: default_effort.to_string(),
    });
    let to_model_label = fallback_pick_label
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or(&to_label)
        .to_string();
    Some(json!({
        "fromAgent": from,
        "fromLabel": from_label,
        "toAgent": resolved.agent,
        "toLabel": to_label,
        "toModelLabel": to_model_label,
        "reason": reason,
        "message": format!("{from_label} is {reason} here — falling back to {to_label} ({to_model_label})."),
    }))
}

/// The label for a saved or new pick: Off, Automatic, Custom command, or the model with its warning.
fn label_for(state: &AppState, agent: &str, pick: Option<&StandalonePick>) -> Value {
    let mut label = match pick {
        Some(pick) => {
            let mut label = model_pick_label(pick);
            if let (Some(warning), Some(object)) = (heavy_pick_warning(pick), label.as_object_mut())
            {
                object.insert("warning".to_string(), json!(warning));
            }
            label
        }
        None if agent == QUICK_TASKS_OFF => off_label(),
        None if agent == BACKGROUND_MODEL_AUTO => auto_label(state),
        None => custom_label(),
    };
    if let Some(object) = label.as_object_mut() {
        if let Some(fallback) = fallback_info(state, agent) {
            object.insert("fallback".to_string(), fallback);
        }
        object.insert(
            "activity".to_string(),
            read_background_model_activity(&state.paths),
        );
    }
    label
}

/// Model names that mark a big, slow or costly model (a flagship), matched as whole words of the
/// model's id or label.
const HEAVY_MODEL_WORDS: [&str; 6] = ["opus", "fable", "pro", "ultra", "sol", "astra"];
/// Efforts too high for a background job.
const HEAVY_EFFORTS: [&str; 4] = ["high", "xhigh", "max", "ultra"];

/// The hint under the row when the pick is a big model or a high effort.
///
/// CDXC:SessionTitles 2026-12-09 DECISION:
/// User (Q974, "Warn when a heavy model or high effort is picked"): the Background model row says so when its pick is a flagship model or a high effort, since Catch me up can read about 10,000 tokens a click and GBot reflection runs in the background. The rule lives here so every client shows the same hint; the word list needs a look when a new model family ships.
pub(crate) fn heavy_pick_warning(pick: &StandalonePick) -> Option<&'static str> {
    let words = |text: &str| {
        text.to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| HEAVY_MODEL_WORDS.contains(&word))
    };
    let heavy_model = words(&pick.model);
    let heavy_effort = HEAVY_EFFORTS.contains(&pick.effort.to_ascii_lowercase().as_str());
    (heavy_model || heavy_effort).then_some(
        "Big models and high effort make background jobs slower and costlier: Catch Me Up reads up to ~10,000 tokens a click and GBot memory runs automatically. A small model at low effort is enough.",
    )
}

fn status_payload(state: &AppState) -> Value {
    let settings = crate::session_chat_catch_up::read_settings(&state.paths);
    let read_str = |key: &str| {
        settings
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let raw_agent = read_str("sessionTitleGenerationAgent");
    let agent = if raw_agent.is_empty() {
        "claude".to_string()
    } else {
        raw_agent
    };
    let model = read_str("sessionTitleGenerationModel");
    let effort = read_str("sessionTitleGenerationEffort");
    let custom_command = read_str("customSessionTitleGenerationCommand");

    let mut label_params = Map::new();
    label_params.insert("agent".to_string(), json!(agent));
    label_params.insert("model".to_string(), json!(model));
    label_params.insert("effort".to_string(), json!(effort));
    let pick = saved_pick(&label_params);
    let label = label_for(state, &agent, pick.as_ref());
    let fallback = fallback_info(state, &agent);
    let activity = read_background_model_activity(&state.paths);

    json!({
        "agent": agent,
        "model": model,
        "effort": effort,
        "customCommand": custom_command,
        "off": agent == QUICK_TASKS_OFF,
        "custom": agent == "custom",
        "auto": agent == BACKGROUND_MODEL_AUTO,
        "label": label,
        "fallback": fallback,
        "activity": activity,
        "jobs": {
            "autoNameSessions": background_job_enabled(&settings, BACKGROUND_MODEL_AUTO_NAME_SESSIONS_KEY),
            "nameBoardItems": background_job_enabled(&settings, BACKGROUND_MODEL_NAME_BOARD_ITEMS_KEY),
            "gbotMemory": background_job_enabled(&settings, BACKGROUND_MODEL_GBOT_MEMORY_KEY),
            "commitMessages": background_job_enabled(&settings, BACKGROUND_MODEL_COMMIT_MESSAGES_KEY),
            "flowLanes": background_job_enabled(&settings, BACKGROUND_MODEL_FLOW_LANES_KEY),
        },
    })
}

async fn run_test_background_model(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let mut settings = crate::session_chat_catch_up::read_settings(&state.paths);
    if let Some(map) = settings.as_object_mut() {
        let passed_agent = text(params, "agent");
        if !passed_agent.is_empty() {
            map.insert(
                "sessionTitleGenerationAgent".to_string(),
                json!(passed_agent),
            );
            if let Some(model) = params.get("model").and_then(Value::as_str) {
                map.insert(
                    "sessionTitleGenerationModel".to_string(),
                    json!(model.trim()),
                );
            }
            if let Some(effort) = params.get("effort").and_then(Value::as_str) {
                map.insert(
                    "sessionTitleGenerationEffort".to_string(),
                    json!(effort.trim()),
                );
            }
            if let Some(custom) = params.get("customCommand").and_then(Value::as_str) {
                map.insert(
                    "customSessionTitleGenerationCommand".to_string(),
                    json!(custom.trim()),
                );
            }
        }
    }
    if super::title_generation::quick_tasks_off(&settings) {
        return Ok(json!({
            "ok": false,
            "error": QUICK_TASKS_OFF_MESSAGE,
        }));
    }
    let resolved = match resolve_background_model_for_state(state, &settings, &json!({})) {
        Ok(resolved) => resolved,
        Err(error) => {
            return Ok(json!({
                "ok": false,
                "error": error,
            }));
        }
    };
    let agent = resolved.agent;
    let agent_label = crate::session_chat_catch_up::agent_label(&agent);
    let account_command =
        crate::accounts::launch::one_shot_command(state, &agent, &resolved.command, None);
    let test_prompt = "Reply with the single word OK and nothing else.".to_string();
    let (shell_command, stdin) =
        match title_generation_shell_command(&agent, &account_command, &resolved.pick, test_prompt)
        {
            Ok(parts) => parts,
            Err(error) => {
                return Ok(json!({
                    "ok": false,
                    "agent": agent,
                    "agentLabel": agent_label,
                    "error": error,
                }));
            }
        };

    let started = Instant::now();
    let shell = command_shell();
    let (shell_args, stdout_marker) = shell.interactive_command_output_args(&shell_command);
    let mut child = Command::new(&shell.executable);
    crate::platform::process::NoConsoleWindow::no_console_window(&mut child);
    child.args(shell_args);
    child.current_dir(&state.paths.home_dir);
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

    let fallback_used = resolved.fallback_from.is_some();
    let fallback_from = resolved
        .fallback_from
        .as_deref()
        .map(crate::session_chat_catch_up::agent_label);

    let mut process = match child.spawn() {
        Ok(process) => process,
        Err(error) => {
            return Ok(json!({
                "ok": false,
                "durationMs": started.elapsed().as_millis() as u64,
                "agent": agent,
                "agentLabel": agent_label,
                "fallbackUsed": fallback_used,
                "fallbackFrom": fallback_from,
                "error": format!("Could not start {agent_label}: {error}"),
            }));
        }
    };
    if let (Some(prompt), Some(mut pipe)) = (stdin, process.stdin.take()) {
        use tokio::io::AsyncWriteExt;
        let _ = pipe.write_all(prompt.as_bytes()).await;
        drop(pipe);
    }
    let output = match tokio::time::timeout(TEST_MODEL_TIMEOUT, process.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return Ok(json!({
                "ok": false,
                "durationMs": started.elapsed().as_millis() as u64,
                "agent": agent,
                "agentLabel": agent_label,
                "fallbackUsed": fallback_used,
                "fallbackFrom": fallback_from,
                "error": format!("{agent_label} failed: {error}"),
            }));
        }
        Err(_) => {
            return Ok(json!({
                "ok": false,
                "durationMs": started.elapsed().as_millis() as u64,
                "agent": agent,
                "agentLabel": agent_label,
                "fallbackUsed": fallback_used,
                "fallbackFrom": fallback_from,
                "error": format!("{agent_label} timed out after {}s.", TEST_MODEL_TIMEOUT.as_secs()),
            }));
        }
    };
    let duration_ms = started.elapsed().as_millis() as u64;
    let stdout = crate::platform::shell::extract_interactive_command_stdout(
        &String::from_utf8_lossy(&output.stdout),
        &stdout_marker,
    );
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let pick_line = |text: &str| {
            text.lines()
                .map(|line| {
                    crate::session_chat_options::strip_ansi_sgr(line)
                        .trim()
                        .to_string()
                })
                .filter(|line| !line.is_empty())
                .next_back()
                .map(|line| line.chars().take(200).collect::<String>())
        };
        let detail = pick_line(&stderr)
            .or_else(|| pick_line(&stdout))
            .unwrap_or_else(|| match output.status.code() {
                Some(code) => format!("exited with code {code}"),
                None => "stopped by a signal".to_string(),
            });
        return Ok(json!({
            "ok": false,
            "durationMs": duration_ms,
            "agent": agent,
            "agentLabel": agent_label,
            "fallbackUsed": fallback_used,
            "fallbackFrom": fallback_from,
            "error": format!("{agent_label}: {detail}"),
        }));
    }
    let reply = stdout.trim().chars().take(80).collect::<String>();
    if reply.is_empty() {
        return Ok(json!({
            "ok": false,
            "durationMs": duration_ms,
            "agent": agent,
            "agentLabel": agent_label,
            "fallbackUsed": fallback_used,
            "fallbackFrom": fallback_from,
            "error": format!("{agent_label} returned an empty response."),
        }));
    }
    clear_background_model_last_error(&state.paths);
    Ok(json!({
        "ok": true,
        "durationMs": duration_ms,
        "agent": agent,
        "agentLabel": agent_label,
        "reply": reply,
        "fallbackUsed": fallback_used,
        "fallbackFrom": fallback_from,
        "activity": read_background_model_activity(&state.paths),
    }))
}

pub(crate) fn handle_title_agent_menu(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let op = text(params, "op");
    match op.as_str() {
        "menu" => {
            let pick = saved_pick(params);
            let agent = text(params, "agent");
            Ok(json!({
                "menu": menu_for(state, pick.as_ref(), params),
                "custom": agent == "custom",
                "off": agent == QUICK_TASKS_OFF,
                "auto": agent == BACKGROUND_MODEL_AUTO,
            }))
        }
        "label" => Ok(label_for(
            state,
            &text(params, "agent"),
            saved_pick(params).as_ref(),
        )),
        "status" => Ok(status_payload(state)),
        "pick" => {
            let off = params.get("off").and_then(Value::as_bool) == Some(true);
            let auto = params.get("auto").and_then(Value::as_bool) == Some(true);
            let custom = params.get("custom").and_then(Value::as_bool) == Some(true);
            let next = if off || auto || custom {
                None
            } else if let Some(change) = params.get("trait").and_then(Value::as_object) {
                let current = saved_pick(params).ok_or_else(|| {
                    DomainStateError::bad_request(
                        "Pick a model before its reasoning or context window.",
                    )
                })?;
                Some(standalone_pick_trait(
                    &current,
                    change.get("id").and_then(Value::as_str).unwrap_or_default(),
                    change
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                ))
            } else {
                let key = params.get("key").and_then(Value::as_str).ok_or_else(|| {
                    DomainStateError::bad_request("key, trait, custom, auto or off is required.")
                })?;
                let catalog = catalog().ok_or_else(|| {
                    DomainStateError::bad_request("Ghostex has no model lineup yet.")
                })?;
                Some(
                    standalone_pick_row(
                        &catalog,
                        &providers(state),
                        saved_pick(params).as_ref(),
                        &view(params),
                        &favorites(params),
                        key,
                        params.get("effort").and_then(Value::as_str),
                    )
                    .ok_or_else(|| {
                        DomainStateError::bad_request("That model isn't in the picker.")
                    })?,
                )
            };
            let pick = match &next {
                Some(pick) => json!({
                    "agent": pick.agent,
                    "model": pick.model,
                    "effort": pick.effort,
                }),
                None if off => json!({ "agent": QUICK_TASKS_OFF, "model": "", "effort": "" }),
                None if auto => {
                    json!({ "agent": BACKGROUND_MODEL_AUTO, "model": "", "effort": "" })
                }
                None => json!({ "agent": "custom", "model": "", "effort": "" }),
            };
            let agent = if off {
                QUICK_TASKS_OFF
            } else if auto {
                BACKGROUND_MODEL_AUTO
            } else {
                "custom"
            };
            Ok(json!({
                "pick": pick,
                "menu": menu_for(state, next.as_ref(), params),
                "custom": next.is_none() && !off && !auto,
                "off": off,
                "auto": auto,
                "label": label_for(state, agent, next.as_ref()),
            }))
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown op \"{other}\": use menu, pick, label, status or test."
        ))),
    }
}

pub(crate) async fn handle_title_agent_menu_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => {
            return routed_json(
                Some(endpoint_path),
                StatusCode::BAD_REQUEST,
                rpc_error(error.code, error.message, Some(request_id)),
            );
        }
    };
    let result = if text(&params, "op") == "test" {
        run_test_background_model(state, &params).await
    } else {
        handle_title_agent_menu(state, &params)
    };
    match result {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => routed_json(
            Some(endpoint_path),
            StatusCode::BAD_REQUEST,
            rpc_error(error.code, error.message, Some(request_id)),
        ),
    }
}

#[cfg(test)]
mod heavy_pick_tests {
    use super::heavy_pick_warning;
    use ghostex_gx_chat_core::menus::picker::standalone::StandalonePick;

    fn pick(agent: &str, model: &str, effort: &str) -> StandalonePick {
        StandalonePick {
            agent: agent.to_string(),
            model: model.to_string(),
            effort: effort.to_string(),
        }
    }

    #[test]
    fn small_models_at_low_effort_get_no_warning() {
        for (agent, model, effort) in [
            ("claude", "haiku", "low"),
            ("claude", "sonnet", "medium"),
            ("codex", "gpt-6-luna", "low"),
            ("grok", "grok-4.5", "low"),
            ("pi", "", "low"),
            ("cursor", "cursor-grok-4.5-low", ""),
        ] {
            assert!(
                heavy_pick_warning(&pick(agent, model, effort)).is_none(),
                "{model}"
            );
        }
    }

    #[test]
    fn flagship_models_or_high_effort_warn() {
        for (agent, model, effort) in [
            ("claude", "opus[1m]", "low"),
            ("claude", "claude-fable-5-2", ""),
            ("codex", "gpt-6.2-sol", "low"),
            ("cursor", "gemini-3.1-pro", ""),
            ("claude", "haiku", "high"),
            ("codex", "gpt-6-luna", "xhigh"),
        ] {
            assert!(
                heavy_pick_warning(&pick(agent, model, effort)).is_some(),
                "{model} {effort}"
            );
        }
    }
}
