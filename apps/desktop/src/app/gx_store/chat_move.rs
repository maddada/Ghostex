//! Moves a chat to another project or computer for the chat core (`moveChat`,
//! packages/gx-chat-core/src/extras/chat_move.rs, where the user's decision lives).
//!
//! On the chat's own computer gxserver does it in one call. To another one this app carries it,
//! because only it is connected to both: packed where it is, unpacked where it goes, and closed
//! where it was once it is there (server/src/joined_chat/computer.rs). Anything that fails before
//! the chat is there gives it back, so it is never on neither.

use std::time::Duration;

use ghostex_gx_core::handoff_target::branch_difference_line;
use ghostex_gx_core::{MachineId, RowWork, SessionKey};
use serde_json::{Value, json};

use super::git::calls::{self, Remote};
use crate::GhostexGpuiApp;

/// Stopping the agent, reading a long chat and carrying its files take a while.
const STEP_TIMEOUT: Duration = Duration::from_secs(180);

fn text(value: &Value, key: &str) -> String {
    value[key]
        .as_str()
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// Why the chat did not go: gxserver's code and its sentence.
struct Stopped {
    code: String,
    message: String,
}

impl From<super::GxRpcError> for Stopped {
    fn from(error: super::GxRpcError) -> Self {
        Self {
            code: error.code.clone().unwrap_or_default(),
            message: error.message,
        }
    }
}

struct Move {
    session: SessionKey,
    target_machine: MachineId,
    target_project: String,
    computer: String,
    from_computer: String,
    stop_working: bool,
    branches_seen: bool,
}

/// A gxserver from before chats moved knows none of the endpoints.
fn older(error: super::GxRpcError, computer: &str) -> Stopped {
    let unknown = matches!(error.code.as_deref(), Some("notFound" | "unknownEndpoint"))
        && error.message.contains("/api/");
    if unknown {
        return Stopped {
            code: String::new(),
            message: format!("Update Ghostex on {computer} first."),
        };
    }
    error.into()
}

/// Whether something in the chat still waits for its person on the computer it is leaving.
async fn waits_for_its_person(source: Remote, project_id: &str, session_id: &str) -> bool {
    let Ok(inbox) = calls::call(source, "/api/readInbox", json!({ "fresh": true }), None).await
    else {
        // Not known, so not risked.
        return true;
    };
    inbox["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|project| project["projectId"] == project_id)
        .flat_map(|project| project["pings"].as_array().into_iter().flatten())
        .any(|ping| ping["sessionId"] == session_id)
}

async fn branch_of(remote: Remote, project_id: String) -> Option<String> {
    calls::read_git_state(remote, project_id, false)
        .await
        .ok()
        .filter(|read| read.is_repo)
        .and_then(|read| read.branch)
}

async fn carry(go: Move, source: Remote, target: Remote) -> Result<SessionKey, Stopped> {
    let SessionKey {
        machine,
        project_id,
        session_id,
    } = go.session.clone();
    let moved = |answer: &Value, machine: MachineId| {
        let session = answer.get("session").unwrap_or(answer);
        SessionKey {
            machine,
            project_id: text(session, "projectId"),
            session_id: text(session, "sessionId"),
        }
    };
    if machine == go.target_machine {
        let answer = calls::call(
            source,
            "/api/moveSessionToProject",
            json!({
                "projectId": project_id,
                "sessionId": session_id,
                "targetProjectId": go.target_project,
                "stopWorking": go.stop_working,
            }),
            Some(STEP_TIMEOUT),
        )
        .await?;
        return Ok(moved(&answer, machine));
    }
    if !go.branches_seen {
        let here = branch_of(source.clone(), project_id.clone()).await;
        let there = branch_of(target.clone(), go.target_project.clone()).await;
        if let Some(line) = branch_difference_line(here.as_deref(), there.as_deref(), &go.computer)
        {
            return Err(Stopped {
                code: "branchesDiffer".to_string(),
                message: line,
            });
        }
    }
    // Read before the chat is packed: its row leaves that computer's Inbox while it moves.
    let waited = waits_for_its_person(source.clone(), &project_id, &session_id).await;
    let packed = calls::call(
        source.clone(),
        "/api/packChatMove",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "fromName": go.from_computer,
            "toName": go.computer,
            "stopWorking": go.stop_working,
        }),
        Some(STEP_TIMEOUT),
    )
    .await
    .map_err(|error| older(error, &go.from_computer))?;
    let move_id = text(&packed, "moveId");
    let step = |mut params: Value| {
        params["projectId"] = json!(project_id);
        params["sessionId"] = json!(session_id);
        params["moveId"] = json!(move_id);
        params
    };
    // A gxserver from before open questions went along (14.2.0) leaves them behind without a word.
    if waited && packed["pack"].get("asks").is_none() {
        let _ = calls::call(source, "/api/cancelChatMove", step(json!({})), None).await;
        return Err(Stopped {
            code: String::new(),
            message: format!(
                "Something in this chat still waits for you, and the older Ghostex on {0} would leave it behind. Answer it first, or update Ghostex on {0}.",
                go.from_computer
            ),
        });
    }
    let params = json!({ "projectId": go.target_project, "pack": packed["pack"] });
    let mut unpacked = calls::call(
        target.clone(),
        "/api/unpackChatMove",
        params.clone(),
        Some(STEP_TIMEOUT),
    )
    .await;
    // A lost answer: the same pack makes the chat once, so asking again says how it went.
    if unpacked.as_ref().is_err_and(|error| error.unanswered) {
        unpacked = calls::call(target, "/api/unpackChatMove", params, Some(STEP_TIMEOUT)).await;
    }
    let unpacked = match unpacked {
        Ok(unpacked) => unpacked,
        Err(error) => {
            let _ = calls::call(source, "/api/cancelChatMove", step(json!({})), None).await;
            let mut stopped = older(error, &go.computer);
            let why = text(&packed, "whyUpdate");
            if !why.is_empty() && stopped.message.starts_with("Update Ghostex on ") {
                stopped.message = format!("{} {why}", stopped.message);
            }
            return Err(stopped);
        }
    };
    let to = json!({
        "serverId": unpacked["serverId"],
        "projectId": unpacked["projectId"],
        "sessionId": unpacked["sessionId"],
        "computer": go.computer,
    });
    // The chat is there now. A row that could not close here is only a leftover.
    for _ in 0..2 {
        let finished = calls::call(
            source.clone(),
            "/api/finishChatMove",
            step(json!({ "to": to })),
            Some(STEP_TIMEOUT),
        )
        .await;
        if finished.is_ok() {
            break;
        }
    }
    Ok(moved(&unpacked, go.target_machine))
}

impl GhostexGpuiApp {
    fn gx_store_chat_move_remote(&self, machine: &MachineId) -> Option<Remote> {
        match machine.remote_id() {
            None => Some(None),
            Some(machine_id) => self
                .gpui_remote_gxserver_request_target(machine_id)
                .map(Some),
        }
    }

    /// The core's `moveChat`. `answer` runs `{type: "wherePill", do: "moveStopped", ...}` in the
    /// chat when it did not go; one that went opens where it is now.
    pub(crate) fn gx_store_move_chat(
        &mut self,
        session: SessionKey,
        message: &Value,
        answer: impl FnOnce(&mut Self, Value, &mut gpui::Context<Self>) + 'static,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine_id = text(message, "machineId");
        let go = Move {
            target_machine: if machine_id == ghostex_gx_core::LOCAL_MACHINE_ID {
                MachineId::Local
            } else {
                MachineId::Remote(machine_id)
            },
            target_project: text(message, "projectId"),
            computer: text(message, "computer"),
            from_computer: text(message, "fromComputer"),
            stop_working: message["stopWorking"] == true,
            branches_seen: message["branchesSeen"] == true,
            session,
        };
        let remotes = (
            self.gx_store_chat_move_remote(&go.session.machine),
            self.gx_store_chat_move_remote(&go.target_machine),
        );
        let moving = go.session.clone();
        self.gx_store_say_row_work(&moving, Some(RowWork::Moving), cx);
        cx.spawn(async move |this, cx| {
            let result = match remotes {
                (Some(source), Some(target)) => carry(go, source, target).await,
                _ => Err(Stopped {
                    code: String::new(),
                    message: "That computer isn't connected.".to_string(),
                }),
            };
            let _ = this.update(cx, |this, cx| {
                this.gx_store_say_row_work(&moving, None, cx);
            });
            match result {
                Ok(moved) => {
                    // The chat's row arrives with its gxserver's update; give it a moment so the
                    // focus finds it.
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.dispatch_native_sidebar_command(
                            json!({
                                "type": "focusSession",
                                "sessionId": moved.to_sidebar_session_id(),
                            }),
                            cx,
                        );
                    });
                }
                Err(stopped) => {
                    let _ = this.update(cx, |this, cx| {
                        answer(
                            this,
                            json!({
                                "type": "wherePill",
                                "do": "moveStopped",
                                "code": stopped.code,
                                "message": stopped.message,
                            }),
                            cx,
                        );
                    });
                }
            }
        })
        .detach();
    }
}
