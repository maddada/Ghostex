//! Update Codex on the "Codex needs an update" card of a Native chat that could not start.

use serde_json::{json, Map, Value};
use std::time::{Duration, Instant};

use super::startup_error::{self, CodexUpdate};
use crate::domain::DomainStateError;
use crate::server::AppState;
use crate::session_chat_codex_update::{plan, UpdatePlan};

/// The card's Update Codex button.
pub(crate) const ACTION_UPDATE_CODEX_TO_START: &str = "updateCodexToStart";

/// How long the press waits for an update of Codex that is already running.
const OTHER_UPDATE_WAIT: Duration = Duration::from_secs(20 * 60);

/// Shows the card again after its state changed.
fn show_card(state: &AppState, project_id: &str, session_id: &str) {
    if let Ok(mut cache) = state.session_chat_option_cache.lock() {
        cache.remove(&crate::server::session_observer_key(project_id, session_id));
    }
    crate::session_chat_options::session_chat_terminal_notice_publisher(
        state, project_id, session_id,
    )();
}

/// CDXC:AgentProviders 2026-11-30 DECISION:
/// User, on the "Codex needs an update" card of a Native chat whose Codex is too old for Ghostex's sandbox check: "Add the update button right there man no need to show terminal view if we're in native chat too (which most people should be on)". The card's Update Codex runs Ghostex's own updater for the copy a new terminal's `codex` is (the same plan and job as Update Codex on a Terminal-based Codex session, session_chat_codex_update.rs), and then starts the chat the way Try again does. While it runs the card says so. A copy Ghostex cannot update (one another tool manages, one it cannot tell the installer of) and an update that fails leave the card with two plain sentences and Try again, the updater's own words behind Details. The card has no Terminal view button.
/// SEE-ALSO: `startup_error_notice` in startup_error.rs draws the card's four states; `spawn_and_init_codex` in driver_codex/process.rs writes the message the card is keyed on (`CODEX_TOO_OLD_TAIL`).
pub(crate) fn answer(state: &AppState, params: &Map<String, Value>) -> Answer {
    // Boxed with its `Send` spelled out: starting the chat afterwards goes through
    // `session_chat_agent_restart::restart`, which is also what calls this.
    let (state, params) = (state.clone(), params.clone());
    Box::pin(async move { answer_press(&state, &params).await })
}

type Answer =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), DomainStateError>> + Send>>;

async fn answer_press(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    // A refused press is the caller's mistake, not the server's (HTTP 400).
    let refused = || DomainStateError {
        code: "badRequest",
        message: "This chat is no longer waiting for a Codex update.".to_string(),
    };
    let target =
        crate::session_chat_send::resolve_session_chat_send_target(state, params, "restartAgent")?;
    let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
    // Only a Native Codex chat shows this card; a failed start another session reported for itself
    // is not one.
    if !super::session_is_non_cli(&target.session)
        || super::resolve_native_family_for_session(&target.session).as_deref() != Some("codex")
    {
        return Err(refused());
    }
    let waiting = startup_error::get(&project_id, &session_id)
        .filter(startup_error::codex_too_old)
        .ok_or_else(refused)?;
    if matches!(waiting.codex_update, Some(CodexUpdate::Running)) {
        return Ok(());
    }
    let home = state.paths.agent_config_home_dir().to_path_buf();
    let agent = crate::agent_cli::endpoint::read_agent(&home, "codex").await?;
    // Without a known latest release every installed version counts as older, so the update runs.
    let latest = agent["latestVersion"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| "9999.0.0".to_string());
    let prompt = crate::session_chat_codex_dialog::CodexUpdatePrompt {
        current: String::new(),
        latest,
        command: String::new(),
    };
    // Start the chat as Try again does.
    let mut retry = params.clone();
    retry.insert(
        "actionId".to_string(),
        json!(crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_RETRY_START),
    );
    let start_chat = |state: AppState, retry: Map<String, Value>| -> Answer {
        Box::pin(async move { crate::session_chat_agent_restart::restart(&state, &retry).await })
    };
    // Asked with `|_| false`, the plan is never Codex's own updater (`CodexOwn`); the pattern
    // only keeps the match whole.
    let method_id = match plan(&agent, &prompt, |_| false) {
        UpdatePlan::Explain(_) | UpdatePlan::CodexOwn => {
            startup_error::set_codex_update(
                &project_id,
                &session_id,
                CodexUpdate::CannotUpdate(why_not_updated(&agent)),
            );
            show_card(state, &project_id, &session_id);
            return Ok(());
        }
        // Another chat or the Agents page updated the copy since this one failed to start.
        UpdatePlan::AlreadyCurrent { .. } => return start_chat(state.clone(), retry).await,
        UpdatePlan::Ghostex { method_id, .. } => method_id,
    };
    startup_error::set_codex_update(&project_id, &session_id, CodexUpdate::Running);
    show_card(state, &project_id, &session_id);
    let state = state.clone();
    tokio::spawn(async move {
        let failed = |why: String| {
            startup_error::set_codex_update(&project_id, &session_id, CodexUpdate::Failed(why));
            show_card(&state, &project_id, &session_id);
        };
        // An update of the same copy that is already running (another chat's press, the Agents
        // page) is waited for; the job below then finds little or nothing left to do.
        let waited_since = Instant::now();
        while crate::agent_cli::endpoint::job_active(&home, "codex") {
            if waited_since.elapsed() > OTHER_UPDATE_WAIT {
                return failed(
                    "Another update of Codex did not finish within 20 minutes.".to_string(),
                );
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        match crate::agent_cli::endpoint::update_and_wait(&state.paths, "codex", &method_id).await {
            Ok(_) => {
                if let Err(error) = start_chat(state.clone(), retry).await {
                    failed(format!(
                        "Codex was updated, but the chat did not start: {}",
                        error.message
                    ));
                }
            }
            Err(why) => failed(why),
        }
    });
    Ok(())
}

/// Details of "Codex was not updated" when Ghostex cannot update the copy: which copy it is and,
/// when known, the tool that installed it. Written for this card: the updater's own explanation
/// (`session_chat_codex_update::plan`) is for a Terminal-based session's update prompt.
fn why_not_updated(agent: &Value) -> String {
    let Some(executable) = agent["executablePath"].as_str() else {
        return "Ghostex can't find the codex command new terminals run. Install Codex from Settings > Agents, then try again.".to_string();
    };
    let Some(method_id) = agent["detectedMethodId"]
        .as_str()
        .filter(|method| *method != "manual")
    else {
        return format!(
            "This chat runs Codex from {executable}. Ghostex can't tell which tool installed that copy."
        );
    };
    let method = agent["methods"]
        .as_array()
        .and_then(|methods| methods.iter().find(|method| method["id"] == method_id));
    let label = method
        .and_then(|method| method["label"].as_str())
        .unwrap_or(method_id);
    match method.and_then(|method| method["unavailableReason"].as_str()) {
        Some(reason) => format!(
            "This chat runs Codex from {executable}, installed with {label}. Ghostex can't update it here: {reason}"
        ),
        None => format!("This chat runs Codex from {executable}, installed with {label}."),
    }
}
