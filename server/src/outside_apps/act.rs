//! What an app may do from the levels Send and Start: write in a chat, answer in its own name, stop
//! an agent, start a chat. Every text goes out behind Ghostex's label (`label.rs`) and through
//! `send.rs`, which waits for the chat and, where that is needed, for the user.

use std::sync::Arc;

use serde_json::{json, Value};

use super::label::{labelled, plain_text, Words, TEXT_CHARS_MAX};
use super::look::text;
use super::reach::{Reach, NO_PROJECT};
use super::send;
use super::store::{Level, OutsideApp};
use super::tools::still_in;
use crate::domain::DomainRepository;
use crate::server::AppState;

const TITLE_CHARS: usize = 80;

fn not_fitting() -> String {
    format!("The text is empty or longer than {TEXT_CHARS_MAX} characters.")
}

/// Runs what reads the database off the async runtime.
async fn aside<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let done = tokio::task::spawn_blocking(work).await;
    done.unwrap_or_else(|_| Err("Something went wrong in Ghostex. Try again.".into()))
}

/// The row of the chat an argument names, when the app reaches it.
async fn chat(state: &Arc<AppState>, app: &OutsideApp, arguments: &Value) -> Result<Value, String> {
    let named = text(arguments, "chat").unwrap_or_default().to_string();
    let (state, app) = (state.clone(), app.clone());
    aside(move || Reach::of(&state, &app)?.chat(&named)).await
}

fn key(row: &Value) -> (String, String) {
    let id = |name: &str| row[name].as_str().unwrap_or_default().to_string();
    (id("projectId"), id("sessionId"))
}

pub(super) async fn send_message(
    state: &Arc<AppState>,
    app: &OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let words = text(arguments, "text").unwrap_or_default();
    let label = labelled(&app.name, &Words::Message(words)).ok_or_else(not_fitting)?;
    let row = chat(state, app, arguments).await?;
    send::hand_over(state, app, key(&row), label, plain_text(words), false).await
}

pub(super) async fn answer_question(
    state: &Arc<AppState>,
    app: &OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let row = chat(state, app, arguments).await?;
    let (project, session) = key(&row);
    let asked = text(arguments, "question").unwrap_or_default();
    let inbox = crate::inbox_list::list(state).await?;
    let of_project = |listed: &&Value| listed["projectId"] == project.as_str();
    let projects = inbox["projects"].as_array().into_iter().flatten();
    let item = projects
        .filter(of_project)
        .flat_map(|listed| listed["pings"].as_array().into_iter().flatten())
        .find(|item| item["id"] == asked && item["sessionId"] == session.as_str())
        .filter(|item| super::look::is_open_question(item))
        .ok_or("No such question. Use an id from list_inbox.")?;
    if item["coordinator"] == json!(true) || item["asksMerge"] == json!(true) {
        return Err("Only the user answers this one.".into());
    }
    let question = item["title"].as_str().unwrap_or_default();
    let answer = text(arguments, "answer").unwrap_or_default();
    let words = Words::Answer { question, answer };
    let label = labelled(&app.name, &words).ok_or_else(not_fitting)?;
    let shown = format!("{}\n\n{}", plain_text(question), plain_text(answer));
    let mut said = send::hand_over(state, app, (project, session), label, shown, false).await?;
    said["note"] = json!("The agent gets it as your answer, not as the user's. The question stays open for the user.");
    Ok(said)
}

pub(super) async fn stop_chat(
    state: &Arc<AppState>,
    app: &OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let row = chat(state, app, arguments).await?;
    let now = chrono::Utc::now().to_rfc3339();
    // Stopping over an open prompt would answer it with a no.
    if crate::session_approval::session_awaits_answer(&row)
        || crate::session_approval::session_awaits_approval(&row, &now)
    {
        return Err("The chat waits for an answer of the user, so it isn't stopped.".into());
    }
    if crate::presentation::presentation_activity(&row, &now) != "working" {
        return Ok(json!({ "stopped": false, "why": "The chat isn't working." }));
    }
    let (project, session) = key(&row);
    // With an id of its own this counts as an app's stop, not as the user's, which would pause
    // Autopilot on the chat.
    let body = json!({ "params": {
        "projectId": project,
        "sessionId": session,
        "sendRequestId": uuid::Uuid::new_v4().to_string(),
    } });
    let stopped = crate::session_chat_send::handle_interrupt_session_chat_http(
        state,
        "/api/interruptSessionChat".into(),
        "outside-app".into(),
        &body,
    );
    if !stopped.await.response.status().is_success() {
        return Err("The chat couldn't be stopped. Try again.".into());
    }
    let title = row["title"].as_str().unwrap_or_default();
    let summary = format!("The app \"{}\" stopped the agent in \"{title}\"", app.name);
    note(
        "outsideApps.stopped",
        summary,
        format!("{project}:{session}"),
    );
    Ok(json!({ "stopped": true }))
}

fn note(kind: &str, summary: String, target: String) {
    use crate::audit::{record, Action, Actor, Outcome};
    let action = Action::new(kind, summary).target(target);
    record(action, Actor::Ghostex, Outcome::Done, None);
}

/// The agent an app names, or the one new chats start with here.
fn pick_agent(agents: &[Value], usual: &str, asked: Option<&str>) -> Result<Value, String> {
    let is = |agent: &&Value, id: &str| {
        let same = |key: &str| {
            agent[key]
                .as_str()
                .is_some_and(|it| it.eq_ignore_ascii_case(id))
        };
        same("agentId") || same("name")
    };
    let names = || {
        let names = agents.iter().filter_map(|agent| agent["name"].as_str());
        names.collect::<Vec<_>>().join(", ")
    };
    match asked {
        Some(asked) => agents.iter().find(|agent| is(agent, asked)).cloned(),
        None => (agents.iter().find(|agent| is(agent, usual)))
            .or(agents.first())
            .cloned(),
    }
    .ok_or_else(|| match agents {
        [] => "No agent is set up in Ghostex.".into(),
        _ => format!("No such agent. There are: {}.", names()),
    })
}

/// In a task of its own, so that an app that hangs up doesn't leave a chat without its message.
pub(super) async fn start_chat(
    state: &Arc<AppState>,
    app: &OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let (state, app, arguments) = (state.clone(), app.clone(), arguments.clone());
    let started = tokio::spawn(async move { start(&state, &app, &arguments).await });
    let started = started.await;
    started.unwrap_or_else(|_| Err("Something went wrong in Ghostex. Try again.".into()))
}

async fn start(
    state: &Arc<AppState>,
    app: &OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let words = plain_text(text(arguments, "text").unwrap_or_default());
    let label = labelled(&app.name, &Words::Message(&words)).ok_or_else(not_fitting)?;
    if !state.outside_apps.runtime.messages.may_start(&app.id) {
        return Err("That are many new chats in a short time. Try again in a while.".into());
    }
    let named = |name: &str| text(arguments, name).map(str::to_string);
    let (project, agent, title) = (named("project"), named("agent"), named("title"));
    let (known, own, first_line) = (state.clone(), app.clone(), words.clone());
    let made = aside(move || {
        let title = plain_text(&title.unwrap_or(first_line)).replace('\n', " ");
        let title: String = title.chars().take(TITLE_CHARS).collect();
        open_chat(&known, &own, project.as_deref(), agent.as_deref(), &title)
    });
    let made = made.await?;
    let (project, session) = key(&made);
    let id = format!("{project}:{session}");
    let summary = format!("The app \"{}\" started a chat", app.name);
    note("outsideApps.started", summary, id.clone());
    let mut said = send::hand_over(state, app, (project, session), label, words, true).await?;
    said["chat"] = json!(id);
    said["agent"] = made["agentName"].clone();
    Ok(said)
}

/// Blocking. The chat starts in "Ask for everything" and without a message: `send.rs` gives it the
/// first one once its agent says itself that it asks, or the user allowed it.
fn open_chat(
    state: &AppState,
    app: &OutsideApp,
    project: Option<&str>,
    agent: Option<&str>,
    title: &str,
) -> Result<Value, String> {
    let runtime = &state.outside_apps.runtime;
    #[cfg(test)]
    runtime.begins_to_read();
    let app = &still_in(runtime, &app.id, Level::Start)?;
    let reach = Reach::of(state, app)?;
    let project = reach
        .project(project.unwrap_or_default())
        .ok_or(NO_PROJECT)?;
    let repository = DomainRepository::new(&reach.db, state.metadata.server_id.as_str());
    let failed = |error: crate::domain::DomainStateError| error.message;
    let projects = repository.list_projects().map_err(failed)?;
    let agents = crate::agents::started_chat::local_agents(&projects);
    let settings = crate::agents::read_agent_settings(&reach.db).map_err(failed)?;
    let usual = settings.get("defaultPromptAgentId").and_then(Value::as_str);
    let agent = pick_agent(&agents, usual.unwrap_or_default(), agent)?;
    let chat = crate::agents::started_chat::NewChat {
        project,
        agent: &agent,
        title,
        model: None,
        prompt: "",
        in_terminal: false,
    };
    crate::agents::started_chat::open_asking_chat(state, &reach.db, &repository, &chat)
        .map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_is_picked_by_name_or_the_usual_one() {
        let agents = [
            json!({ "agentId": "claude", "name": "Claude Code" }),
            json!({ "agentId": "codex", "name": "Codex" }),
        ];
        let id = |usual: &str, asked| {
            pick_agent(&agents, usual, asked).map(|agent| agent["agentId"].clone())
        };
        assert_eq!(id("codex", None), Ok(json!("codex")));
        assert_eq!(id("gone", None), Ok(json!("claude")));
        assert_eq!(id("codex", Some("claude code")), Ok(json!("claude")));
        let refused = id("codex", Some("grok")).unwrap_err();
        assert_eq!(refused, "No such agent. There are: Claude Code, Codex.");
        assert!(pick_agent(&[], "codex", None).is_err());
    }
}
