//! The chats that left the strip and are kept out of sight. While something in one is still on its
//! way (a message that is being sent, a picture that uploads, a draft that moves to another project)
//! its view does that work. The last few others wait for the click that comes back to them. Opened
//! again before it is let go, the session shows the same view.
//!
//! CDXC:Islands 2026-12-26 WHY: a click in the sidebar closes the chat it replaces, and the view used to go with it at once: a message sent with a big picture right before the click never reached the agent. Ghostex Classic's hidden views have the same rule (session_chat_warm_pool.rs).
//!
//! CDXC:Islands 2026-12-27 DECISION:
//! User: "when im in flow mode and i click between sessions to switch then it's like shifting the session transcript down a bit then up every time / pls fix". Every click made a new view, which came up empty, then at the end of the chat, and then moved as its box filled up. So a chat that a click replaces is kept as Classic keeps its hidden ones, with the same limits, and comes back as it was left.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use ghostex_gx_core::SessionKey;
use ghostex_islands_core::ContentId;
use gpui::{App, AsyncApp, Context, Entity, WeakEntity};

use super::chats::{IslandChat, content_id, shell_id, workspace_key};
use crate::app::model::TerminalSessionId;
use crate::app::native_chat::state::{NativeChatView, PendingDraftSend};
use crate::app::session_chat_prewarm::NATIVE_CHAT_WARM_VIEWS_TOTAL;
use crate::app::session_chat_warm_pool::{NATIVE_CHAT_PAUSE_AFTER_HIDDEN, hidden_chat_stays_for};
use crate::*;

const LOOK_EVERY: Duration = Duration::from_secs(1);
/// How long the session may be missing from its computer's list, as one made just now is.
const UNLISTED_GRACE: Duration = Duration::from_secs(30);

pub(super) struct Finishing {
    chat: IslandChat,
    session: SessionKey,
    since: Instant,
}

impl Finishing {
    fn has_work(&self, cx: &App) -> bool {
        self.chat.view().read(cx).has_work_on_its_way()
    }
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

    /// These show their terminal now, so nothing may take a chat of theirs for the open one.
    pub(super) fn forget_idle(&mut self, terminals: &BTreeSet<ContentId>, cx: &App) {
        self.chats
            .retain(|id, chat| !terminals.contains(id) || chat.has_work(cx));
    }

    /// The session is open again, so its chat is one of the strip's.
    pub(super) fn take(&mut self, id: ContentId) -> Option<IslandChat> {
        self.chats.remove(&id).map(|finishing| finishing.chat)
    }
}

impl GhostexGpuiApp {
    /// A chat left the strip, or shows its terminal now (`forget_idle`). `session` is `None` when it
    /// no longer exists, and then nothing in it has anywhere to go.
    pub(super) fn island_chat_left(
        &mut self,
        id: ContentId,
        mut chat: IslandChat,
        session: Option<SessionKey>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = session else {
            chat.show(false, cx);
            return;
        };
        // Paused at once, a chat that writes came back with its old text and jumped to what it had missed.
        chat.leave(cx);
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
            let chats = app.islands.finishing.chats.values();
            let chats = chats.filter(|chat| chat.has_work(cx));
            let chats = chats.map(|chat| (chat.chat.view(), chat.chat.view().read(cx)));
            let windows = chats.map(|(view, chat)| (view.clone(), chat.main_window));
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
        let chats = &mut self.islands.finishing.chats;
        let mut idle: Vec<_> = chats
            .iter()
            .filter(|(_, chat)| !chat.has_work(cx))
            .map(|(id, chat)| (std::cmp::Reverse(chat.since), *id))
            .collect();
        idle.sort_by_key(|(since, _)| *since);
        let last: BTreeSet<_> = idle
            .into_iter()
            .take(NATIVE_CHAT_WARM_VIEWS_TOTAL)
            .map(|(_, id)| id)
            .collect();
        chats.retain(|id, finishing| {
            let view = finishing.chat.view().read(cx);
            let session = &finishing.session;
            // A computer that is not connected says nothing about its sessions.
            let ended = store.loaded_live(&session.machine).is_some()
                && store.session(session).is_none()
                && !view.pending_target_move_in_flight
                && finishing.since.elapsed() > UNLISTED_GRACE;
            let waits =
                last.contains(id) && finishing.since.elapsed() < hidden_chat_stays_for(view);
            !ended && (view.has_work_on_its_way() || waits)
        });
        for finishing in chats.values() {
            if finishing.since.elapsed() < NATIVE_CHAT_PAUSE_AFTER_HIDDEN {
                continue;
            }
            finishing.chat.view().update(cx, |view, cx| {
                if !view.document_paused {
                    view.set_document_paused(true, cx);
                }
                if !view.text_view_cache_empty() {
                    view.trim_caches_for_pause(cx);
                }
            });
        }
        let more = !self.islands.finishing.chats.is_empty();
        self.islands.finishing.watched = more;
        more
    }

    /// Whether the chat left the strip and is kept out of sight.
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
