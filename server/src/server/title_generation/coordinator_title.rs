//! Names a coordinator "<Topic> Coordinator" as soon as its first real request arrives (see
//! CDXC:Coordinators 2026-12-12 on `coordinator_auto_title_eligible` in coordinators/title.rs).

use super::*;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

/// Lets the agent write the prompt that fired the hook to its transcript before it is read.
const COORDINATOR_TITLE_SETTLE_DELAY: Duration = Duration::from_secs(2);

/// Coordinators with a naming waiting or done in this gxserver run.
static SCHEDULED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// Starts naming a coordinator after a prompt (or a finished turn, in case the prompt event
/// carried nothing to read) when it still has no name of its own.
///
/// CDXC:Coordinators 2026-12-12 WHY:
/// The name is written straight to the session, like the quiet fallback (title_fallback.rs), so nothing is typed into the agent and its input is never held. It runs with the title prompt for coordinators, not the session one, which named every coordinator after its first sentence. Whatever name the agent or the terminal gave the coordinator before this finishes is replaced once; afterwards `keeps_its_given_title` keeps "<Topic> Coordinator" against the agent's own naming.
/// SEE-ALSO: `schedule_agent_title_fallback` in title_fallback.rs, which skips coordinators.
pub(crate) fn schedule_coordinator_auto_title(
    state: &AppState,
    params: &Map<String, Value>,
    result: &Value,
) {
    if !crate::agents::is_explicit_user_prompt_submit_event(params)
        && !crate::agents::is_turn_complete_hook_event(params)
    {
        return;
    }
    let Some(session) = result.get("session") else {
        return;
    };
    // Cheap test first: every hook of every session passes here.
    if session
        .pointer(&format!(
            "/runtimeSettings/{}",
            crate::coordinators::COORDINATOR_AUTO_TITLE_APPLIED_KEY
        ))
        .is_some_and(|value| !value.is_null())
    {
        return;
    }
    let (Some(project_id), Some(session_id)) = (
        read_session_text(session, "projectId"),
        read_session_text(session, "sessionId"),
    ) else {
        return;
    };
    let eligible = open_gxserver_database(&state.paths)
        .map(|db| crate::coordinators::coordinator_auto_title_eligible(&db, session))
        .unwrap_or(false);
    if !eligible {
        return;
    }
    let key = format!("{project_id}\u{1f}{session_id}");
    if !SCHEDULED
        .lock()
        .map(|mut scheduled| scheduled.insert(key.clone()))
        .unwrap_or(false)
    {
        return;
    }
    let hook_prompt = params
        .get("firstUserMessage")
        .and_then(Value::as_str)
        .map(str::to_string);
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(COORDINATOR_TITLE_SETTLE_DELAY).await;
        let retry = run_coordinator_auto_title(&state, &project_id, &session_id, hook_prompt).await;
        if retry {
            // Nothing to name it from yet: the next prompt schedules it again.
            if let Ok(mut scheduled) = SCHEDULED.lock() {
                scheduled.remove(&key);
            }
        }
    });
}

/// The coordinator's first real request: from its transcript, else the prompt the hook carried.
fn coordinator_request(session: &Value, hook_prompt: Option<&str>) -> Option<String> {
    let transcript = crate::session_chat_follower::session_chat_agent_for_session(session)
        .map(|agent| {
            crate::agent_transcripts::recent_session_user_prompts(
                &agent,
                read_runtime_text(session, "agentSessionId").as_deref(),
                read_runtime_text(session, "agentSessionPath").as_deref(),
            )
        })
        .unwrap_or_default();
    crate::coordinators::coordinator_title_source(transcript.iter().map(String::as_str))
        .or_else(|| crate::coordinators::coordinator_title_source(hook_prompt))
}

enum CoordinatorAutoTitlePrep {
    Retry,
    Stop,
    Generate {
        session: Value,
        project_path: String,
        project_name: String,
        request: String,
    },
}

fn prepare_coordinator_auto_title_blocking(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    hook_prompt: Option<&str>,
) -> CoordinatorAutoTitlePrep {
    // Off: name nothing now, and try again later in case it is turned back on (CDXC:SessionTitles
    // 2026-12-09 DECISION on `quick_tasks_off` in title_command.rs).
    if quick_tasks_off_here(&state.paths)
        || !background_job_enabled_here(&state.paths, BACKGROUND_MODEL_AUTO_NAME_SESSIONS_KEY)
    {
        return CoordinatorAutoTitlePrep::Retry;
    }
    let (session, project) = {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return CoordinatorAutoTitlePrep::Stop;
        };
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let (Ok(Some(session)), Ok(Some(project))) = (
            repository.get_session(project_id, session_id),
            repository.get_project(project_id),
        ) else {
            return CoordinatorAutoTitlePrep::Stop;
        };
        if !crate::coordinators::coordinator_auto_title_eligible(&db, &session) {
            return CoordinatorAutoTitlePrep::Stop;
        }
        (session, project)
    };
    let Some(request) = coordinator_request(&session, hook_prompt) else {
        return CoordinatorAutoTitlePrep::Retry;
    };
    let project_path = read_session_text(&project, "path")
        .unwrap_or_else(|| state.paths.home_dir.to_string_lossy().to_string());
    let project_name = read_session_text(&project, "name").unwrap_or_default();
    CoordinatorAutoTitlePrep::Generate {
        session,
        project_path,
        project_name,
        request,
    }
}

fn apply_coordinator_auto_title_blocking(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    title: &str,
) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(latest)) = repository.get_session(project_id, session_id) else {
        return;
    };
    // The user may have named it while the title model ran.
    if !crate::coordinators::coordinator_auto_title_eligible(&db, &latest) {
        return;
    }
    let mut runtime_settings = latest
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    runtime_settings.insert("titleSource".to_string(), json!("generated"));
    runtime_settings.insert(
        crate::coordinators::COORDINATOR_AUTO_TITLE_APPLIED_KEY.to_string(),
        json!(now_iso()),
    );
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(project_id));
    update.insert("sessionId".to_string(), json!(session_id));
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    update.insert("title".to_string(), json!(title));
    if repository.update_session(&update).is_ok() {
        let _ =
            schedule_presentation_session_delta(state, &db, &repository, project_id, session_id);
    }
}

/// Names the coordinator if it still needs a name; answers whether to try again on a later prompt.
async fn run_coordinator_auto_title(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    hook_prompt: Option<String>,
) -> bool {
    let prep_state = state.clone();
    let prep_project_id = project_id.to_string();
    let prep_session_id = session_id.to_string();
    let prep = tokio::task::spawn_blocking(move || {
        prepare_coordinator_auto_title_blocking(
            &prep_state,
            &prep_project_id,
            &prep_session_id,
            hook_prompt.as_deref(),
        )
    })
    .await
    .unwrap_or(CoordinatorAutoTitlePrep::Stop);
    let (session, project_path, project_name, request) = match prep {
        CoordinatorAutoTitlePrep::Retry => return true,
        CoordinatorAutoTitlePrep::Stop => return false,
        CoordinatorAutoTitlePrep::Generate {
            session,
            project_path,
            project_name,
            request,
        } => (session, project_path, project_name, request),
    };
    let source = js_string_slice_prefix(&request, GXSERVER_SESSION_HISTORY_TITLE_SOURCE_MAX_LENGTH);
    let topic = match run_title_generation_for_job(
        state,
        Some(&project_path),
        build_coordinator_title_generation_prompt(&project_name, &source),
        &session,
        "Coordinator title",
    )
    .await
    {
        Ok(topic) => topic,
        Err(error) => {
            let log_state = state.clone();
            let log_project_id = project_id.to_string();
            let log_session_id = session_id.to_string();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = log_state.logger.log(GxserverLogInput {
                    level: LogLevel::Warn,
                    event: "coordinatorAutoTitleFailed".to_string(),
                    server_id: Some(log_state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: Some(error),
                    details: Some(json!({
                        "projectId": log_project_id,
                        "sessionId": log_session_id,
                    })),
                });
            })
            .await;
            return false;
        }
    };
    let Some(title) = crate::coordinators::coordinator_title_from_topic(&topic) else {
        return false;
    };
    let apply_state = state.clone();
    let apply_project_id = project_id.to_string();
    let apply_session_id = session_id.to_string();
    let _ = tokio::task::spawn_blocking(move || {
        apply_coordinator_auto_title_blocking(
            &apply_state,
            &apply_project_id,
            &apply_session_id,
            &title,
        );
    })
    .await;
    false
}

/// The title model's prompt for a coordinator: a one to three word topic, which Ghostex turns into
/// "<Topic> Coordinator".
pub(crate) fn build_coordinator_title_generation_prompt(
    project_name: &str,
    source_text: &str,
) -> String {
    let project_line = if project_name.trim().is_empty() {
        String::new()
    } else {
        format!("Project: {}", project_name.trim())
    };
    [
        "Name the topic a project coordinator will own, from the user's first request below.",
        "Ghostex shows it as \"<topic> Coordinator\", so return only the topic.",
        "Return plain text only.",
        "Rules:",
        "- 1 to 3 words, Title Case (for example: Release, Inbox Redesign, Phone Sync)",
        "- name the area of work the coordinator runs, not the first step, a sentence or a verb phrase",
        "- do not add the word Coordinator",
        "- leave out the project's name unless the request is about the whole project",
        "- do not use quotes, markdown, commentary, or punctuation",
        "",
        &project_line,
        "First request:",
        source_text,
        "",
        "Output handling:",
        "- Produce only the topic.",
        "- Do not wrap the result in backticks.",
        "- Print only the final result to stdout.",
    ]
    .join("\n")
}
