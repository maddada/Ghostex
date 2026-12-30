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
//! joins it, for the same reason. It stays for 10 seconds; gxserver waits 60 from each chat's own
//! Delete (`UNDO_FOR_MS`), so a chat leaves the toast in time for its Undo to work until the end
//! ([`JOINS_FOR`]), and an Undo that got no answer can be pressed again until then ([`UNDO_FOR`]).

use std::cell::RefCell;
use std::rc::Rc;
use web_time::{Duration, Instant};

use ghostex_gx_core::confirm_in_place::CONFIRMED_IN_PLACE;
use ghostex_gx_core::{
    Event, Intent, SessionKey, replacement_focus_excluding, session_history_id,
    session_key_from_history_id,
};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::git::calls::Remote;
use crate::app::gx_store::{GxRpcError, gx_rpc_with_timeout};
use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, GpuiChatUndoToast, UndoClock,
};

const SHOWN: Duration = Duration::from_secs(10);
/// How long a chat's Undo is offered at most. The rest of gxserver's 60 seconds is for the call.
const UNDO_FOR: Duration = Duration::from_secs(55);
/// How long a chat stays on the toast when others join it, each of which shows it anew.
const JOINS_FOR: Duration = Duration::from_secs(45);
const SAY_AGAIN_AFTER: Duration = Duration::from_secs(3);
const TOAST_ID: &str = "chat-deleted";
const SAY_TIMEOUT: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(20);

struct Deleted {
    session: SessionKey,
    title: String,
    /// It had the focus, which it gets back.
    focused: bool,
    /// When Delete was pressed. gxserver counts from a moment later.
    at: Instant,
}

/// The toast with an Undo, one for all windows.
#[derive(Default)]
struct Toast {
    chats: Vec<Deleted>,
    #[cfg_attr(ghostex_web, allow(dead_code))] // undo.rs reads it, which a page doesn't have
    came_at: Option<Instant>,
    until: Option<Instant>,
    /// A key was typed since: Cmd+Z is the text's again (undo.rs).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    typed: bool,
}

impl Toast {
    fn is_live(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }

    /// A chat was deleted. The ones on the toast stay with it while their Undo still works for as
    /// long as it shows.
    fn add(&mut self, chat: Deleted, now: Instant) {
        self.join(chat, now);
        let shown = now + SHOWN;
        // One whose Undo failed was promised its whole time.
        self.show(self.until.map_or(shown, |until| until.max(shown)), now);
    }

    /// An Undo failed and gxserver may still take it: the chat keeps it until its time is over.
    /// Returns whether there is time left.
    fn offer_again(&mut self, chat: Deleted, now: Instant) -> bool {
        let over = chat.at + UNDO_FOR;
        if over <= now + Duration::from_secs(1) {
            return false;
        }
        self.join(chat, now);
        self.show(over, now);
        true
    }

    fn join(&mut self, chat: Deleted, now: Instant) {
        if !self.is_live(now) {
            self.chats.clear();
            self.until = None;
        }
        self.chats
            .retain(|other| other.session != chat.session && now < other.at + JOINS_FOR);
        self.chats.push(chat);
    }

    /// Shows until `until`, or until the first Undo on it stops working.
    fn show(&mut self, until: Instant, now: Instant) {
        let first_over = self.chats.iter().map(|chat| chat.at + UNDO_FOR).min();
        self.until = Some(first_over.map_or(until, |over| until.min(over)));
        self.came_at = Some(now);
        self.typed = false;
    }

    fn take(&mut self) -> Vec<Deleted> {
        std::mem::take(self).chats
    }
}

thread_local! {
    static TOAST: RefCell<Toast> = RefCell::new(Toast::default());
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
    TOAST.with_borrow(|toast| {
        toast
            .came_at
            .filter(|_| toast.is_live(Instant::now()) && !toast.typed)
    })
}

#[cfg(not(ghostex_web))]
pub(super) fn note_typed() {
    TOAST.with_borrow_mut(|toast| toast.typed = true);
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
        let chat = Deleted {
            focused: self.gx_store.core.focus().focused_session.as_ref() == Some(&session),
            session,
            title,
            at: Instant::now(),
        };
        let remote = match self.deleted_chat_computer(&chat) {
            Ok(remote) => remote,
            Err(reason) => {
                self.search_shows_chat_again(&chat.session, cx);
                self.chat_not_deleted(&reason, cx);
                return;
            }
        };
        self.gx_store_untrack_untouched_draft(&chat.session);
        // Not Close's own choice, which leaves a coordinator's threads out: here they stay.
        let core = &self.gx_store.core;
        let focus = core.focus().focused_session.as_ref();
        let next = replacement_focus_excluding(core, &chat.session, focus, &[]);
        self.show_deleted_chat(&chat.session, false, cx);
        if let Some(next) = &next {
            self.gx_store_focus_after(next, cx);
        }
        cx.spawn(async move |this, cx| {
            let answer = call(remote.clone(), "/api/deleteSession", &chat.session).await;
            let error = match answer {
                Ok(answer) => {
                    let (session, until) = (chat.session.clone(), chat.at + UNDO_FOR);
                    let shown = this.update(cx, |this, cx| this.say_chat_deleted(chat, cx));
                    if shown.is_err() {
                        return;
                    }
                    // gxserver lets a chat go only once it knows that its Undo was offered, so a
                    // Delete that comes late, after it was taken back below, deletes nothing.
                    while Instant::now() < until {
                        let undo_until = &answer["undoUntil"];
                        match say_undo_shown(remote.clone(), &session, undo_until).await {
                            Err(error) if error.code.is_none() => {}
                            _ => return,
                        }
                        cx.background_executor().timer(SAY_AGAIN_AFTER).await;
                    }
                    // It never heard: the chat is back there.
                    let _ = this.update(cx, |this, cx| {
                        this.show_deleted_chat(&session, true, cx);
                        this.search_shows_chat_again(&session, cx);
                    });
                    return;
                }
                Err(error) => error,
            };
            // Without gxserver's own answer the chat may be deleted all the same, also after this
            // Undo, when the Delete is still on its way. It would be out of the list for a minute, so
            // the toast has an Undo too. That is harmless for a chat that isn't deleted.
            let undone = match error.code {
                Some(_) => Ok(Value::Null),
                None => call(remote, "/api/undoDeleteSession", &chat.session).await,
            };
            let _ = this.update(cx, |this, cx| {
                if undone.as_ref().is_err_and(is_gone) {
                    return;
                }
                // Who went on somewhere else meanwhile stays there.
                let mut chat = chat;
                let focused = &this.gx_store.core.focus().focused_session;
                chat.focused &= focused.is_none() || *focused == next;
                this.deleted_chat_is_back(&chat, cx);
                if error.code.is_some() {
                    this.chat_not_deleted(&error.message, cx);
                } else {
                    this.offer_undo_again(
                        chat,
                        ghostex_i18n::tr("Couldn't delete the chat").to_string(),
                        ghostex_i18n::tr("If it disappears, Undo brings it back.").to_string(),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// The computer the chat is on, or why it can't be asked.
    fn deleted_chat_computer(&self, chat: &Deleted) -> Result<Remote, String> {
        let Some(machine) = chat.session.machine.remote_id() else {
            return Ok(None);
        };
        self.gpui_remote_gxserver_request_target(machine)
            .map(Some)
            .ok_or_else(|| "That computer isn't connected.".to_string())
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

    fn chat_not_deleted(&mut self, reason: &str, cx: &mut gpui::Context<Self>) {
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
        let title = TOAST.with_borrow_mut(|toast| {
            toast.add(chat, Instant::now());
            match toast.chats.as_slice() {
                [one] if one.title.trim().is_empty() => ghostex_i18n::tr("Chat deleted").into(),
                [one] => ghostex_i18n::tr_args("Deleted “{title}”", &[("title", one.title.trim())]),
                chats => ghostex_i18n::tr_args(
                    "Deleted {count} chats",
                    &[("count", &chats.len().to_string())],
                ),
            }
        });
        self.show_undo_toast(GpuiAppToastLevel::Success, title, None, cx);
    }

    /// gxserver may still take an Undo of this chat: the toast has one until its time is over.
    fn offer_undo_again(
        &mut self,
        chat: Deleted,
        title: String,
        reason: String,
        cx: &mut gpui::Context<Self>,
    ) {
        if TOAST.with_borrow_mut(|toast| toast.offer_again(chat, Instant::now())) {
            self.show_undo_toast(GpuiAppToastLevel::Error, title, Some(reason), cx);
        } else {
            self.dispatch_gpui_sidebar_toast("error", &title, &reason, cx);
        }
    }

    fn show_undo_toast(
        &mut self,
        level: GpuiAppToastLevel,
        title: String,
        description: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let left = TOAST.with_borrow(|toast| {
            let until = toast.until.unwrap_or_else(Instant::now);
            until.saturating_duration_since(Instant::now())
        });
        // One Undo for all windows, so only the newest toast has it.
        self.remove_undo_toast_elsewhere(cx);
        let app = cx.weak_entity();
        let run: Rc<dyn Fn(&mut gpui::App)> = Rc::new(move |cx: &mut gpui::App| {
            let _ = app.update(cx, |app, cx| app.undo_deleted_chats(cx));
        });
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id: TOAST_ID.to_string(),
                level,
                title,
                description,
                copy_text: None,
                action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                    chat: gpui::WeakEntity::new_invalid(),
                    // gxserver removes the chat a while later, so the toast doesn't wait for the
                    // pointer.
                    command: json!({ "undoChatDelete": TOAST_ID }),
                    label: None,
                    clock: UndoClock::on_time(),
                    run: Some(run),
                }))),
                loading: false,
                persistent: false,
                duration_ms: left.as_millis() as u64,
                epoch: 0,
            },
            cx,
        );
    }

    fn remove_undo_toast_elsewhere(&mut self, cx: &mut gpui::Context<Self>) {
        #[cfg(not(ghostex_web))]
        for app in crate::app::workspace_windows::other_workspace_window_apps(cx.entity_id()) {
            app.update(cx, |app, cx| app.remove_gpui_app_toast(TOAST_ID, cx));
        }
        #[cfg(ghostex_web)]
        let _ = cx;
    }

    /// Undo on the toast, or Cmd+Z while it shows: every chat it names comes back.
    pub(crate) fn undo_deleted_chats(&mut self, cx: &mut gpui::Context<Self>) {
        let chats = TOAST.with_borrow_mut(Toast::take);
        self.remove_undo_toast_elsewhere(cx);
        self.remove_gpui_app_toast(TOAST_ID, cx);
        for chat in chats {
            self.undo_deleted_chat(chat, cx);
        }
    }

    fn undo_deleted_chat(&mut self, chat: Deleted, cx: &mut gpui::Context<Self>) {
        let remote = self.deleted_chat_computer(&chat);
        cx.spawn(async move |this, cx| {
            let answer = match remote {
                Ok(remote) => call(remote, "/api/undoDeleteSession", &chat.session)
                    .await
                    .map_err(|error| (is_gone(&error), error.message)),
                Err(reason) => Err((false, reason)),
            };
            let _ = this.update(cx, |this, cx| {
                let title = ghostex_i18n::tr("Couldn't bring the chat back");
                match answer {
                    Ok(_) => this.deleted_chat_is_back(&chat, cx),
                    Err((true, reason)) => this.dispatch_gpui_sidebar_toast(
                        "error",
                        title,
                        &ghostex_i18n::tr_sent(&reason),
                        cx,
                    ),
                    Err((false, reason)) => this.offer_undo_again(
                        chat,
                        title.to_string(),
                        ghostex_i18n::tr_sent(&reason).to_string(),
                        cx,
                    ),
                }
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

/// The removal has started or is done: gxserver has no way back any more.
fn is_gone(error: &GxRpcError) -> bool {
    error.code.as_deref() == Some("notFound")
}

async fn say_undo_shown(
    remote: Remote,
    session: &SessionKey,
    undo_until: &Value,
) -> Result<Value, GxRpcError> {
    let params = json!({
        "projectId": session.project_id,
        "sessionId": session.session_id,
        "undoShown": undo_until,
    });
    gx_rpc_with_timeout(remote, "/api/deleteSession", params, SAY_TIMEOUT).await
}

async fn call(remote: Remote, path: &str, session: &SessionKey) -> Result<Value, GxRpcError> {
    let params = json!({
        "projectId": session.project_id,
        "sessionId": session.session_id,
    });
    gx_rpc_with_timeout(remote, path, params, TIMEOUT).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, at: Instant) -> Deleted {
        Deleted {
            session: SessionKey::parse_sidebar_session_id(&format!("P1:{id}")).unwrap(),
            title: id.to_string(),
            focused: false,
            at,
        }
    }

    fn seconds(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    #[test]
    fn every_undo_on_the_toast_works_for_as_long_as_it_shows() {
        let start = Instant::now();
        let mut toast = Toast::default();
        for step in 0..20 {
            let now = start + seconds(step * 8);
            toast.add(chat(&step.to_string(), now), now);
            let until = toast.until.unwrap();
            assert!(until >= now + SHOWN);
            assert!(toast.chats.iter().all(|chat| until <= chat.at + UNDO_FOR));
        }
        // The ones deleted in the last 45 seconds.
        assert_eq!(toast.chats.len(), 6);
    }

    #[test]
    fn a_toast_that_is_over_hands_nothing_on() {
        let start = Instant::now();
        let mut toast = Toast::default();
        toast.add(chat("a", start), start);
        let later = start + seconds(11);
        toast.add(chat("b", later), later);
        assert_eq!(toast.chats.len(), 1);
    }

    #[test]
    fn an_undo_that_failed_can_be_pressed_until_its_time_is_over() {
        let start = Instant::now();
        let mut toast = Toast::default();
        toast.add(chat("a", start), start);
        let tried = toast.take().remove(0);
        assert!(!toast.is_live(start + seconds(1)));
        assert!(toast.offer_again(tried, start + seconds(12)));
        assert_eq!(toast.until, Some(start + UNDO_FOR));
        // Another delete joins it and doesn't cut that time short.
        toast.add(chat("b", start + seconds(20)), start + seconds(20));
        assert_eq!(toast.until, Some(start + UNDO_FOR));
        assert_eq!(toast.chats.len(), 2);

        let tried = toast.take().remove(0);
        assert!(!toast.offer_again(tried, start + UNDO_FOR));
    }
}
