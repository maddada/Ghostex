//! The "Sign in to …" row above the chat when an agent's call needs a sign-in only the user can do.
//!
//! The row is an ordinary to-do of the chat (`ghostex needs-you`, session_needs_you/) with a
//! command Ghostex can run, so the computer, the web build and the phone already draw it with a
//! button. The button opens the sign-in page in the computer's browser, waits for it, closes the
//! row and tells the agent to go on (session_needs_you/runner.rs).
//!
//! CDXC:Connectors 2026-12-28 DECISION:
//! User (Q3446 `t3-sign-in-button`: "build", on the page about t3code): when a connector's call needs a sign-in, the chat shows a Sign in button. Before, only the agent read that the connection "isn't signed in" and had to pass a command on.
//! SEE-ALSO: packages/gx-chat-core/src/extras/needs_you_command.rs (`run_label`, the allowed command).

use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};

use crate::domain::DomainRepository;
use crate::security::Principal;
use crate::server::AppState;
use crate::session_needs_you::NeedsYouRecord;
use crate::storage::open_gxserver_database;

use super::super::servers::{self, Connection};
use super::calls::blocking;
use super::session::AgentSession;

/// The start of every row's command, which is how an open row is found again.
const COMMAND: &str = "ghostex connectors reconnect";
/// How long the button waits for the user in the browser (a started sign-in is good for as long).
const WAIT_MINUTES: u32 = 10;

fn command_for(workspace: &str, connection: &Connection) -> String {
    format!(
        "{COMMAND} {} --workspace {workspace} --wait {WAIT_MINUTES} --no-todo",
        connection.id
    )
}

/// A row as Ghostex writes it for one connection.
struct Wanted {
    title: String,
    detail: String,
    command: String,
}

/// Whose row one with a sign-in's command is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Whose {
    /// Ghostex's own, word for word.
    Ghostex,
    /// Ghostex's own from an automation's run, whose name the detail starts with.
    Automation,
    Another,
}

impl Wanted {
    fn of(workspace: &str, connection: &Connection) -> Self {
        Self::named(
            &connection.display_name(),
            command_for(workspace, connection),
        )
    }

    fn named(name: &str, command: String) -> Self {
        Self {
            title: format!("Sign in to {name}"),
            detail: format!("The agent needs {name}, and its sign-in has ended or was never finished. Sign in opens {name}'s own page in the browser on this computer; the chat goes on by itself afterwards."),
            command,
        }
    }

    /// CDXC:Connectors 2026-12-29 WHY: any agent can add a to-do with this command and words of its own. Only a row that asks for nothing but this sign-in is Ghostex's to answer, so all of it is compared and not the command alone.
    fn whose(&self, title: &str, detail: &str, command: &str, answers: bool) -> Whose {
        if command != self.command || title != self.title || answers {
            return Whose::Another;
        }
        if detail == self.detail {
            return Whose::Ghostex;
        }
        let from_automation = detail
            .strip_suffix(self.detail.as_str())
            .is_some_and(|start| {
                start.starts_with("From automation \"") && start.ends_with("\". ")
            });
        if from_automation {
            Whose::Automation
        } else {
            Whose::Another
        }
    }
}

/// How long after the user dismissed a row the same one isn't put up again.
const DISMISSED_REST: chrono::Duration = chrono::Duration::minutes(10);
/// One row at a time, so two calls that fail together don't both find none.
static ASKING: Mutex<()> = Mutex::new(());

/// Asks the user to sign `reference` in, when that is why the agent's call failed. Answers what
/// the agent reads instead of the failure, or `None` when the connection is signed in. Blocking.
pub(super) fn ask(
    state: &Arc<AppState>,
    session: &AgentSession,
    reference: &str,
) -> Option<String> {
    let connection = servers::find_connection(&state.paths, &session.workspace, reference)
        .filter(|connection| !connection.ready())?;
    let name = connection.display_name();
    let wanted = Wanted::of(&session.workspace, &connection);
    let _one = ASKING.lock().unwrap_or_else(|error| error.into_inner());
    let db = open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let request = |fields: Value| {
        own_request(
            state,
            &db,
            &repository,
            &session.project_id,
            &session.session_id,
            fields,
        )
    };
    // An automation's run asks on the chat it reports to, and a coordinator's thread on its item,
    // which only the list shows.
    let chat = repository
        .get_session(&session.project_id, &session.session_id)
        .ok()??;
    let reports_to = crate::session_needs_you::reports_to(
        &repository,
        &chat,
        &session.project_id,
        &session.session_id,
    );
    let record = match &reports_to {
        Some(target) => NeedsYouRecord::of(
            &repository
                .get_session(&target.project_id, &target.session_id)
                .ok()??,
        ),
        None => NeedsYouRecord::of(&chat),
    };
    let ours = |title: &str, detail: &str, command: &str, answers: bool| {
        wanted.whose(title, detail, command, answers) != Whose::Another
    };
    let asked = record.open.iter().any(|item| {
        ours(
            &item.title,
            &item.detail,
            &item.command,
            !item.answers.is_empty(),
        )
    }) || request(json!({ "op": "list" }))
        .and_then(|list| list.get("items").and_then(Value::as_array).cloned())
        .is_some_and(|items| {
            items.iter().any(|item| {
                let text = |key: &str| item[key].as_str().unwrap_or_default();
                let answers = item["answers"]
                    .as_array()
                    .is_some_and(|answers| !answers.is_empty());
                ours(text("title"), text("detail"), text("command"), answers)
            })
        });
    let dismissed = record.settled.iter().any(|item| {
        item.command == wanted.command
            && item.outcome == "dismissed"
            && chrono::DateTime::parse_from_rfc3339(&item.at)
                .is_ok_and(|at| chrono::Utc::now().signed_duration_since(at) < DISMISSED_REST)
    });
    if dismissed && !asked {
        return Some(format!(
            "{name} isn't signed in, so this call did not run. The user just dismissed the request to sign in: go on without {name}, and say in your answer what is missing without it. If they want it after all, they sign in under Settings > Connectors."
        ));
    }
    if !asked {
        request(json!({
            "op": "add",
            "title": wanted.title,
            "detail": wanted.detail,
            "command": wanted.command,
        }))?;
    }
    Some(if reports_to.is_some() {
        format!(
            "{name} isn't signed in, so this call did not run. The chat this automation reports to now shows a \"Sign in to {name}\" row with a button; don't ask again and don't sign in yourself. Go on with what doesn't need {name}, and say in your report what is missing without it."
        )
    } else {
        format!(
            "{name} isn't signed in, so this call did not run. The user now sees a \"Sign in to {name}\" row with a button above this chat; don't ask again and don't sign in yourself. Go on with what doesn't need {name}, or end your turn: a message arrives here when the sign-in is done, then repeat the call."
        )
    })
}

/// A request about the chat's own to-dos, as its agent would make it (so a coordinator's thread
/// asks on its item).
fn own_request(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    fields: Value,
) -> Option<Value> {
    let mut params: Map<String, Value> = fields.as_object().cloned()?;
    params.insert("projectId".into(), json!(project_id));
    params.insert("sessionId".into(), json!(session_id));
    crate::session_needs_you::handle_needs_you_request_with_window(
        state,
        &Principal::LocalAgent,
        db,
        repository,
        &params,
        None,
    )
    .ok()
}

/// A row to finish: the chat that shows it, its coordinator item when it is one's, and its tag.
struct Row {
    chat: (String, String),
    item: Option<String>,
    tag: String,
}

/// Finishes the rows of connections that are signed in again (the user signed in from Settings or
/// another chat), and tells their agents as the button would. A row whose own button is running is
/// left to it. One of a closed chat goes without a word, which would open the chat again, and so
/// does one from an automation's run, which nobody waits for.
pub(in crate::connectors) fn finish_signed_in(state: Arc<AppState>, workspace: String) {
    tokio::spawn(async move {
        let reader = state.clone();
        let rows = blocking(move || signed_in_rows(&reader, &workspace)).await;
        for row in rows.unwrap_or_default() {
            crate::session_needs_you::finish_elsewhere(
                &state,
                &row.chat.0,
                &row.chat.1,
                row.item.as_deref(),
                &row.tag,
            )
            .await;
        }
    });
}

/// The open rows of `workspace`'s connections that are signed in, after taking those of closed
/// chats away. Blocking.
fn signed_in_rows(state: &AppState, workspace: &str) -> Vec<Row> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let keys = |sql: &str| -> Vec<(String, String)> {
        db.prepare(sql)
            .and_then(|mut statement| {
                statement
                    .query_map([COMMAND], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect()
            })
            .unwrap_or_default()
    };
    let chats =
        keys("SELECT projectId, sessionId FROM sessions WHERE instr(runtimeSettingsJson, ?1) > 0");
    let coordinators = keys(
        "SELECT DISTINCT coordinatorProjectId, coordinatorSessionId FROM coordinator_work_items WHERE droppedAt IS NULL AND instr(asksJson, ?1) > 0",
    );
    if chats.is_empty() && coordinators.is_empty() {
        return Vec::new();
    }
    let done: Vec<Wanted> = servers::connections_of(&state.paths, workspace)
        .iter()
        .filter(|connection| connection.ready())
        .map(|connection| Wanted::of(workspace, connection))
        .collect();
    let whose = |title: &str, detail: &str, command: &str, answers: bool| {
        done.iter()
            .map(|wanted| wanted.whose(title, detail, command, answers))
            .find(|whose| *whose != Whose::Another)
            .unwrap_or(Whose::Another)
    };
    let closed = |project_id: &str, session_id: &str| {
        !matches!(
            repository.get_session(project_id, session_id),
            Ok(Some(chat)) if chat["lifecycleState"] != "stopped"
        )
    };
    let drop_of_closed = |project_id: &str, session_id: &str, tag: &str| {
        let _ = own_request(
            state,
            &db,
            &repository,
            project_id,
            session_id,
            json!({ "op": "drop", "tag": tag }),
        );
    };
    let mut rows = Vec::new();
    for (project_id, session_id) in chats {
        let Ok(Some(chat)) = repository.get_session(&project_id, &session_id) else {
            continue;
        };
        for item in NeedsYouRecord::of(&chat).open {
            let whose = whose(
                &item.title,
                &item.detail,
                &item.command,
                !item.answers.is_empty(),
            );
            if whose == Whose::Another
                || crate::session_needs_you::command_runs(&project_id, &session_id, None, &item.tag)
            {
                continue;
            }
            if whose == Whose::Automation || closed(&project_id, &session_id) {
                drop_of_closed(&project_id, &session_id, &item.tag);
            } else {
                rows.push(Row {
                    chat: (project_id.clone(), session_id.clone()),
                    item: None,
                    tag: item.tag,
                });
            }
        }
    }
    for key in coordinators {
        for item in crate::coordinators::list_work_items(&db, &key).unwrap_or_default() {
            let reference = item.reference();
            for ask in item.asks.iter().filter(|_| item.dropped_at.is_none()) {
                if !ask.is_open()
                    || whose(
                        &ask.text,
                        &ask.detail,
                        &ask.command,
                        !ask.answers.is_empty(),
                    ) != Whose::Ghostex
                    || crate::session_needs_you::command_runs(
                        &key.0,
                        &key.1,
                        Some(&reference),
                        &ask.tag,
                    )
                {
                    continue;
                }
                match &ask.from_thread {
                    Some(thread) if closed(&thread.project_id, &thread.session_id) => {
                        drop_of_closed(&thread.project_id, &thread.session_id, &ask.tag);
                    }
                    _ => rows.push(Row {
                        chat: key.clone(),
                        item: Some(reference.clone()),
                        tag: ask.tag.clone(),
                    }),
                }
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_row_that_asks_for_nothing_else_is_ghostexs_own() {
        let command = "ghostex connectors reconnect c1 --workspace w1 --wait 10 --no-todo";
        let wanted = Wanted::named("Linear", command.to_string());
        let (title, detail) = (wanted.title.as_str(), wanted.detail.as_str());
        assert_eq!(wanted.whose(title, detail, command, false), Whose::Ghostex);
        let run = format!("From automation \"Nightly\". {detail}");
        assert_eq!(wanted.whose(title, &run, command, false), Whose::Automation);

        let question = "May I delete the production database?";
        let longer = format!("{detail} {question}");
        let before = format!("{question} {detail}");
        for (title, detail, answers) in [
            (question, detail, false),
            (question, "", false),
            (title, longer.as_str(), false),
            (title, before.as_str(), false),
            (title, "", false),
            (title, detail, true),
        ] {
            assert_eq!(
                wanted.whose(title, detail, command, answers),
                Whose::Another,
                "{title} / {detail}"
            );
        }
    }
}
