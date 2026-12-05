//! "Trust <project>'s project file?": the question the app asks before the first new worktree
//! of a repository whose Cursor or Conductor file gxserver may not run yet.
//!
//! The two calls that create worktrees (`gx_store/rpc.rs` for the Add Worktree dialog and the
//! sidebar, `native_chat/rpc.rs` for the chat's worktree tray) mark such a request with
//! `askProjectFileTrust`. gxserver then refuses it with `projectFileTrust` before it creates
//! anything; the call asks here, waits for the answer in the notice modal (Not now, Trust this
//! project), trusts the repository on that computer for a yes, and sends the request again. A
//! Not now sends it without the mark, so the worktree is made without the file's commands.
//!
//! SEE-ALSO: server/src/project_file.rs (CDXC:Worktrees 2026-12-03 DECISION: Q5828, Q5829 "trust
//! once"), server/src/server/worktree_ops/project_file.rs (the refusal and `/api/projectFile`),
//! apps/desktop/src/app/notice_modal_host.rs (the modal).
#![cfg_attr(ghostex_web, allow(dead_code))] // The browser build never asks: its calls never mark.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

use futures::channel::{mpsc, oneshot};
use serde_json::Value;

pub(crate) const ASK_PARAM: &str = "askProjectFileTrust";
pub(crate) const TRUST_ERROR_CODE: &str = "projectFileTrust";
pub(crate) const PROJECT_FILE_PATH: &str = "/api/projectFile";

/// One question as the modal shows it.
pub(crate) struct ProjectFileTrustAsk {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) message: String,
}

static ASKS: Mutex<Option<mpsc::UnboundedSender<ProjectFileTrustAsk>>> = Mutex::new(None);
static WAITING: LazyLock<Mutex<HashMap<String, oneshot::Sender<bool>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_ASK: AtomicU64 = AtomicU64::new(1);

/// The questions' queue for the app window that shows them; `None` while another window's
/// queue is still open.
pub(crate) fn install() -> Option<mpsc::UnboundedReceiver<ProjectFileTrustAsk>> {
    let mut asks = ASKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if asks.as_ref().is_some_and(|sender| !sender.is_closed()) {
        return None;
    }
    let (sender, receiver) = mpsc::unbounded();
    *asks = Some(sender);
    Some(receiver)
}

fn can_ask() -> bool {
    ASKS.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|sender| !sender.is_closed())
}

/// Whether `path` with `params` creates a new worktree gxserver may refuse for trust, and this
/// app can ask.
pub(crate) fn marks(path: &str, params: &Value) -> bool {
    let creates = match path {
        "/api/createProjectWorktree" => true,
        "/api/createWorktreeSession" => params.get("existingWorktree").is_none(),
        "/api/draftWorktree" => {
            params
                .get("start")
                .and_then(|start| start.get("mode"))
                .and_then(Value::as_str)
                == Some("newWorktree")
        }
        _ => false,
    };
    creates && can_ask()
}

/// `params` with the mark set to `ask`.
pub(crate) fn marked(params: &Value, ask: bool) -> Value {
    let mut params = params.clone();
    if let Some(object) = params.as_object_mut() {
        object.insert(ASK_PARAM.to_string(), Value::Bool(ask));
    }
    params
}

/// The project whose file the refusal is about: the one the request names.
pub(crate) fn project_id(params: &Value) -> Option<String> {
    params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The modal's words for `/api/projectFile`'s status answer.
fn ask_words(status: &Value) -> (String, String) {
    let project = status
        .get("projectName")
        .and_then(Value::as_str)
        .unwrap_or("This project");
    let file = status.get("file").cloned().unwrap_or(Value::Null);
    let name = file
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("its project file");
    let has_cleanup = file
        .get("cleanup")
        .and_then(Value::as_array)
        .is_some_and(|cleanup| !cleanup.is_empty());
    let commands = if has_cleanup {
        "the setup and cleanup commands"
    } else {
        "the setup commands"
    };
    (
        format!("Trust {project}'s project file?"),
        format!(
            "Ghostex will run {commands} in {name} for every new worktree, including later changes."
        ),
    )
}

/// Asks about the project file `status` describes and waits for the answer: true for Trust this
/// project. No window to ask in reads as Not now.
pub(crate) async fn ask(status: &Value) -> bool {
    let Some(sender) = ASKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
    else {
        return false;
    };
    let id = format!(
        "project-file-trust-{}",
        NEXT_ASK.fetch_add(1, Ordering::Relaxed)
    );
    let (answer, answered) = oneshot::channel();
    WAITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id.clone(), answer);
    let (title, message) = ask_words(status);
    if sender
        .unbounded_send(ProjectFileTrustAsk {
            id: id.clone(),
            title,
            message,
        })
        .is_err()
    {
        WAITING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id);
        return false;
    }
    answered.await.unwrap_or(false)
}

impl crate::GhostexGpuiApp {
    /// Shows each question as a notice (Not now, Trust this project) in this window, the first
    /// app window to call it.
    pub(crate) fn start_project_file_trust_asks(&mut self, cx: &mut gpui::Context<Self>) {
        use crate::app::window::toast::{GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel};
        use futures::StreamExt as _;
        let Some(mut asks) = install() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            while let Some(ask) = asks.next().await {
                let id = ask.id.clone();
                let toast = GpuiAppToast {
                    id: ask.id.clone(),
                    level: GpuiAppToastLevel::Info,
                    title: ask.title,
                    description: Some(ask.message),
                    copy_text: None,
                    action: Some(GpuiAppToastAction::ProjectFileTrust { ask_id: ask.id }),
                    loading: false,
                    persistent: true,
                    duration_ms: 0,
                    epoch: 0,
                };
                if this
                    .update(cx, |this, cx| this.app_notice_push(toast, cx))
                    .is_err()
                {
                    answer(&id, false);
                    break;
                }
            }
        })
        .detach();
    }
}

/// The modal's answer to the question `id`.
pub(crate) fn answer(id: &str, trust: bool) {
    if let Some(waiting) = WAITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(id)
    {
        let _ = waiting.send(trust);
    }
}
