//! Delete a chat, from its menu or from Search, and the toast whose Undo brings it back.
//!
//! gxserver hides the chat at once and removes it only when nothing can bring it back any more
//! (`/api/deleteSession`, server/src/session_delete.rs), so an Undo gives back the same chat: its
//! place, name, group, waiting messages and links were never touched. The rows that ask first are
//! gx-core's (sidebar_menu/delete_chat.rs, quick_access/found.rs).
//!
//! CDXC:Sidebar 2026-12-31 WHY:
//! The toast is one of its own, not the chat list's (undo.rs): there a Park a moment later takes the
//! notice's place, and a deleted chat has no other way back. A chat deleted while the toast shows
//! joins it, for the same reason. It stays for 10 seconds; gxserver waits longer, so an Undo on the
//! toast's last moment still comes in time.

use std::cell::RefCell;
use std::rc::Rc;
use web_time::{Duration, Instant};

use ghostex_gx_core::confirm_in_place::CONFIRMED_IN_PLACE;
use ghostex_gx_core::{
    Event, Intent, SessionKey, session_history_id, session_key_from_history_id,
    terminal_lifecycle_fallback_focus,
};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::{GxRpcError, gx_rpc_with_timeout};
use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, GpuiChatUndoToast,
};

const SHOWN_MS: u64 = 10_000;
const TOAST_ID: &str = "chat-deleted";
const TIMEOUT: Duration = Duration::from_secs(20);

struct Deleted {
    session: SessionKey,
    title: String,
    /// It had the focus, which it gets back.
    focused: bool,
}

#[derive(Default)]
struct Shown {
    chats: Vec<Deleted>,
    last_at: Option<Instant>,
    /// A key was typed since: Cmd+Z is the text's again (undo.rs).
    typed: bool,
}

impl Shown {
    fn is_live(&self) -> bool {
        self.last_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(SHOWN_MS))
    }
}

thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::new(Shown::default());
}

fn now_ms() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

/// When the toast with an Undo came, while Cmd+Z may still run it.
#[cfg(not(ghostex_web))]
pub(super) fn undo_shown_at() -> Option<Instant> {
    SHOWN.with_borrow(|shown| shown.last_at.filter(|_| shown.is_live() && !shown.typed))
}

#[cfg(not(ghostex_web))]
pub(super) fn note_typed() {
    SHOWN.with_borrow_mut(|shown| shown.typed = true);
}

impl GhostexGpuiApp {
    /// `{type: "command", message: {type: "deleteSession", sessionId}, confirmedInPlace: true}`: the
    /// second click on Delete in a chat's menu.
    pub(crate) fn delete_native_sidebar_chat(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        if command[CONFIRMED_IN_PLACE] != true {
            return;
        }
        let row = command["message"]["sessionId"].as_str();
        let Some(session) = row.and_then(SessionKey::parse_sidebar_session_id) else {
            return;
        };
        let groups = &self.gx_store_view_for_row(row).groups;
        let title = (groups.iter())
            .flat_map(|group| &group.core.sessions)
            .find(|drawn| drawn.row.key.as_ref() == Some(&session))
            .map(|drawn| drawn.row.display_title.clone())
            .unwrap_or_default();
        self.delete_chat(session, title, cx);
    }

    /// `{type: "deletePreviousSession", historyId, title}`: the same for a closed chat in Search,
    /// whose row asked.
    pub(crate) fn delete_closed_chat(&mut self, message: &Value, cx: &mut gpui::Context<Self>) {
        let history_id = message["historyId"].as_str();
        let Some(session) = history_id.and_then(session_key_from_history_id) else {
            return;
        };
        let title = message["title"].as_str().unwrap_or_default().to_string();
        self.delete_chat(session, title, cx);
    }

    fn delete_chat(&mut self, session: SessionKey, title: String, cx: &mut gpui::Context<Self>) {
        let focused = self.gx_store.core.focus().focused_session.as_ref() == Some(&session);
        let remote = match session.machine.remote_id() {
            None => None,
            Some(machine) => match self.gpui_remote_gxserver_request_target(machine) {
                Some(target) => Some(target),
                None => {
                    self.chat_not_deleted(
                        &session,
                        ghostex_i18n::tr("That computer isn't connected."),
                        cx,
                    );
                    return;
                }
            },
        };
        self.gx_store_untrack_untouched_draft(&session);
        let next = terminal_lifecycle_fallback_focus(&self.gx_store.core, &session);
        self.show_deleted_chat(&session, false, cx);
        if let Some(next) = next {
            self.gx_store_focus_after(&next, cx);
        }
        cx.spawn(async move |this, cx| {
            let answer = call(remote, "/api/deleteSession", &session).await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(_) => this.say_chat_deleted(
                    Deleted {
                        session,
                        title,
                        focused,
                    },
                    cx,
                ),
                Err(error) => {
                    this.show_deleted_chat(&session, true, cx);
                    this.chat_not_deleted(&session, &error.message, cx);
                }
            });
        })
        .detach();
    }

    /// Takes the chat's row away, or puts it back, before gxserver's own list says so.
    fn show_deleted_chat(
        &mut self,
        session: &SessionKey,
        shown: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let session = session.clone();
        let intent = match shown {
            true => Intent::UnhideSession { session },
            false => Intent::HideSession { session },
        };
        let output = self.gx_store.core.handle(Event::Intent(intent), now_ms());
        if !output.changes.is_empty() {
            self.gx_store.sidebar_list.note_changes(&output.changes);
            self.gx_store_update_sidebar_list(cx);
            #[cfg(not(ghostex_web))]
            self.gx_store_publish_workspace_focus(cx);
        }
    }

    fn chat_not_deleted(
        &mut self,
        session: &SessionKey,
        reason: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.search_shows_chat_again(session, cx);
        self.dispatch_gpui_sidebar_toast(
            "error",
            ghostex_i18n::tr("Couldn't delete the chat"),
            &ghostex_i18n::tr_sent(reason),
            cx,
        );
    }

    fn search_shows_chat_again(&mut self, session: &SessionKey, cx: &mut gpui::Context<Self>) {
        let message = json!({
            "type": "chatIsBack",
            "historyId": session_history_id(session),
        });
        self.quick_access_receive(message, cx);
    }

    fn say_chat_deleted(&mut self, chat: Deleted, cx: &mut gpui::Context<Self>) {
        let title = SHOWN.with_borrow_mut(|shown| {
            if !shown.is_live() {
                shown.chats.clear();
            }
            shown.chats.retain(|other| other.session != chat.session);
            shown.chats.push(chat);
            shown.last_at = Some(Instant::now());
            shown.typed = false;
            match shown.chats.as_slice() {
                [one] if one.title.trim().is_empty() => ghostex_i18n::tr("Chat deleted").into(),
                [one] => ghostex_i18n::tr_args("Deleted “{title}”", &[("title", one.title.trim())]),
                chats => ghostex_i18n::tr_args(
                    "Deleted {count} chats",
                    &[("count", &chats.len().to_string())],
                ),
            }
        });
        let app = cx.weak_entity();
        let run: Rc<dyn Fn(&mut gpui::App)> = Rc::new(move |cx: &mut gpui::App| {
            let _ = app.update(cx, |app, cx| app.undo_deleted_chats(cx));
        });
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id: TOAST_ID.to_string(),
                level: GpuiAppToastLevel::Success,
                title,
                description: None,
                copy_text: None,
                action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                    chat: gpui::WeakEntity::new_invalid(),
                    // gxserver removes the chat a while later, so the toast doesn't wait for the
                    // pointer (`ends_on_time`).
                    command: json!({ "undoChatDelete": TOAST_ID }),
                    label: None,
                    run: Some(run),
                }))),
                loading: false,
                persistent: false,
                duration_ms: SHOWN_MS,
                epoch: 0,
            },
            cx,
        );
    }

    /// Undo on the toast, or Cmd+Z while it shows: every chat it names comes back.
    pub(crate) fn undo_deleted_chats(&mut self, cx: &mut gpui::Context<Self>) {
        let chats = SHOWN.with_borrow_mut(|shown| {
            shown.last_at = None;
            std::mem::take(&mut shown.chats)
        });
        self.remove_gpui_app_toast(TOAST_ID, cx);
        for chat in chats {
            self.undo_deleted_chat(chat, cx);
        }
    }

    fn undo_deleted_chat(&mut self, chat: Deleted, cx: &mut gpui::Context<Self>) {
        let machine = chat.session.machine.remote_id();
        let remote = machine.map(|id| self.gpui_remote_gxserver_request_target(id));
        cx.spawn(async move |this, cx| {
            let answer = match remote {
                Some(None) => Err(ghostex_i18n::tr("That computer isn't connected.").to_string()),
                remote => call(remote.flatten(), "/api/undoDeleteSession", &chat.session)
                    .await
                    .map_err(|error| ghostex_i18n::tr_sent(&error.message).to_string()),
            };
            let _ = this.update(cx, |this, cx| match answer {
                Ok(_) => this.deleted_chat_is_back(&chat, cx),
                Err(reason) => this.dispatch_gpui_sidebar_toast(
                    "error",
                    ghostex_i18n::tr("Couldn't bring the chat back"),
                    &reason,
                    cx,
                ),
            });
        })
        .detach();
    }

    fn deleted_chat_is_back(&mut self, chat: &Deleted, cx: &mut gpui::Context<Self>) {
        self.show_deleted_chat(&chat.session, true, cx);
        self.search_shows_chat_again(&chat.session, cx);
        // Flow puts its island back where it was; Classic shows it again if it was the one shown.
        #[cfg(not(ghostex_web))]
        self.islands_undeleted(&chat.session, cx);
        if chat.focused {
            self.gx_store_focus_after(&chat.session, cx);
        }
    }

    /// Classic's focus goes to `session`; Flow's strip goes its own way.
    fn gx_store_focus_after(&mut self, session: &SessionKey, cx: &mut gpui::Context<Self>) {
        if session.machine.is_local() {
            self.gx_store_focus_replacement_session(session, cx);
        } else {
            #[cfg(not(ghostex_web))]
            self.gx_store_focus_remote_replacement(session, cx);
        }
    }
}

async fn call(
    remote: crate::app::gx_store::git::calls::Remote,
    path: &str,
    session: &SessionKey,
) -> Result<Value, GxRpcError> {
    let params = json!({
        "projectId": session.project_id,
        "sessionId": session.session_id,
    });
    gx_rpc_with_timeout(remote, path, params, TIMEOUT).await
}
