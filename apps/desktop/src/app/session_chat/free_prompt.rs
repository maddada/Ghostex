//! Typing a command into a terminal that is already open: Run in terminal, Paste in terminal and a
//! rerun Action. The terminal's own server decides whether it is free (server/src/zmx/shell_prompt.rs).

use serde_json::json;

use crate::app::gx_store::gx_rpc;
use crate::app::model::GpuiRemoteGxserverRequestTarget;

/// Answers of a server that turned the request down before it typed anything. `terminalBusy` is
/// another one, after which the next terminal is tried.
const TURNED_DOWN: [&str; 6] = [
    "approvalRequired",
    "approvalDenied",
    "ownerApprovalNeeded",
    "forbidden",
    "unauthorized",
    "notFound",
];

pub(crate) enum TypedAtPrompt {
    Typed,
    /// Something runs in it. Nothing was typed.
    Busy,
    /// Its server can't say: the terminal does not run, or the server is too old. Nothing was typed.
    Unknown,
    /// Nothing was typed, for the reason given.
    TurnedDown(String),
    /// The link broke after the request went out, so it must not go out a second time.
    MayHaveArrived,
}

/// Types `text` (with its Enter, if it has one) at the terminal's empty prompt.
///
/// CDXC:Terminal 2026-12-28 DECISION:
/// User (Q3251, "Commands panel and half-typed text"): the command gets a clean line, in Classic as in Flow: half-typed text stays on the screen above it to read, and the command runs alone, wherever the cursor stood. The same for Paste in terminal, for a rerun Action and on the phone. A terminal in which something runs gets nothing.
/// SEE-ALSO: server/src/ghostex_cli/run_in_terminal.rs and apps/mobile/app/src/chat/native/sessionShell.ts ask the same way.
pub(crate) async fn type_at_free_prompt(
    target: Option<GpuiRemoteGxserverRequestTarget>,
    project_id: &str,
    session_id: &str,
    text: String,
) -> TypedAtPrompt {
    let ids = json!({ "projectId": project_id, "sessionId": session_id });
    let mut asked = ids.clone();
    asked["withPrompt"] = json!(true);
    let read = gx_rpc(target.clone(), "/api/readSessionText", asked).await;
    match read.ok().and_then(|read| read["atPrompt"].as_bool()) {
        Some(true) => {}
        Some(false) => return TypedAtPrompt::Busy,
        None => return TypedAtPrompt::Unknown,
    }
    // In one step with a last look on the server: it may have become busy since. The server also
    // drops what stands at the prompt.
    let mut typed = ids;
    typed["text"] = json!(text);
    typed["atPromptOnly"] = json!(true);
    let Err(error) = gx_rpc(target, "/api/sendSessionText", typed).await else {
        return TypedAtPrompt::Typed;
    };
    match error.code.as_deref() {
        Some("terminalBusy") => TypedAtPrompt::Busy,
        Some(code) if TURNED_DOWN.contains(&code) => TypedAtPrompt::TurnedDown(error.message),
        _ => TypedAtPrompt::MayHaveArrived,
    }
}

impl crate::GhostexGpuiApp {
    /// Says why a command was not typed, or that it may not have been.
    pub(crate) fn typed_at_prompt_notice(
        &mut self,
        typed: &TypedAtPrompt,
        cx: &mut gpui::Context<Self>,
    ) {
        let (title, why) = match typed {
            TypedAtPrompt::TurnedDown(why) => ("Command not sent", why.as_str()),
            TypedAtPrompt::MayHaveArrived => (
                "Command may not have arrived",
                "Check this terminal before you run it again.",
            ),
            _ => return,
        };
        self.dispatch_gpui_workspace_action_toast("warning", title, why, cx);
    }
}
