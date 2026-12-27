//! The chats that left the strip while something in them was still on its way: a message that is
//! being sent, a picture that uploads, a draft that moves to another project. Their view does that
//! work, so it goes on out of sight and is let go once it is through. Opened again before that, the
//! session shows the same view.
//!
//! CDXC:Islands 2026-12-26 WHY: a click in the sidebar closes the chat it replaces, and the view used to go with it at once: a message sent with a big picture right before the click never reached the agent. Ghostex Classic's hidden views have the same rule (session_chat_warm_pool.rs).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use ghostex_gx_core::SessionKey;
use ghostex_islands_core::ContentId;
use gpui::{AsyncApp, Context, Entity, WeakEntity};

use super::chats::{IslandChat, content_id, shell_id, workspace_key};
use crate::app::model::TerminalSessionId;
use crate::app::native_chat::state::{NativeChatView, PendingDraftSend};
use crate::*;

const LOOK_EVERY: Duration = Duration::from_secs(1);
/// How long the session may be missing from its computer's list, as one made just now is.
const UNLISTED_GRACE: Duration = Duration::from_secs(30);

pub(super) struct Finishing {
    chat: IslandChat,
    session: SessionKey,
    since: Instant,
}

/// Where Flow keeps them.
#[derive(Default)]
pub(crate) struct FinishingChats {
    chats: HashMap<ContentId, Finishing>,
    watched: bool,
}

impl FinishingChats {
    pub(super) fn get(&self, id: ContentId) -> Option<&IslandChat> {
        self.chats.get(&id).map(|finishing| &finishing.chat)
    }

    pub(super) fn session(&self, id: ContentId) -> Option<&SessionKey> {
        self.chats.get(&id).map(|finishing| &finishing.session)
    }

    pub(super) fn id_of(&self, session: &SessionKey) -> Option<ContentId> {
        let mut chats = self.chats.iter();
        chats.find_map(|(id, finishing)| (finishing.session == *session).then_some(*id))
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (ContentId, &IslandChat)> {
        let chats = self.chats.iter();
        chats.map(|(id, finishing)| (*id, &finishing.chat))
    }

    /// The session is open again, so its chat is one of the strip's.
    pub(super) fn take(&mut self, id: ContentId) -> Option<IslandChat> {
        self.chats.remove(&id).map(|finishing| finishing.chat)
    }
}

impl GhostexGpuiApp {
    /// A chat left the strip, or shows its terminal now. `session` is `None` when it no longer
    /// exists, and then nothing in it has anywhere to go.
    pub(super) fn island_chat_left(
        &mut self,
        id: ContentId,
        mut chat: IslandChat,
        session: Option<SessionKey>,
        cx: &mut Context<Self>,
    ) {
        chat.show(false, cx);
        let Some(session) = session.filter(|_| chat.view().read(cx).has_work_on_its_way()) else {
            return;
        };
        let since = Instant::now();
        let finishing = Finishing {
            chat,
            session,
            since,
        };
        self.islands.finishing.chats.insert(id, finishing);
        self.watch_finishing_chats(cx);
    }

    fn watch_finishing_chats(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.islands.finishing.watched, true) {
            return;
        }
        cx.spawn(async move |app, cx| {
            loop {
                cx.background_executor().timer(LOOK_EVERY).await;
                Self::send_what_finishing_chats_hold(&app, cx);
                let more = app.update(cx, |app, cx| app.let_go_of_finished_chats(cx));
                if !more.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// A message that waits for its files goes from the paint, and nothing paints these.
    fn send_what_finishing_chats_hold(app: &WeakEntity<Self>, cx: &mut AsyncApp) {
        let views = app.update(cx, |app, cx| {
            let chats = app.islands.finishing.iter();
            let chats = chats.map(|(_, chat)| (chat.view().clone(), chat.view().read(cx)));
            let windows = chats.map(|(view, chat)| (view, chat.main_window));
            windows.collect::<Vec<_>>()
        });
        for (view, window) in views.unwrap_or_default() {
            Self::update_in_chat_window(app, window, cx, move |_, window, cx| {
                view.update(cx, |view, cx| view.release_held_send(window, cx));
            });
        }
    }

    fn let_go_of_finished_chats(&mut self, cx: &mut Context<Self>) -> bool {
        for (_, chat) in self.islands.finishing.iter() {
            let view = chat.view().clone();
            view.update(cx, |view, _| view.note_sends_taken_while_paused());
        }
        let store = self.gx_store.core.presentation();
        self.islands.finishing.chats.retain(|_, finishing| {
            let view = finishing.chat.view().read(cx);
            let session = &finishing.session;
            // A computer that is not connected says nothing about its sessions.
            let ended = store.loaded_live(&session.machine).is_some()
                && store.session(session).is_none()
                && !view.pending_target_move_in_flight
                && finishing.since.elapsed() > UNLISTED_GRACE;
            view.has_work_on_its_way() && !ended
        });
        let more = !self.islands.finishing.chats.is_empty();
        self.islands.finishing.watched = more;
        more
    }

    /// Whether the chat left the strip and still finishes something.
    pub(crate) fn island_is_finishing(&self, shell: TerminalSessionId) -> bool {
        content_id(shell).is_some_and(|id| {
            self.islands.finishing.get(id).is_some() && self.islands.contents.key(id).is_none()
        })
    }

    /// Opens a session under the id it had when it left, so it gets its view back.
    pub(super) fn take_back_finishing(&mut self, session: &SessionKey) {
        if let Some(id) = self.islands.finishing.id_of(session) {
            let listed = self.gx_store.core.presentation().session(session);
            let listed = listed.is_some();
            let contents = &mut self.islands.contents;
            contents.is_again(id, session.clone(), listed);
        }
    }

    /// `islands_follow_moved_draft` for a draft that is out of sight: it goes on as the session it
    /// became, and what the user looks at now stays.
    pub(super) fn finishing_draft_moved(
        &mut self,
        id: ContentId,
        view: Entity<NativeChatView>,
        send: PendingDraftSend,
        session: SessionKey,
        cx: &mut Context<Self>,
    ) {
        let config = self.island_chat_config(&session, shell_id(id), cx);
        view.update(cx, |view, cx| {
            view.rebind_moved_session(config, Some(send.submission), cx);
            view.set_document_paused(true, cx);
        });
        if let Some(finishing) = self.islands.finishing.chats.get_mut(&id) {
            finishing.chat.goes_on_as(workspace_key(&session));
            finishing.session = session;
            finishing.since = Instant::now();
        }
        self.refresh_session_chat_runtime_endpoints(false, cx);
    }
}
