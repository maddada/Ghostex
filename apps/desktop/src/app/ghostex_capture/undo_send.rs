//! Undo after the prompt box sent something: the prompt waits as long as the Unsend setting says,
//! and Undo opens the box again with its words, pictures and target.
//!
//! CDXC:GhostexCapture 2026-12-28 DECISION:
//! User, of everything sent to an agent from outside its open chat: "I have 5 seconds, for example, to undo when I send the chat, but it's not giving me this option as a toast. … Undo is very important to me." The note under the button is this tool's toast, so Undo stands there; without the button it is a toast in the Ghostex window. The session's computer keeps the message meanwhile (`/api/holdSessionChatAnswer`) and sends it itself when the app goes away.
//! SEE-ALSO: server/src/server/held_answers.rs, apps/desktop/src/app/pending_actions.rs (the same for Live pages).

use std::rc::Rc;
use std::time::Duration;

use ghostex_gx_core::SessionKey;
use gpui::{App, Context};
use serde_json::{Value, json};

use super::drafts::DraftSession;
use super::prompt::Attachment;
use super::send::Remote;
use super::targets::Target;
use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;

/// How much longer than the wait the computer keeps its copy, for a slow link.
const COPY_GRACE_MS: u64 = 4_000;
const UNDO_TRIES: usize = 10;

/// The call that gives the agent the message, kept back while it can be undone.
#[derive(Clone)]
pub(super) struct LastCall {
    pub(super) remote: Remote,
    pub(super) method: &'static str,
    pub(super) params: Value,
}

/// What the box held when it was sent, for Undo.
pub(crate) struct SentPrompt {
    pub(super) id: String,
    pub(super) draft: String,
    pub(super) attachments: Vec<Attachment>,
    pub(super) next_number: u32,
    pub(super) target: Option<Target>,
    pub(super) draft_session: Option<DraftSession>,
    pub(super) call: LastCall,
}

impl LastCall {
    /// Has the computer keep a copy for `wait_ms` and a little longer. An older one can't, and the
    /// app's own wait is all there is.
    pub(super) async fn keep_copy(&self, id: &str, wait_ms: u64) {
        let _ = gx_rpc(
            self.remote.clone(),
            "/api/holdSessionChatAnswer",
            json!({
                "op": "hold",
                "holdId": id,
                "forMs": wait_ms + COPY_GRACE_MS,
                "method": self.method,
                "body": self.params,
                "projectId": self.params["projectId"],
                "sessionId": self.params["sessionId"],
            }),
        )
        .await;
    }

    /// Undo: told again until the computer answers, or the copy went out by itself.
    async fn drop_copy(self, id: &str, executor: gpui::BackgroundExecutor) {
        for _ in 0..UNDO_TRIES {
            let answer = gx_rpc(
                self.remote.clone(),
                "/api/holdSessionChatAnswer",
                json!({
                    "op": "cancel",
                    "holdId": id,
                    "projectId": self.params["projectId"],
                    "sessionId": self.params["sessionId"],
                }),
            )
            .await;
            if answer.is_ok() {
                return;
            }
            executor.timer(Duration::from_secs(1)).await;
        }
    }

    /// Sends it; `held_as` names the copy it takes the place of.
    pub(super) async fn send(mut self, held_as: Option<&str>) -> Result<(), String> {
        if let Some(id) = held_as {
            self.params["heldAs"] = json!(id);
        }
        let path = format!("/api/{}", self.method);
        let receipt = gx_rpc(self.remote, &path, self.params)
            .await
            .map_err(|error| error.message)?;
        let queued = receipt.pointer("/prompt/id").and_then(Value::as_str);
        if self.method == "queueSessionChatPrompt" && queued.is_none_or(|id| id.trim().is_empty()) {
            return Err("The new session did not accept the prompt.".to_string());
        }
        Ok(())
    }
}

impl GhostexGpuiApp {
    /// Sends `sent` once `wait_ms` is over, unless Undo took it back before.
    pub(super) fn send_ghostex_capture_after_undo(
        &mut self,
        sent: SentPrompt,
        note: String,
        session: SessionKey,
        wait_ms: u64,
        cx: &mut Context<Self>,
    ) {
        let id = sent.id.clone();
        self.ghostex_capture.undoable.push(sent);
        if !self.show_ghostex_capture_note(note.clone(), session, Some((id.clone(), wait_ms)), cx) {
            let (app, undo) = (cx.weak_entity(), id.clone());
            let run: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
                let _ = app.update(cx, |app, cx| app.undo_ghostex_capture_send(&undo, cx));
            });
            let command = json!({ "undoCaptureSend": id });
            let mut toast = crate::app::pending_actions::undo_toast(
                &note,
                String::new(),
                command,
                run,
                wait_ms,
            );
            toast.id = "capture-undo".to_string();
            self.upsert_gpui_app_toast(toast, cx);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(wait_ms))
                .await;
            let taken = this.update(cx, |app, _| {
                let undoable = &mut app.ghostex_capture.undoable;
                let at = undoable.iter().position(|sent| sent.id == id)?;
                Some(undoable.remove(at))
            });
            let Ok(Some(sent)) = taken else {
                return;
            };
            if let Err(message) = sent.call.clone().send(Some(&id)).await {
                let _ = this.update(cx, |app, cx| {
                    app.give_back_ghostex_capture_prompt(sent, cx);
                    app.dispatch_gpui_app_modal_toast("warning", "Could not send", &message, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn undo_ghostex_capture_send(&mut self, id: &str, cx: &mut Context<Self>) {
        let undoable = &mut self.ghostex_capture.undoable;
        let Some(at) = undoable.iter().position(|sent| sent.id == id) else {
            self.dispatch_gpui_app_modal_toast(
                "warning",
                "Too late to undo",
                "Your message was already sent.",
                cx,
            );
            return;
        };
        let sent = undoable.remove(at);
        let (id, call) = (sent.id.clone(), sent.call.clone());
        let executor = cx.background_executor().clone();
        cx.background_executor()
            .spawn(async move { call.drop_copy(&id, executor).await })
            .detach();
        self.give_back_ghostex_capture_prompt(sent, cx);
        self.open_ghostex_capture_prompt(cx);
    }

    /// The box holds `sent` again. What was written in it since is kept in Ghostex first.
    fn give_back_ghostex_capture_prompt(&mut self, sent: SentPrompt, cx: &mut Context<Self>) {
        if self.ghostex_capture.prompt.window.is_some() {
            self.close_ghostex_capture_prompt(cx);
        }
        self.put_away_ghostex_capture_draft(cx);
        let prompt = &mut self.ghostex_capture.prompt;
        prompt.draft = sent.draft;
        prompt.attachments = sent.attachments;
        prompt.next_number = sent.next_number;
        prompt.target = sent.target;
        prompt.draft_session = sent.draft_session;
        if self.ghostex_capture.prompt.draft_session.is_some() {
            self.save_ghostex_capture_draft(false, cx);
        }
        cx.notify();
    }
}
