//! Catch up through every project: the ▶ on the sidebar's Inbox row and Catch up on the Inbox page
//! open the first chat with something waiting and start its Catch up. When that run is through, its
//! card names what comes next and Go on opens it here (gx-chat-core `inbox_catch_up/tour.rs`). Once
//! nothing is left the Inbox shows again. Closing Catch up ends it where the reader is.
//! SEE-ALSO: apps/mobile/app/src/inbox/tour.ts (the phone's).

use ghostex_gx_core::{InboxStop, SessionKey};
use gpui::{Context, WeakEntity};
use serde_json::{Value, json};
use web_time::{Duration, Instant};

use crate::GhostexGpuiApp;
use crate::app::native_chat::state::NativeChatView;

/// How long a chat has to come on screen before Catch up gives up on it.
const OPENS_WITHIN: Duration = Duration::from_secs(12);

pub(crate) struct InboxTour {
    /// The chats already opened: what was kept for later there does not bring one back.
    done: Vec<SessionKey>,
    on: InboxStop,
    opened: Instant,
    /// The chat running it, once it is on screen.
    view: Option<WeakEntity<NativeChatView>>,
    /// What its run was last told comes next.
    next: Value,
}

impl GhostexGpuiApp {
    pub(crate) fn start_inbox_tour(&mut self, cx: &mut Context<Self>) {
        self.inbox_tour = None;
        if self.gx_store.inbox.list().stops().is_empty() {
            self.dispatch_gpui_app_modal_toast("info", "You're all caught up", "", cx);
            return;
        }
        self.go_on_inbox_tour(cx);
    }

    /// Opens the next chat, or the Inbox when none is left.
    pub(crate) fn go_on_inbox_tour(&mut self, cx: &mut Context<Self>) {
        let mut done = self
            .inbox_tour
            .take()
            .map(|tour| tour.done)
            .unwrap_or_default();
        let stops = self.gx_store.inbox.list().stops();
        let Some(on) = stops.into_iter().find(|stop| !done.contains(&stop.session)) else {
            self.show_inbox_page(cx);
            return;
        };
        done.push(on.session.clone());
        let session = on.session.clone();
        self.inbox_tour = Some(InboxTour {
            done,
            on,
            opened: Instant::now(),
            view: None,
            next: Value::Null,
        });
        self.open_inbox_chat(&session, None, cx);
        self.flush_inbox_tour(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENS_WITHIN).await;
            let _ = this.update(cx, |app, cx| {
                let stuck = app
                    .inbox_tour
                    .as_ref()
                    .is_some_and(|tour| tour.view.is_none() && tour.on.session == session);
                if stuck {
                    let title = format!("{} did not open", app.inbox_tour_name());
                    app.inbox_tour = None;
                    app.dispatch_gpui_app_modal_toast(
                        "info",
                        &title,
                        "Catch up stopped there.",
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    fn inbox_tour_name(&self) -> String {
        let Some(tour) = &self.inbox_tour else {
            return String::new();
        };
        if tour.on.chat.is_empty() {
            tour.on.project.clone()
        } else {
            tour.on.chat.clone()
        }
    }

    /// Starts the run once the chat it is in is on screen (the chats' reconcile asks again).
    pub(crate) fn flush_inbox_tour(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self
            .inbox_tour
            .as_ref()
            .filter(|tour| tour.view.is_none())
            .map(|tour| tour.on.session.clone())
        else {
            return;
        };
        let Some(view) = self.inbox_tour_chat(&session, cx) else {
            return;
        };
        let next = self.inbox_tour_next();
        if let Some(tour) = &mut self.inbox_tour {
            tour.view = Some(view.downgrade());
            tour.next = next.clone();
        }
        view.update(cx, |view, cx| {
            view.start_catch_up_stop(json!({ "next": next }), cx)
        });
    }

    fn inbox_tour_next(&self) -> Value {
        let Some(tour) = &self.inbox_tour else {
            return Value::Null;
        };
        self.gx_store
            .inbox
            .list()
            .stops()
            .iter()
            .find(|stop| !tour.done.contains(&stop.session))
            .map_or(Value::Null, |stop| stop.next_value(&tour.on))
    }

    /// The lists changed: the open run's last card names what comes next now.
    pub(crate) fn sync_inbox_tour(&mut self, cx: &mut Context<Self>) {
        let next = self.inbox_tour_next();
        let Some(tour) = &mut self.inbox_tour else {
            return;
        };
        let Some(view) = tour.view.as_ref().and_then(WeakEntity::upgrade) else {
            return;
        };
        if tour.next == next {
            return;
        }
        tour.next = next.clone();
        // The lists can be joined while this chat is being updated.
        cx.defer(move |cx| {
            view.update(cx, |view, cx| {
                view.invoke(
                    json!({ "type": "inboxCatchUp", "op": "tour", "tour": { "next": next } }),
                    cx,
                );
            });
        });
    }

    /// The chat of `session` while it is on screen, brought out of Terminal view when it is there.
    #[cfg(not(ghostex_web))]
    fn inbox_tour_chat(
        &mut self,
        session: &SessionKey,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Entity<NativeChatView>> {
        let id = session.to_sidebar_session_id();
        if let Some(view) = self.visible_native_chat(&id) {
            return Some(view);
        }
        if self.switch_active_terminal_to_chat_for_search(&id, cx) {
            self.reconcile_agents_pane_surfaces(cx);
        }
        None
    }
}

impl NativeChatView {
    /// Starts this chat's Catch up as one stop of several, once its Inbox has come in.
    pub(crate) fn start_catch_up_stop(&mut self, tour: Value, cx: &mut Context<Self>) {
        self.board.pending_catch_up_stop = Some((Instant::now(), tour));
        self.flush_catch_up_stop(cx);
        // An Inbox that turns out empty never comes in: the core then goes on to the next chat.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENS_WITHIN).await;
            let _ = this.update(cx, |this, cx| this.flush_catch_up_stop(cx));
        })
        .detach();
    }

    pub(crate) fn flush_catch_up_stop(&mut self, cx: &mut Context<Self>) {
        let Some((at, tour)) = self.board.pending_catch_up_stop.clone() else {
            return;
        };
        if !self.snapshot["workDock"]["catchUpButton"].is_object() && at.elapsed() < OPENS_WITHIN {
            return;
        }
        self.board.pending_catch_up_stop = None;
        // This can run while a document is taken in.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| {
                // Catch up's keys reach the chat that has the keyboard; the Inbox had it until now.
                this.focus_requested = true;
                this.invoke(
                    json!({ "type": "inboxCatchUp", "op": "start", "tour": tour }),
                    cx,
                );
            });
        })
        .detach();
    }
}
