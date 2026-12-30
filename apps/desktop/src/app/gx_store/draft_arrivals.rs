//! Opens Drafts when a new session lands there, and scrolls to it once it is the open session
//! (CDXC:Drafts 2026-11-02 in packages/gx-core/src/sidebar_view/draft_arrivals.rs). Both sidebars:
//! the Project sidebar's Drafts heading of the row's project, and the Unified sidebar's Drafts
//! shelf. The web build compiles this file too. A new session that is not a draft (a terminal, a
//! fork) is put on screen once it is the open session, in the Project sidebar (CDXC:Sidebar
//! 2026-11-14 in the same gx-core file).

use ghostex_gx_core::{
    DraftArrivals, DraftRow, Event, Intent, LOCAL_MACHINE_ID, MachineId, SessionKey,
    open_draft_headings, project_draft_rows, project_session_rows, reveal_plan,
};
use serde_json::{Value, json};

use super::host::now_ms;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::model::NativeSidebarRevealRequest;
use crate::app::remote_conn::sidebar_rpc::GpuiRemoteSidebarRpcMode;

/// The Unified sidebar's Drafts shelf, by the key its open or folded state is kept under
/// (`native_sidebar/unified/shelves.rs`).
const UNIFIED_DRAFTS_SHELF_KEY: &str = "Drafts";

/// A draft created by the user's new-session action that has not been typed in or modified yet.
/// When the user opens something else while it is still untouched, it is removed automatically.
#[derive(Clone, Debug)]
struct TrackedUntouchedDraft {
    session: SessionKey,
    /// Whatever session was selected before this draft opened, so a transient focus state before
    /// the brand-new draft arrives does not discard it prematurely.
    opened_from: Option<SessionKey>,
    /// True once this draft has become the selected session at least once, or in Flow a pane.
    has_been_focused: bool,
    /// The ids gxserver knew this window by before each quit since it made the chat; none for a
    /// chat of this run. One that came back was unused at the last quit and is one of Flow's panes
    /// again. What happened to it since has to be asked (`gx_store_draft_is_still_unused`).
    held_before_as: Vec<String>,
}

/// One tracker per sidebar: each reads its own list, and the one not drawn is reset so switching
/// to it records its drafts before anything counts as new.
#[derive(Default)]
pub(crate) struct DraftArrivalsHost {
    project: DraftArrivals,
    unified: DraftArrivals,
    /// Every row of the Project sidebar, whatever its heading: the new one that becomes the open
    /// session is revealed.
    project_created: DraftArrivals,
    /// Blank drafts opened by the user that are auto-removed on leave if still untouched.
    untouched_drafts: Vec<TrackedUntouchedDraft>,
    /// The last open session the list has drawn, or that was revealed from outside it
    /// (`created_outside_list`), so a new one is fetched once and a later Space pick is left alone.
    shown_open: Option<String>,
}

/// Whether `row` in the presentation store still looks like an untouched draft (no text, no pin,
/// park, favorite, tag, note, queue, stash, question, delayed or waiting send, Close After Done,
/// coordinator, or user/generated rename).
pub(super) fn presentation_draft_is_untouched(
    row: &ghostex_gx_protocol::PresentationSession,
) -> bool {
    row.is_draft
        && !row.has_composer_draft
        && !row.is_pinned
        && !row.is_parked
        && !row.is_favorite
        && !row.close_after_done
        && row.session_tag.is_none()
        && row.session_note.is_none()
        && row.delayed_send_deadline_at.is_none()
        && row.send_when_all_project_sessions_stop_active != Some(true)
        && row.send_when_agent_stops_active != Some(true)
        && row.send_when_specific_agent_finishes.is_none()
        && row.coordinator_role.is_none()
        && row.queued_prompt_count.unwrap_or(0) == 0
        && row.stashed_prompt_count.unwrap_or(0) == 0
        && row.pending_question_count == 0
        && !matches!(
            row.title_source,
            Some(
                ghostex_gx_protocol::TitleSource::User
                    | ghostex_gx_protocol::TitleSource::Generated
            )
        )
}

impl GhostexGpuiApp {
    /// It is snoozed, or nothing was written in it yet.
    pub(crate) fn gx_store_chat_is_set_aside(&self, session: &SessionKey) -> bool {
        let row = self.gx_store.core.presentation().session(session);
        let wakes = row.and_then(|row| {
            chrono::DateTime::parse_from_rfc3339(row.snoozed_until.as_deref()?).ok()
        });
        wakes.is_some_and(|at| at > chrono::Utc::now())
            || self.gx_store_chat_is_unused(session) == Some(true)
    }

    /// Nothing was written in it yet. `None` when it is not there (any more).
    pub(crate) fn gx_store_chat_is_unused(&self, session: &SessionKey) -> Option<bool> {
        let row = self.gx_store.core.presentation().session(session)?;
        Some(presentation_draft_is_untouched(row.as_ref()))
    }

    /// Records a newly created blank chat draft so opening something else removes it if it is
    /// still untouched (no text typed, nothing changed).
    pub(crate) fn gx_store_track_untouched_draft(&mut self, session: SessionKey) {
        let opened_from = self.gx_store_current_selected_session();
        let has_been_focused = opened_from.as_ref() == Some(&session);
        let list = &mut self.gx_store.draft_arrivals.untouched_drafts;
        list.retain(|entry| entry.session != session);
        list.push(TrackedUntouchedDraft {
            session,
            opened_from,
            has_been_focused,
            held_before_as: Vec::new(),
        });
    }

    /// `session` was still unused when Ghostex quit and is a pane of Flow again.
    ///
    /// CDXC:Drafts 2026-12-29 WHY:
    /// The list is only in memory, so after a restart no empty new chat closed any more and they piled up under Drafts. One that merely looks empty is no proof: an agent, a coordinator or the command line may have made it and it waits for its task, and a changed model or worktree shows nowhere. So the window's saved layout names those that were on this list and unused at the quit, and a crash names none.
    #[cfg(not(ghostex_web))]
    pub(crate) fn gx_store_unused_draft_came_back(
        &mut self,
        session: SessionKey,
        held_before_as: Vec<String>,
    ) {
        let list = &mut self.gx_store.draft_arrivals.untouched_drafts;
        if list.iter().all(|entry| entry.session != session) {
            list.push(TrackedUntouchedDraft {
                session,
                opened_from: None,
                has_been_focused: false,
                held_before_as,
            });
        }
    }

    /// The new chats of the user's that are surely unused now, for the next start, each with the
    /// ids gxserver knew this window by. One that came back and can't be judged, because its project
    /// was not opened since, goes along: it was unused then, and is asked again before it closes.
    #[cfg(not(ghostex_web))]
    pub(crate) fn gx_store_unused_drafts(&self, cx: &gpui::App) -> Vec<(SessionKey, Vec<String>)> {
        let Some(held_as) = &self.gx_store.shown_sessions.holder_id else {
            return Vec::new();
        };
        let tracked = self.gx_store.draft_arrivals.untouched_drafts.iter();
        let unused = tracked.filter(|entry| {
            self.gx_store_draft_is_still_unused(&entry.session, cx)
                .unwrap_or(!entry.held_before_as.is_empty())
        });
        unused
            .map(|entry| {
                let mut ids = entry.held_before_as.clone();
                ids.push(held_as.clone());
                (entry.session.clone(), ids)
            })
            .collect()
    }

    /// Whether nothing is in this new chat, by its message box and by its computer; `None` while
    /// one of them has not said and the other knows of nothing. This window is asked first: a model
    /// picked here while the computer is away is known nowhere else, and so is text that looks like
    /// a key, which never leaves the computer it was typed on. The computer's rows from the last
    /// run say nothing: text may have come from the phone since. An older gxserver closes without a
    /// look of its own, so there it stays.
    #[cfg(not(ghostex_web))]
    fn gx_store_draft_is_still_unused(&self, session: &SessionKey, cx: &gpui::App) -> Option<bool> {
        if self.island_text_waits_for_box(session) {
            return Some(false);
        }
        let machine_id = match &session.machine {
            MachineId::Local => LOCAL_MACHINE_ID,
            MachineId::Remote(id) => id.as_str(),
        };
        let (mut shown, mut loaded) = (false, true);
        let views = self.native_chat_views.values();
        for view in views.chain(self.island_chat_views()) {
            let chat = view.read(cx);
            if chat.config.machine_id != machine_id
                || chat.config.project_id != session.project_id
                || chat.config.session_id != session.session_id
            {
                continue;
            }
            if !chat.is_unused_draft(cx) {
                return Some(false);
            }
            shown = true;
            loaded &= chat.composer_ready;
        }
        let store = self.gx_store.core.presentation();
        let computer = store.loaded_live(&session.machine)?;
        let row = computer.server_session(&session.project_id, &session.session_id)?;
        let capabilities = computer.capabilities.as_ref();
        if !capabilities.is_some_and(|can| can.unused_drafts)
            || !presentation_draft_is_untouched(row)
        {
            return Some(false);
        }
        (shown && loaded).then_some(true)
    }

    /// Stops tracking `session` as an untouched draft (e.g. when the user explicitly closes it),
    /// so focus moving to the replacement session does not double-close or unhide the closing row.
    pub(crate) fn gx_store_untrack_untouched_draft(&mut self, session: &SessionKey) {
        self.gx_store
            .draft_arrivals
            .untouched_drafts
            .retain(|entry| &entry.session != session);
    }

    /// Whether `session` is currently tracked as an untouched draft.
    #[cfg_attr(not(ghostex_web), allow(dead_code))]
    pub(crate) fn gx_store_is_tracked_untouched_draft(&self, session: &SessionKey) -> bool {
        self.gx_store
            .draft_arrivals
            .untouched_drafts
            .iter()
            .any(|entry| &entry.session == session)
    }

    /// The session the user currently has open, including a newly created session whose row has
    /// not yet arrived in the store. `None` while Quick Automations is open.
    fn gx_store_current_selected_session(&self) -> Option<SessionKey> {
        #[cfg(not(ghostex_web))]
        {
            let focus = self.gx_store.core.focus();
            if self
                .gx_store
                .focus_publish
                .quick_automations_open(focus.local_stamp)
            {
                return None;
            }
            match self.gx_store.focus_publish.unplaced_for(focus.local_stamp) {
                Some(held) => Some(held.session.clone()),
                None => focus.focused_session.clone(),
            }
        }
        #[cfg(ghostex_web)]
        {
            self.open_session
                .clone()
                .or_else(|| self.gx_store.core.focus().focused_session.clone())
        }
    }

    /// Whether `session` is still displayed in any visible pane (e.g. side-by-side split).
    ///
    /// CDXC:Drafts 2026-12-29 DECISION:
    /// User: "if I open a new chat, it closes right away when I click away from it. Don't do this, please, in Flow, because it breaks. It shouldn't do that because it's already showing in Flow, so we shouldn't close it automatically. We should only close automatically if we navigate away from it and it's completely empty, like we agreed before. If it's showing in Flow as one of the panes, we shouldn't close the draft chat." So in Flow every pane of the project in view shows, wherever the focus is and also while the strip is scrolled past it or the Inbox or a page covers it, and so does a chat popped out into a window of its own. Navigating away is going to another project, putting another chat in the pane, or closing the pane.
    fn gx_store_draft_is_visible(&self, session: &SessionKey, cx: &gpui::Context<Self>) -> bool {
        #[cfg(not(ghostex_web))]
        {
            if self.islands_on() {
                return self.islands_show_draft(session, cx);
            }
            // A popup from Flow stays while the window shows Classic.
            self.popped_out_shell_session(session).is_some()
                || self
                    .gx_store
                    .core
                    .focus()
                    .visible_sessions
                    .contains(session)
        }
        #[cfg(ghostex_web)]
        {
            let _ = cx;
            self.open_session.as_ref() == Some(session)
        }
    }

    /// Checks the open `NativeChatView` for `session` (when mounted) to see whether the user has
    /// typed text, attached anything, sent/queued a message, or changed any setup option. What was
    /// typed before it had a message box counts too.
    pub(crate) fn gx_store_draft_chat_view_untouched(
        &self,
        session: &SessionKey,
        cx: &gpui::Context<Self>,
    ) -> bool {
        #[cfg(not(ghostex_web))]
        {
            if self.island_text_waits_for_box(session) {
                return false;
            }
            let machine_id = match &session.machine {
                MachineId::Local => LOCAL_MACHINE_ID,
                MachineId::Remote(id) => id.as_str(),
            };
            let views = self.native_chat_views.values();
            views.chain(self.island_chat_views()).all(|view| {
                let chat = view.read(cx);
                if chat.config.machine_id == machine_id
                    && chat.config.project_id == session.project_id
                    && chat.config.session_id == session.session_id
                {
                    chat.is_unused_draft(cx)
                } else {
                    true
                }
            })
        }
        #[cfg(ghostex_web)]
        {
            self.native_chats
                .get(session)
                .is_none_or(|(_, view)| view.read(cx).is_unused_draft(cx))
        }
    }

    /// Closes an untouched draft's tab/chat view quietly without disturbing the newly opened
    /// session's focus.
    fn gx_store_close_untouched_draft_surface(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        {
            let machine_id = match &session.machine {
                MachineId::Local => LOCAL_MACHINE_ID,
                MachineId::Remote(id) => id.as_str(),
            };
            let shell_ids: Vec<crate::TerminalSessionId> = self
                .native_chat_views
                .iter()
                .filter_map(|(id, view)| {
                    let chat = view.read(cx);
                    (chat.config.machine_id == machine_id
                        && chat.config.project_id == session.project_id
                        && chat.config.session_id == session.session_id)
                        .then_some(*id)
                })
                .collect();
            match &session.machine {
                MachineId::Local => {
                    let local_key = crate::app::model::GpuiLocalWorkspaceSessionKey {
                        project_id: session.project_id.clone(),
                        session_id: session.session_id.clone(),
                    };
                    self.local_workspace_session_mappings.remove(&local_key);
                }
                MachineId::Remote(remote_machine_id) => {
                    let remote_key = crate::GpuiRemoteAttachSessionKey {
                        remote_machine_id: remote_machine_id.clone(),
                        project_id: session.project_id.clone(),
                        session_id: session.session_id.clone(),
                    };
                    self.remote_attach_sessions.remove(&remote_key);
                }
            }
            let mut closed_any = false;
            for shell_id in shell_ids {
                self.agents_chat_mode_sessions.remove(&shell_id);
                self.remove_agents_chat_surface_for_session(shell_id, cx);
                if let Some(pane_id) = self.agents_workspace.pane_id_for_session(shell_id)
                    && self.agents_workspace.can_close_tab(pane_id, shell_id)
                {
                    self.agents_workspace.close_tab(pane_id, shell_id);
                    closed_any = true;
                }
            }
            if closed_any {
                self.persist_shell_layout_state();
            }
        }
        #[cfg(ghostex_web)]
        {
            let _ = cx;
            self.native_chats.remove(session);
            self.chat_presentations.remove(session);
        }
    }

    /// Runs whenever focus moves to another session (or Quick Automations), and in Flow when a pane
    /// goes: any tracked draft that is no longer focused or visible is checked, kept if the user
    /// typed or changed anything, and quietly removed otherwise.
    pub(crate) fn gx_store_prune_untouched_drafts(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.draft_arrivals.untouched_drafts.is_empty() {
            return;
        }
        let selected = self.gx_store_current_selected_session();
        let tracked = std::mem::take(&mut self.gx_store.draft_arrivals.untouched_drafts);
        let mut keep = Vec::with_capacity(tracked.len());
        let mut to_remove = Vec::new();
        for mut entry in tracked {
            if selected.as_ref() == Some(&entry.session) {
                entry.has_been_focused = true;
                keep.push(entry);
                continue;
            }
            // A draft already hidden by an explicit close is on its way out; never fire a second
            // `/api/draftWorktree` close that could race `/api/killSession` and unhide the row.
            if self
                .gx_store
                .core
                .presentation()
                .machine(&entry.session.machine)
                .is_some_and(|machine| {
                    machine.is_session_hidden(&entry.session.project_id, &entry.session.session_id)
                })
            {
                continue;
            }
            if self.gx_store_draft_is_visible(&entry.session, cx) {
                #[cfg(not(ghostex_web))]
                {
                    entry.has_been_focused |= self.islands_on();
                }
                keep.push(entry);
                continue;
            }
            #[cfg(not(ghostex_web))]
            {
                if !entry.held_before_as.is_empty() {
                    // Not left before it was there, and not judged before it is known.
                    let unused = match entry.has_been_focused {
                        true => self.gx_store_draft_is_still_unused(&entry.session, cx),
                        false => None,
                    };
                    match unused {
                        Some(true) => to_remove.push(entry),
                        Some(false) => {}
                        None => keep.push(entry),
                    }
                    continue;
                }
            }
            // Wait until either the draft has been focused at least once, or the user moved to a
            // third session different from the one they started from. In Flow the user may have
            // started from a page, which is no session.
            #[cfg(not(ghostex_web))]
            let from_page = self.islands_on();
            #[cfg(ghostex_web)]
            let from_page = false;
            if !entry.has_been_focused
                && selected == entry.opened_from
                && (selected.is_some() || from_page)
            {
                keep.push(entry);
                continue;
            }
            let row_untouched = self
                .gx_store
                .core
                .presentation()
                .session(&entry.session)
                .as_deref()
                .is_none_or(presentation_draft_is_untouched);
            let view_untouched = self.gx_store_draft_chat_view_untouched(&entry.session, cx);
            if row_untouched && view_untouched {
                to_remove.push(entry);
            }
            // Touched drafts are dropped from `untouched_drafts` and kept forever.
        }
        self.gx_store.draft_arrivals.untouched_drafts = keep;
        if to_remove.is_empty() {
            return;
        }
        let now = now_ms();
        let mut sidebar_changed = false;
        for entry in to_remove {
            let TrackedUntouchedDraft {
                session,
                held_before_as,
                ..
            } = entry;
            self.gx_store_close_untouched_draft_surface(&session, cx);
            let output = self.gx_store.core.handle(
                Event::Intent(Intent::HideSession {
                    session: session.clone(),
                }),
                now,
            );
            if !output.changes.is_empty() {
                sidebar_changed = true;
                self.gx_store.sidebar_list.note_changes(&output.changes);
            }
            self.gx_store_close_untouched_draft_on_server(session, held_before_as, cx);
        }
        if sidebar_changed {
            self.gx_store_sidebar_state_changed(cx);
        }
    }

    /// Quietly closes an untouched draft on gxserver via `/api/draftWorktree { finish, moved }`,
    /// which only closes a session that is still a draft on the server. If the server declines or
    /// the call fails, the row is unhidden again.
    fn gx_store_close_untouched_draft_on_server(
        &mut self,
        session: SessionKey,
        held_before_as: Vec<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        let held_as = self.gx_store.shown_sessions.holder_id.clone();
        #[cfg(ghostex_web)]
        let held_as = self.shown_sessions.holder_id.clone();
        let came_back = !held_before_as.is_empty();
        // What this window read over a computer's link, that computer knows by this computer's id.
        // So it can't tell a second window here, and after a restart that id counts as another's.
        let store = self.gx_store.core.presentation();
        let here = store
            .machine(&MachineId::Local)
            .and_then(|machine| machine.loaded())
            .map(|loaded| loaded.server_id.clone())
            .filter(|id| !came_back && !id.is_empty());
        let shown_by: Vec<String> = held_before_as
            .into_iter()
            .chain(held_as)
            .chain(here)
            .collect();
        let params = json!({
            "projectId": session.project_id,
            "sessionId": session.session_id,
            "finish": true,
            "moved": true,
            // gxserver looks once more: anyone but this client may have opened the chat, and what
            // is typed there may never come here.
            "unused": true,
            "cameBack": came_back,
            "shownBy": shown_by,
        });
        let unhide = |this: &mut Self, session: SessionKey, cx: &mut gpui::Context<Self>| {
            let still_live = this
                .gx_store
                .core
                .presentation()
                .machine(&session.machine)
                .and_then(|machine| machine.loaded())
                .and_then(|loaded| loaded.server_session(&session.project_id, &session.session_id))
                .is_some_and(|row| {
                    row.lifecycle_state != ghostex_gx_core::protocol::LifecycleState::Stopped
                });
            if !still_live {
                return;
            }
            let output = this
                .gx_store
                .core
                .handle(Event::Intent(Intent::UnhideSession { session }), now_ms());
            if !output.changes.is_empty() {
                this.gx_store.sidebar_list.note_changes(&output.changes);
                this.gx_store_sidebar_state_changed(cx);
            }
        };
        fn was_closed<E>(result: &Result<Value, E>) -> bool {
            result
                .as_ref()
                .is_ok_and(|value| value.get("closed").and_then(Value::as_bool) == Some(true))
        }
        match &session.machine {
            MachineId::Local => {
                cx.spawn(async move |this, cx| {
                    let result = super::rpc::gx_rpc(None, "/api/draftWorktree", params).await;
                    if !was_closed(&result) {
                        let _ = this.update(cx, |this, cx| unhide(this, session, cx));
                    }
                })
                .detach();
            }
            MachineId::Remote(machine_id) => {
                let task = self.start_gpui_remote_sidebar_rpc(
                    machine_id,
                    "/api/draftWorktree",
                    Some(params),
                    std::time::Duration::from_secs(15),
                    GpuiRemoteSidebarRpcMode::Awaited,
                    cx,
                );
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    if !was_closed(&result) {
                        let _ = this.update(cx, |this, cx| unhide(this, session, cx));
                    }
                })
                .detach();
            }
        }
    }

    /// Runs after every rebuild of the drawn list, once it is ready.
    pub(crate) fn gx_store_open_arrived_drafts(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.gx_store_sidebar_list_ready() {
            return;
        }
        let now_ms = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or_default();
        let focused = self.gx_store.core.focus().focused_session.as_ref();
        // Swiped to in Ghostex Flow, it opens nothing (CDXC:Islands 2026-12-28 in
        // islands/switch.rs).
        #[cfg(not(ghostex_web))]
        let focused = focused.filter(|session| !self.islands_only_went_to(session));
        let focused = focused.map(SessionKey::to_sidebar_session_id);
        match self.native_sidebar.unified.clone() {
            Some(unified) => {
                self.gx_store.draft_arrivals.project.reset();
                self.gx_store.draft_arrivals.project_created.reset();
                let drafts: Vec<DraftRow> = unified
                    .drafts
                    .iter()
                    .map(|card| DraftRow {
                        sidebar_session_id: card.session.session_id.clone(),
                        storage_id: String::new(),
                        created_ms: card.row.timing.created_ms,
                    })
                    .collect();
                let tracker = &mut self.gx_store.draft_arrivals.unified;
                let arrived = !tracker.observe(&drafts, now_ms).is_empty();
                let reveal = tracker.take_focused(focused.as_deref(), now_ms);
                let host = &mut self.gx_store.unified_sidebar;
                if arrived && host.saved.toggled_shelves.remove(UNIFIED_DRAFTS_SHELF_KEY) {
                    host.persist();
                }
                if let Some(sidebar_session_id) = reveal {
                    self.scroll_sidebar_to_arrived_draft(sidebar_session_id);
                }
                if arrived {
                    cx.notify();
                }
            }
            None => {
                self.gx_store.draft_arrivals.unified.reset();
                let inputs = &self.gx_store.sidebar_list.last_inputs;
                let drafts = project_draft_rows(
                    self.gx_store.sidebar_list.view(),
                    inputs.settings.enable_session_parking,
                    now_ms,
                );
                let rows = project_session_rows(self.gx_store.sidebar_list.view());
                let arrivals = self
                    .gx_store
                    .draft_arrivals
                    .project
                    .observe(&drafts, now_ms);
                // Drafts open for any arrival; the reveal is for the new row this client opened,
                // whichever heading it is under.
                let created = &mut self.gx_store.draft_arrivals.project_created;
                created.observe(&rows, now_ms);
                let arrived = created.take_focused(focused.as_deref(), now_ms);
                // Also asked for one that arrived, so it is known as shown.
                let outside = self.created_outside_list(&rows);
                let reveal = arrived.or(outside);
                let mut intents = open_draft_headings(&arrivals, self.gx_store.sidebar_ui.state());
                // The open arrival is put on screen the way a notification click puts its row
                // there: its group, its collection and its Space too, not only the heading.
                if let Some(sidebar_session_id) = &reveal {
                    let store = &self.gx_store;
                    if let Some(plan) = reveal_plan(
                        &store.core,
                        &store.sidebar_list.last_inputs,
                        store.sidebar_list.view(),
                        sidebar_session_id,
                        now_ms,
                    ) {
                        // Both read the state before either applies, so the Drafts heading both
                        // want open is toggled once, not opened and shut again.
                        for intent in plan.intents(store.sidebar_ui.state()) {
                            if !intents.contains(&intent) {
                                intents.push(intent);
                            }
                        }
                    }
                }
                // Each intent rebuilds the list, which runs this again: the tracker has already
                // recorded these drafts, so that pass finds nothing new. A Space switch is the
                // exception: the rows it brings on screen arrive in that inner pass, which opens
                // their Drafts heading itself, so a heading toggle here applies only while it is
                // still folded (applied again it would shut the heading over the new row).
                for intent in intents {
                    if let ghostex_gx_core::SidebarUiIntent::ToggleSection {
                        storage_id,
                        section,
                    } = &intent
                        && !self
                            .gx_store
                            .sidebar_ui
                            .state()
                            .collapse
                            .section_collapse
                            .get(storage_id)
                            .copied()
                            .unwrap_or_default()
                            .get(*section)
                    {
                        continue;
                    }
                    self.gx_store_apply_sidebar_ui_intent(intent, cx);
                }
                if let Some(sidebar_session_id) = reveal {
                    self.scroll_sidebar_to_arrived_draft(sidebar_session_id);
                }
            }
        }
    }

    /// The open session when this client has just created it (`gx_store_is_created_attach`) and
    /// the drawn list leaves it out, once per session.
    ///
    /// CDXC:Spaces 2026-12-17 WHY:
    /// New session in a project the selected Space does not list opened the new chat with no row in
    /// the sidebar and the old Space still selected: the arrival tracker above only sees drawn rows,
    /// so the reveal that would select the project's Space never ran. The 2026-11-05 decision on
    /// `space_for_new_session` (gx_store/unified_sidebar.rs, "a draft out of the scoped list is a
    /// draft you can't see") already did this for the Unified sidebar. Revealed once, and
    /// not at all once the list has drawn it, so picking another Space afterwards is not undone.
    fn created_outside_list(&mut self, rows: &[DraftRow]) -> Option<String> {
        let focused = self.gx_store.core.focus().focused_session.clone()?;
        if !focused.machine.is_local() {
            return None;
        }
        #[cfg(not(ghostex_web))]
        if self.islands_only_went_to(&focused) {
            return None;
        }
        let row_id = focused.to_sidebar_session_id();
        let shown = &mut self.gx_store.draft_arrivals.shown_open;
        if shown.as_deref() == Some(&row_id) {
            return None;
        }
        if rows.iter().any(|row| row.sidebar_session_id == row_id) {
            *shown = Some(row_id);
            return None;
        }
        let key = crate::app::model::GpuiLocalWorkspaceSessionKey {
            project_id: focused.project_id.clone(),
            session_id: focused.session_id.clone(),
        };
        // Until its row is in the store there is nothing to reveal; a later rebuild asks again.
        if !self.gx_store_is_created_attach(&key)
            || self
                .gx_store
                .core
                .presentation()
                .session(&focused)
                .is_none()
        {
            return None;
        }
        self.gx_store.draft_arrivals.shown_open = Some(row_id.clone());
        Some(row_id)
    }

    /// Scrolls the row into view the next time it is drawn, as a previous or next session key
    /// does (`gx_store/session_walk.rs`).
    fn scroll_sidebar_to_arrived_draft(&mut self, sidebar_session_id: String) {
        self.native_sidebar.scroll_animation = None;
        self.native_sidebar.pending_reveal = Some(NativeSidebarRevealRequest {
            session_id: sidebar_session_id,
            // Only reveal requests of the sidebar snapshot are numbered.
            request_id: 0,
            follows: false,
        });
    }
}
