//! The live chat of every island on screen that shows one: made when it first shows, paused while it
//! is off screen or behind another tab, dropped when its island closes or shows the terminal instead.
//! Also what the app and the strip tell each other about the sessions in it, terminals included.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use ghostex_gx_core::{
    ExternalFocusUpdate, Intent, MachineId, SessionKey,
    session_chat_view_unavailable_showing_cloud_pages, session_claude_cloud_page,
};
use ghostex_islands_core::{Action, Content, ContentId, ContentKind};
use ghostex_settings_catalog::agents_in_terminal;
use gpui::{AppContext as _, Context, Entity, Hsla, Window, rgb};

use super::body::Body;
use super::saved::Listing;
use super::stage::Face;
use crate::app::helpers::*;
use crate::app::model::*;
use crate::app::native_chat::state::{NativeChatConfig, NativeChatEvent, NativeChatView};
use crate::app::native_sidebar::status::{
    APPROVAL_COLOR, ATTENTION_COLOR, QUESTION_COLOR, WORKING_COLOR, background_work_color,
};
use crate::*;

/// The sessions of the strip get shell ids from here up, above the side panel's
/// (side_chat_panel/host.rs), so one can never name an Agents tab or a side chat.
const ISLAND_SHELL_ID_BASE: u64 = (1 << 62) + (1 << 61);

pub(crate) struct IslandChat {
    /// The id the chat view and its host actions carry. It names no Agents tab;
    /// `workspace_terminal_key_for_shell_session` resolves it to `key`.
    shell_session_id: TerminalSessionId,
    key: GpuiWorkspaceTerminalSessionKey,
    view: Entity<NativeChatView>,
    shown: bool,
}

impl IslandChat {
    pub(super) fn view(&self) -> &Entity<NativeChatView> {
        &self.view
    }

    pub(super) fn shown(&self) -> bool {
        self.shown
    }

    /// The view was bound to another session, and answers for it from now on.
    pub(super) fn goes_on_as(&mut self, key: GpuiWorkspaceTerminalSessionKey) {
        self.key = key;
    }

    pub(super) fn show(&mut self, shown: bool, cx: &mut Context<GhostexGpuiApp>) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        self.view.update(cx, |view, cx| {
            view.set_document_paused(!shown, cx);
            if shown {
                view.restore_windows_for_shown_pane(cx);
                cx.notify();
            } else {
                view.dismiss_windows_for_hidden_pane(cx);
            }
        });
    }

    /// Off the screen, and up to date for a while yet: finishing.rs pauses it.
    pub(super) fn leave(&mut self, cx: &mut Context<GhostexGpuiApp>) {
        if std::mem::replace(&mut self.shown, false) {
            self.view
                .update(cx, |view, cx| view.dismiss_windows_for_hidden_pane(cx));
        }
    }
}

pub(super) fn shell_id(id: ContentId) -> TerminalSessionId {
    TerminalSessionId(ISLAND_SHELL_ID_BASE + id.0)
}

pub(super) fn content_id(shell: TerminalSessionId) -> Option<ContentId> {
    shell.0.checked_sub(ISLAND_SHELL_ID_BASE).map(ContentId)
}

/// What the lists of the computers say that the strip does not know yet.
#[derive(Default)]
pub(super) struct News {
    /// Sessions and pages that no longer exist.
    gone: Vec<ContentId>,
    /// Sessions that moved to another project or computer, and what they are now.
    moved: Vec<(ContentId, SessionKey)>,
    /// Those whose session turned out to be of the other kind.
    turned: Vec<Content>,
    /// Those whose first message started them on claude.ai: their page goes on where the chat was.
    on_claude_ai: Vec<(ContentId, SessionKey)>,
    /// A popup's session is known now, so it can be shown there.
    pops_out: bool,
}

impl News {
    pub(super) fn gone(id: ContentId) -> Self {
        Self {
            gone: vec![id],
            ..Self::default()
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.gone.is_empty()
            && self.moved.is_empty()
            && self.turned.is_empty()
            && self.on_claude_ai.is_empty()
            && !self.pops_out
    }
}

impl GhostexGpuiApp {
    fn island_chat(&self, shell: TerminalSessionId) -> Option<&IslandChat> {
        self.live_island_chat(content_id(shell)?)
    }

    /// The chat of an island, or one that left the strip and is kept (finishing.rs).
    fn live_island_chat(&self, id: ContentId) -> Option<&IslandChat> {
        let chat = self.islands.chats.get(&id);
        chat.or_else(|| self.islands.finishing.get(id))
    }

    pub(crate) fn is_island_shell_session(&self, shell: TerminalSessionId) -> bool {
        shell.0 >= ISLAND_SHELL_ID_BASE
    }

    /// The session behind an island's shell id, whichever view of it is open.
    pub(crate) fn island_key_for_shell_session(
        &self,
        shell: TerminalSessionId,
    ) -> Option<GpuiWorkspaceTerminalSessionKey> {
        let id = content_id(shell)?;
        let key = self.islands.contents.key(id);
        let key = key.or_else(|| self.islands.finishing.session(id))?;
        Some(workspace_key(key))
    }

    /// The shell id of a session that is open in the strip, while the window shows Flow.
    pub(crate) fn island_shell_session(&self, session: &SessionKey) -> Option<TerminalSessionId> {
        let id = self.islands.contents.id_of(session);
        id.filter(|_| self.islands_on()).map(shell_id)
    }

    pub(crate) fn island_agent_icon(&self, shell: TerminalSessionId) -> Option<&'static str> {
        let key = self.islands.contents.key(content_id(shell)?)?;
        let row = self.gx_store.core.presentation().session(key)?;
        gpui_sidebar_agent_icon(row.agent_icon.as_deref().or(row.agent_id.as_deref()))
    }

    /// The name of an island's session, for the dialogs that name a session by its shell id.
    pub(crate) fn island_title_for_shell_session(
        &self,
        shell: TerminalSessionId,
    ) -> Option<String> {
        let title = self.island_title(self.islands.contents.key(content_id(shell)?)?);
        (!title.is_empty()).then_some(title)
    }

    /// The agent of an island's session, when Ghostex can show its chat.
    pub(crate) fn island_chat_agent(&self, shell: TerminalSessionId) -> Option<&'static str> {
        self.session_chat_agent(self.islands.contents.key(content_id(shell)?)?)
    }

    pub(crate) fn island_chat_view_for_shell_session(
        &self,
        shell: TerminalSessionId,
    ) -> Option<Entity<NativeChatView>> {
        self.island_chat(shell).map(|chat| chat.view.clone())
    }

    /// The chat of `key` in a column of the strip, or in a popup that has it from there.
    pub(crate) fn island_chat_view_of(&self, key: &SessionKey) -> Option<Entity<NativeChatView>> {
        let id = self.islands.contents.id_of(key)?;
        self.islands.chats.get(&id).map(|chat| chat.view.clone())
    }

    pub(crate) fn island_chat_views(&self) -> impl Iterator<Item = &Entity<NativeChatView>> {
        let finishing = self.islands.finishing.iter().map(|(_, chat)| chat);
        let chats = self.islands.chats.values().chain(finishing);
        chats.map(|chat| &chat.view)
    }

    pub(crate) fn island_chat_views_by_shell(
        &self,
    ) -> impl Iterator<Item = (TerminalSessionId, &Entity<NativeChatView>)> {
        let chats = self.islands.chats.values();
        chats.map(|chat| (chat.shell_session_id, &chat.view))
    }

    /// The chat in the strip whose box has the keyboard, whatever island is focused.
    pub(crate) fn island_chat_with_composer_focus(
        &self,
        window: &Window,
        cx: &gpui::App,
    ) -> Option<ContentId> {
        self.islands.chats.iter().find_map(|(id, chat)| {
            chat.view
                .read(cx)
                .composer_focus_handle(cx)
                .is_some_and(|input| input.is_focused(window))
                .then_some(*id)
        })
    }

    /// Whether a chat box in the strip has the keyboard, whatever island is focused.
    pub(crate) fn island_chat_composer_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.island_chat_with_composer_focus(window, cx).is_some()
    }

    /// The sessions of the strip that can be read, so what they finished counts as seen: not the
    /// small ones of the overview, or on the way there. A popup says so itself of the ones in it.
    pub(crate) fn island_keys_read(&self, cx: &gpui::App) -> Vec<SessionKey> {
        let stage = self.islands.stage.as_ref().map(|stage| stage.read(cx));
        if stage.is_none_or(|stage| stage.scene.away_from_lane()) {
            return Vec::new();
        }
        let popped = |key: &SessionKey| self.popped_out_shell_session(key).is_some();
        let mut keys = self.island_keys_on_screen();
        keys.retain(|key| !popped(key));
        keys
    }

    /// The sessions on screen in the strip and from it in popups, for the shown-sessions report.
    pub(crate) fn island_keys_on_screen(&self) -> Vec<SessionKey> {
        let mut keys = self.island_chat_keys_on_screen();
        keys.extend(self.island_terminal_keys_on_screen());
        keys
    }

    /// Those that show their chat, for the chat grid report.
    pub(crate) fn island_chat_keys_on_screen(&self) -> Vec<SessionKey> {
        self.islands
            .chats
            .iter()
            .filter(|(id, chat)| chat.shown && (self.islands_on() || self.is_popped_out(**id)))
            .filter_map(|(id, _)| self.islands.contents.key(*id).cloned())
            .collect()
    }

    pub(crate) fn island_chat_on_screen(&self, shell: TerminalSessionId) -> bool {
        let there = self.islands_on() || content_id(shell).is_some_and(|id| self.is_popped_out(id));
        there && self.island_chat(shell).is_some_and(|chat| chat.shown)
    }

    /// The focused island's session, which has the keyboard while Islands is on; `None` for a page.
    pub(crate) fn islands_focused_shell_session(&self) -> Option<TerminalSessionId> {
        self.islands
            .focused
            .filter(|id| self.islands_on() && self.islands.contents.key(*id).is_some())
            .map(shell_id)
    }

    /// Whether another pane than this session's is in front. Never for one that is popped out.
    pub(crate) fn island_is_behind(&self, session: TerminalSessionId) -> bool {
        let front = self.islands.focused.filter(|_| self.islands_on());
        let Some(id) = content_id(session) else {
            return false;
        };
        front.is_some_and(|front| front != id) && !self.islands.popped.contains_key(&id)
    }

    /// Brings the chats and terminals, the keyboard, the sidebar's selection and the saved layout in
    /// line with the strip. Nothing happens when they are.
    pub(crate) fn islands_reconcile(&mut self, cx: &mut Context<Self>) {
        let Some(stage) = self.islands.stage.clone() else {
            return;
        };
        let (open, terminals, pages, views, shown, focused) = {
            let stage = stage.read(cx);
            let lanes = &stage.scene.lanes;
            let open = lanes
                .contents()
                .map(|content| content.id)
                .collect::<Vec<_>>();
            let of = |kind| {
                lanes
                    .contents()
                    .filter(move |content| content.kind == kind)
                    .map(|content| content.id)
                    .collect::<BTreeSet<_>>()
            };
            let (terminals, pages, views) = (
                of(ContentKind::Terminal),
                of(ContentKind::Page),
                of(ContentKind::View),
            );
            let focused = stage.scene.focused().map(|tile| tile.content().id);
            // Behind the Inbox nothing is on screen, and no island has the keyboard.
            match self.islands_covered() {
                true => (open, terminals, pages, views, BTreeSet::new(), None),
                false => (open, terminals, pages, views, stage.on_screen(), focused),
            }
        };
        self.islands.unseen.retain(|id| !pages.contains(id));
        let unseen = self.islands.unseen.iter().copied();
        let (mut open, mut kept) = (open, pages.clone());
        let mut terminals = terminals;
        for (id, popped) in &self.islands.popped {
            open.push(*id);
            if popped.kind == ContentKind::Terminal {
                terminals.insert(*id);
            }
        }
        let popped = self.popped_out_on_screen();
        open.extend(unseen.clone());
        kept.extend(unseen);
        // Before its session is forgotten: letting go of a terminal asks for it.
        self.keep_island_terminals(&terminals, cx);
        self.keep_island_pages(&kept, cx);
        self.keep_island_views(&views);
        let (kept, closed): (HashMap<_, _>, HashMap<_, _>) =
            std::mem::take(&mut self.islands.chats)
                .into_iter()
                .partition(|(id, _)| open.contains(id) && !terminals.contains(id));
        self.islands.chats = kept;
        for (id, chat) in closed {
            let session = self.islands.contents.key(id).cloned();
            let known = |session: &SessionKey| {
                self.gx_store.core.presentation().session(session).is_some()
                    || self.islands.contents.awaited(id)
                    || chat.view.read(cx).pending_target_move_in_flight
            };
            let session = session.filter(known);
            self.island_chat_left(id, chat, session, cx);
        }
        self.islands.finishing.forget_idle(&terminals, cx);
        self.islands.contents.keep(&open);
        #[cfg(not(target_os = "macos"))]
        self.keep_island_pictures(cx);
        if self.islands_on() {
            let zoomed = stage.read(cx).scene.away_from_lane();
            let mut shown = shown;
            shown.extend(&popped);
            let (terminals, shown): (_, BTreeSet<_>) =
                shown.into_iter().partition(|id| terminals.contains(id));
            let (pages, shown): (BTreeSet<_>, BTreeSet<_>) =
                shown.into_iter().partition(|id| pages.contains(id));
            let (views, chats): (BTreeSet<_>, BTreeSet<_>) =
                shown.into_iter().partition(|id| views.contains(id));
            let nearest = popped.into_iter().chain(stage.read(cx).nearest_first());
            let first = nearest.filter(|id| chats.contains(id));
            self.ensure_island_chats(first, zoomed, cx);
            for (id, chat) in &mut self.islands.chats {
                chat.show(chats.contains(id), cx);
            }
            self.show_island_terminals(&terminals, cx);
            self.show_island_pages(&pages, focused, zoomed, cx);
            self.show_island_views(&views, focused, zoomed, cx);
            self.run_unseen_island_pages(cx);
            if self.islands.focused != focused {
                self.islands.focused = focused;
                self.islands.last_focused = focused.or(self.islands.last_focused);
                let by_use = &mut self.islands.by_use;
                by_use.retain(|id| open.contains(id) && Some(*id) != focused);
                by_use.extend(focused);
                self.islands_focus_moved(cx);
            }
            self.islands_follow_project(cx);
            self.islands_note_visit(cx);
            self.islands_note_first_strip(cx);
            self.islands_put_message_box(cx);
            self.flush_asked_of_chats_on_screen(cx);
        } else if !self.islands.popped.is_empty() {
            let chats = popped.iter().copied().filter(|id| !terminals.contains(id));
            self.ensure_island_chats(chats, false, cx);
            self.show_popped_out_only(&popped, cx);
        }
        self.islands_tell_open_rows(cx);
        self.sidebar_follows_islands(cx);
        self.empty_projects_note(&stage, cx);
        self.islands.saved = super::saved::to_json(&super::saved::Strip {
            on: self.islands_on(),
            lanes: &stage.read(cx).scene.lanes,
            contents: &self.islands.contents,
            book: &self.islands.lanes,
        });
        self.persist_shell_layout_state();
        cx.notify();
        if self.islands_on() {
            // The pane of a draft may have closed beside the one with the focus.
            self.gx_store_prune_untouched_drafts(cx);
        }
    }

    /// Islands left the screen: its chats keep what they hold and stop working, and its terminals say
    /// that nobody sees them. Those in popups go on.
    pub(super) fn islands_rest(&mut self, cx: &mut Context<Self>) {
        self.islands.focused = None;
        let popped = self.popped_out_on_screen();
        self.show_popped_out_only(&popped, cx);
        self.rest_island_pages(cx);
        self.hand_view_pages_to_classic(cx);
    }

    fn show_popped_out_only(&mut self, popped: &BTreeSet<ContentId>, cx: &mut Context<Self>) {
        for (id, chat) in &mut self.islands.chats {
            chat.show(popped.contains(id), cx);
        }
        let terminal = |id: &&ContentId| {
            let popped = self.islands.popped.get(*id);
            popped.is_some_and(|popped| popped.kind == ContentKind::Terminal)
        };
        let terminals = popped.iter().filter(terminal).copied().collect();
        self.show_island_terminals(&terminals, cx);
    }

    /// The strip came to rest where a swipe sent it, so what it stopped at has been seen.
    pub(super) fn islands_see_at_rest(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.islands.seen_at_rest.take() else {
            return;
        };
        let focused = self.islands.focused;
        if focused.and_then(|id| self.islands.contents.key(id)) == Some(&key) {
            self.gx_store_acknowledge_attention(key, cx);
        }
    }

    pub(super) fn islands_focus_moved(&mut self, cx: &mut Context<Self>) {
        if self
            .islands
            .agent_shown_page
            .is_some_and(|id| self.islands.focused != Some(id))
        {
            self.islands.agent_shown_page = None;
        }
        let focused = self
            .islands
            .focused
            .and_then(|id| self.islands.contents.key(id).cloned());
        if let Some(key) = focused {
            // Seen once the strip is there: fingers can still stop it somewhere else.
            let stage = self.islands.stage.as_ref();
            match stage.is_some_and(|stage| stage.read(cx).scene.coasting()) {
                true => self.islands.seen_at_rest = Some(key.clone()),
                false => self.gx_store_acknowledge_attention(key.clone(), cx),
            }
            // A side chat has no row in the sidebar; its main chat's is the one selected, as in Classic.
            let opener = |id| self.islands.contents.opener(id).cloned();
            let main = self
                .gx_store_main_chat_of(&key)
                .or_else(|| self.islands.focused.and_then(opener));
            let key = main.unwrap_or(key);
            // The one that is there at a start is the user's own.
            self.islands.opened.get_or_insert_with(|| key.clone());
            // The row of a chat on its way may still be the picked one, also when the user goes back
            // to the chat that was in front before.
            let picked = self.gx_store.core.pending_focus();
            let picked = picked.is_some_and(|row| *row != key);
            if picked || self.gx_store.session_in_front() != Some(&key) {
                self.gx_store_select_opened_session(&key, cx);
                self.gx_store_persist_remembered_sessions(cx);
            }
        } else {
            self.islands_sidebar_shows_whose_page(cx);
        }
        self.navigation_history_sidebar_changed(cx);
        self.islands_hand_over_keyboard();
    }

    /// A page or a view is no session, so while one has the focus the sidebar shows its project, and
    /// so it does where nothing is open.
    /// At a start the page has the focus before the projects are there, so this is asked again once
    /// the strip's project is known (`islands_follow_project`).
    pub(super) fn islands_sidebar_shows_whose_page(&mut self, cx: &mut Context<Self>) {
        let stage = self.islands.stage.as_ref().map(|stage| stage.read(cx));
        let empty = || stage.is_some_and(|stage| stage.empty_in_view().is_some());
        // A swipe with nothing focused leaves it so, also at another workspace's project.
        let active = self.gx_store.core.focus().active_project.as_ref();
        let left_behind =
            || active.is_some_and(|project| self.foreign_workspace_of_project(project).is_some());
        let of_project = match self.islands.focused {
            Some(id) => self.islands.contents.key(id).is_none(),
            None => empty() || left_behind(),
        };
        let nothing_open = self.islands.focused.is_none() && of_project;
        let project = of_project.then(|| self.islands_project_in_view(cx));
        let Some(project) = project.flatten() else {
            return;
        };
        let focus = self.gx_store.core.focus();
        if focus.active_project.as_ref() != Some(&project) {
            let mut sessions = self.gx_store.core.focus().visible_sessions.clone();
            sessions.retain(|session| session.project_key() == project);
            self.gx_store_focus_intent(Intent::FocusProject { project }, cx);
            // That leaves the chats marked as on screen to the host (CDXC:FocusRouting 2026-10-26
            // in gx_store/local_focus.rs), and those of the project left behind are not.
            self.gx_store_focus_intent(Intent::SetVisibleSessions { sessions }, cx);
        }
        // The chat that was closed here last is of this project, and it isn't open any more.
        let focus = self.gx_store.core.focus();
        if nothing_open && focus.focused_session.is_some() {
            let nothing = ExternalFocusUpdate::new(focus.local_stamp).clear_focused_session();
            let nothing = nothing.with_visible_sessions(Vec::new());
            self.gx_store_focus_intent(Intent::ExternalFocus(nothing), cx);
        }
    }

    /// Makes the chats that show and are not there yet. The overview may want many at once, so it
    /// gets them one after the other, the nearest first, and goes on moving.
    fn ensure_island_chats(
        &mut self,
        shown: impl Iterator<Item = ContentId>,
        zoomed: bool,
        cx: &mut Context<Self>,
    ) {
        for id in shown {
            let new = !self.islands.chats.contains_key(&id);
            self.ensure_island_chat(id, cx);
            if new && zoomed {
                let next = cx.background_executor().timer(Duration::from_millis(16));
                cx.spawn(async move |app, cx| {
                    next.await;
                    let _ = app.update(cx, |app, cx| app.islands_reconcile(cx));
                })
                .detach();
                return;
            }
        }
    }

    fn ensure_island_chat(&mut self, id: ContentId, cx: &mut Context<Self>) {
        if self.island_is_failed_start(id) {
            return;
        }
        if let Some(chat) = self.islands.finishing.take(id) {
            self.islands.chats.insert(id, chat);
        }
        if let Some(chat) = self.islands.chats.get(&id) {
            let view = chat.view.clone();
            let machine_id = {
                let config = &view.read(cx).config;
                (config.remote.is_none()
                    && config.machine_id != crate::app::gx_chat::LOCAL_MACHINE_ID)
                    .then(|| config.machine_id.clone())
            };
            // The computer was not connected yet when its chat was made.
            if let Some(machine_id) = machine_id
                && let Some(target) = self.gpui_remote_gxserver_chat_target(&machine_id)
            {
                if let Some(base_url) = target.tunnel_origin() {
                    crate::app::gx_chat::set_endpoint(&machine_id, &base_url, &target.token);
                }
                view.update(cx, |view, cx| view.set_remote_target(Some(target), cx));
            }
            return;
        }
        let Some(session) = self.islands.contents.key(id).cloned() else {
            return;
        };
        let shell_session_id = shell_id(id);
        let config = self.island_chat_config(&session, shell_session_id, cx);
        let armed_actions = self.session_chat_armed_actions(shell_session_id);
        let view = cx.new(|cx| {
            let mut view = NativeChatView::new(config, cx);
            view.armed_actions = armed_actions;
            view
        });
        // New coordinator asked for this draft.
        let row = self.gx_store.core.presentation().session(&session);
        let coordinates = &self.gx_store.unified_sidebar.carry_coordinator_draft;
        if row.is_some_and(|row| row.is_draft) && coordinates.replace(false) {
            view.update(cx, |view, _| view.draft_coordinator_mode = true);
        }
        self.host_island_chat(id, &session, view, cx);
        // A chat on a remote computer needs that computer's chat socket.
        self.refresh_session_chat_runtime_endpoints(false, cx);
    }

    /// Starts a chat that was not on screen since Ghostex started, for words that wait for its chat
    /// box: it takes them once it is ready and saves them as the chat's draft, so they are still
    /// there after a restart.
    pub(super) fn start_island_chat_out_of_sight(
        &mut self,
        shell: TerminalSessionId,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = content_id(shell).filter(|id| !self.islands.chats.contains_key(id)) else {
            return;
        };
        self.ensure_island_chat(id, cx);
        if let Some(chat) = self.islands.chats.get(&id) {
            chat.view
                .update(cx, |view, cx| view.set_document_paused(true, cx));
        }
    }

    /// The same machine id and storage scope an Agents tab's chat of this session would use
    /// (`ensure_native_chat`), so its drafts and option pills are the session's own.
    pub(super) fn island_chat_config(
        &mut self,
        session: &SessionKey,
        shell_session_id: TerminalSessionId,
        cx: &mut Context<Self>,
    ) -> NativeChatConfig {
        let (machine_id, remote) = match &session.machine {
            MachineId::Local => (crate::app::gx_chat::LOCAL_MACHINE_ID.to_string(), None),
            MachineId::Remote(machine_id) => (
                machine_id.clone(),
                self.gpui_remote_gxserver_chat_target(machine_id),
            ),
        };
        NativeChatConfig {
            machine_id,
            project_id: session.project_id.clone(),
            session_id: session.session_id.clone(),
            sidebar_session_id: session.to_sidebar_session_id(),
            shell_session_id,
            app: Some(cx.weak_entity()),
            parent_native_view: self.parent_ns_view,
            client_id: format!("native-desktop-{}", std::process::id()),
            remote,
            initial_snapshot: None,
            initial_presentation: self
                .initial_session_chat_presentation(Some(&workspace_key(session))),
            in_flow: true,
            page_box: None,
        }
    }

    /// Takes `view` as the chat of the island content `id`.
    pub(super) fn host_island_chat(
        &mut self,
        id: ContentId,
        session: &SessionKey,
        view: Entity<NativeChatView>,
        cx: &mut Context<Self>,
    ) {
        let shell_session_id = shell_id(id);
        let view_id = view.entity_id();
        let subscription =
            cx.subscribe(
                &view,
                move |this, view, event: &NativeChatEvent, cx| match event {
                    NativeChatEvent::Broker(message) => {
                        if message["method"] == "presentation"
                            && let Some(key) =
                                this.live_island_chat(id).map(|chat| chat.key.clone())
                        {
                            this.cache_session_chat_presentation(key, &message["params"]["state"]);
                        }
                    }
                    // A popup keeps its keyboard, and the strip its focus.
                    NativeChatEvent::ComposerFocused if this.is_popped_out(id) => {}
                    NativeChatEvent::ComposerFocused => {
                        this.reclaim_gpui_root_for_chrome_input_focus();
                        if let Some(stage) = &this.islands.stage {
                            stage.update(cx, |stage, cx| stage.focus_content(id, cx));
                        }
                    }
                    NativeChatEvent::DraftState(_)
                    | NativeChatEvent::WherePillProject
                    | NativeChatEvent::PageBox(_) => {}
                    NativeChatEvent::SessionDetailsRing => cx.notify(),
                    NativeChatEvent::WorkButton => {
                        this.note_work_panel_choice(shell_session_id, &view, cx);
                        cx.notify()
                    }
                    NativeChatEvent::Host(message) => {
                        let message = message.clone();
                        let chat_window = view.read(cx).main_window;
                        cx.spawn(async move |this, cx| {
                            Self::update_in_chat_window(
                                &this,
                                chat_window,
                                cx,
                                move |this, window, cx| {
                                    // A view the island has since replaced or dropped speaks for
                                    // nothing.
                                    if this
                                        .live_island_chat(id)
                                        .is_none_or(|chat| chat.view.entity_id() != view_id)
                                    {
                                        return;
                                    }
                                    this.receive_island_chat_host_action(
                                        shell_session_id,
                                        &message,
                                        window,
                                        cx,
                                    );
                                },
                            );
                        })
                        .detach();
                    }
                },
            );
        view.update(cx, |view, _| {
            view.subscriptions.clear();
            view.subscriptions.push(subscription);
        });
        self.islands.chats.insert(
            id,
            IslandChat {
                shell_session_id,
                key: workspace_key(session),
                view,
                shown: false,
            },
        );
    }

    /// An island chat's host action. Most go through the Agents chat's own switch, which resolves
    /// the island's shell id to its session; the few that keep an Agents tab's books stop here.
    fn receive_island_chat_host_action(
        &mut self,
        shell_session_id: TerminalSessionId,
        message: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match message.get("action").and_then(serde_json::Value::as_str) {
            Some("composerReady") => {
                self.deliver_held_session_chat_composer_text(shell_session_id, cx);
                self.deliver_held_sidebar_file_drop(shell_session_id, cx);
            }
            // Composer readiness and draft handoffs are the Agents tab's bookkeeping, keyed by tab.
            Some(
                "composerDraftState"
                | "draftHandoffToChatComplete"
                | "draftHandoffToChatRetry"
                | "draftHandoffToTerminalComplete"
                | "draftHandoffToTerminalFailed",
            ) => {}
            _ => self.receive_session_chat_host_action(
                shell_session_id,
                &message.to_string(),
                window,
                cx,
            ),
        }
    }

    /// What the lists say of the sessions in the strip, now that they changed.
    pub(super) fn islands_news(&mut self, cx: &gpui::App) -> News {
        let mut news = News::default();
        let Some(stage) = self.islands.stage.clone() else {
            return news;
        };
        let kinds = stage.read(cx).scene.lanes.contents();
        let mut kinds = kinds
            .map(|content| (content.id, content.kind))
            .collect::<HashMap<_, _>>();
        let popped = self.islands.popped.iter();
        kinds.extend(popped.map(|(id, popped)| (*id, popped.kind)));
        news.pops_out = self
            .session_popups
            .iter()
            .flat_map(|popup| popup.keys_in_order())
            .any(|key| self.pops_out_now(&key));
        for id in self.islands.contents.ids() {
            if let Some(page) = self.islands.contents.page(id) {
                if self.island_page_tab(page).is_none() {
                    news.gone.push(id);
                }
                continue;
            }
            if self.islands.contents.view(id).is_some() {
                continue;
            }
            let store = self.gx_store.core.presentation();
            let Some(key) = self.islands.contents.key(id).cloned() else {
                continue;
            };
            // No list has it. It stays until its card is closed.
            if self.failed_start(&key).is_some() {
                continue;
            }
            // A computer that is not connected says nothing about its sessions.
            let Some(loaded) = store.loaded_live(&key.machine) else {
                continue;
            };
            let listed = store.session(&key).is_some();
            if !listed {
                let was = ghostex_gx_protocol::GlobalSessionRef {
                    server_id: &loaded.server_id,
                    project_id: &key.project_id,
                    session_id: &key.session_id,
                };
                if let Some(now) = ghostex_gx_core::moved_session(store, &was) {
                    news.moved.push((id, now));
                    continue;
                }
                // CDXC:Islands 2026-12-26 WHY: a draft sent to another project leaves its old one before gxserver answers the move. Its island waits for that answer (`islands_follow_moved_draft`) instead of closing; a refused send ends the wait.
                if self
                    .islands
                    .chats
                    .get(&id)
                    .is_some_and(|chat| chat.view().read(cx).pending_target_move_in_flight)
                {
                    continue;
                }
            }
            // A side chat that has ended is in no list, and its main chat still offers it.
            let main = self.islands.contents.opener(id);
            if !listed
                && self.islands.contents.awaited(id)
                && main.is_some_and(|main| store.session(main).is_some())
            {
                continue;
            }
            if session_claude_cloud_page(&self.gx_store.core, &key).is_some()
                && !self.is_popped_out(id)
            {
                news.on_claude_ai.push((id, key));
                continue;
            }
            let kind = match self.islands.contents.listed(id, listed) {
                Listing::Gone => {
                    news.gone.push(id);
                    continue;
                }
                Listing::Awaited => continue,
                Listing::Arrived => self.island_kind(&key, None),
                // A box took its first message, and its chat is over (gx-core agentbox.rs).
                Listing::Known => {
                    session_chat_view_unavailable_showing_cloud_pages(&self.gx_store.core, &key)
                        .then_some(ContentKind::Terminal)
                }
            };
            if let (Some(kind), Some(now)) = (kind, kinds.get(&id))
                && kind != *now
            {
                news.turned.push(Content { id, kind });
            }
        }
        news
    }

    pub(super) fn islands_take_news(&mut self, news: News, cx: &mut Context<Self>) {
        for (id, now) in news.moved {
            self.islands_go_on_as(id, now, cx);
        }
        for (id, session) in news.on_claude_ai {
            self.islands_open_cloud_chat(&session, cx);
            let stage = self.islands_stage(cx);
            stage.update(cx, |stage, cx| stage.remove_contents(&[id], cx));
        }
        if let Some(stage) = self.islands.stage.clone() {
            let boxes = self.message_boxes_of(&news.gone, &stage, cx);
            self.islands_remember(&news.gone, cx, |_, cx| {
                stage.update(cx, |stage, cx| stage.remove_contents(&news.gone, cx));
            });
            for lane in boxes {
                stage.update(cx, |stage, cx| _ = stage.act(Action::DropLane(lane), cx));
            }
        }
        for id in news.gone {
            self.popped_out_ended(id, cx);
        }
        if news.pops_out {
            self.session_popup_settle(cx);
        }
        for content in news.turned {
            self.islands_show_as(content, cx);
        }
        self.islands_reconcile(cx);
    }

    /// What the strip says and shows for each open session.
    pub(super) fn island_faces(&self, cx: &gpui::App) -> HashMap<ContentId, Face> {
        let playing = crate::app::sound_player::playing_now(cx);
        self.islands
            .contents
            .ids()
            .into_iter()
            .filter_map(|id| {
                if let Some(page) = self.islands.contents.page(id) {
                    return Some((id, self.island_page_face(id, page)));
                }
                if let Some(view) = self.islands.contents.view(id) {
                    let face = self.island_view_face(id, view);
                    let Some(row) = self.island_waits_for(id) else {
                        return Some((id, face));
                    };
                    let mut waits = self.island_face(row, face.body);
                    waits.terminal = self.island_waits(id) == Some(true);
                    waits.computer =
                        (self.terminal_tab_computer(row, false)).filter(|_| waits.terminal);
                    return Some((id, waits));
                }
                let key = self.islands.contents.key(id)?;
                let failed = self.failed_start(key);
                let failed = failed.map(|failed| Body::Failed(failed.card().clone()));
                let chat = self.islands.chats.get(&id);
                let chat = chat.map(|chat| Body::Chat(chat.view.clone()));
                let body = failed
                    .or(chat)
                    .or_else(|| self.island_terminal_pane(id).map(Body::Terminal));
                // The popup draws it, also while its island still fades.
                let body = body.filter(|_| !self.is_popped_out(id));
                let mut face = self.island_face(key, body);
                let kind = self.island_content(id, cx).map(|content| content.kind);
                if kind == Some(ContentKind::Terminal) {
                    face.computer = self.terminal_tab_computer(key, true);
                }
                face.heard = playing.as_ref().is_some_and(|playing| {
                    let machine = key.machine.remote_id().unwrap_or("local");
                    playing.starts_with(&crate::app::native_chat::sounds::chat_sound_prefix(
                        machine,
                        &key.project_id,
                        &key.session_id,
                    ))
                });
                Some((id, face))
            })
            .collect()
    }

    /// The session's name, as the sidebar has it.
    pub(super) fn island_title(&self, key: &SessionKey) -> String {
        let row = self.gx_store.core.presentation().session(key);
        let contents = &self.islands.contents;
        let opened = contents.id_of(key).and_then(|id| contents.opener(id));
        if row.is_none() && opened.is_some() {
            return TitlebarMode::SideChat.display_label().to_string();
        }
        let title = row.as_deref().map(|row| {
            row.display_title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or(row.title.trim())
        });
        crate::app::screenshot_mode::masked_string(title.unwrap_or_default())
    }

    pub(super) fn island_face(&self, key: &SessionKey, body: Option<Body>) -> Face {
        let row = self.gx_store.core.presentation().session(key);
        let Some(row) = row.as_deref() else {
            return Face {
                title: self.island_title(key).into(),
                icon: None,
                view_icon: None,
                view_rows: Vec::new(),
                terminal: false,
                computer: None,
                page: None,
                heard: false,
                dot: None,
                doing: None,
                both: false,
                body,
            };
        };
        // The order the sidebar's row draws them in (native_sidebar/rows.rs).
        let activity = row.activity.as_str();
        // A muted project's panes and tabs say nothing of what waits (server/src/inbox_list/mutes.rs).
        let muted = (self.gx_store.core.presentation().machine(&key.machine))
            .is_some_and(|machine| machine.project_is_muted(&key.project_id));
        let state: Option<(Hsla, &str)> = if muted {
            None
        } else if row.awaiting_approval {
            Some((rgb(APPROVAL_COLOR).into(), "Waiting for approval"))
        } else if row.has_question() {
            Some((rgb(QUESTION_COLOR).into(), "Question"))
        } else if activity == "working" {
            Some((rgb(WORKING_COLOR).into(), "Working"))
        } else if ghostex_gx_core::finished_turn_waits_for_crew(
            self.gx_store.core.presentation(),
            key,
            row,
        ) {
            Some((rgb(WORKING_COLOR).into(), "Working"))
        } else if activity == "attention" {
            Some((rgb(ATTENTION_COLOR).into(), "Done"))
        } else if row.background_work_detected_at.is_some() {
            Some((background_work_color().into(), "Working"))
        } else {
            None
        };
        Face {
            title: self.island_title(key).into(),
            icon: if row.coordinator_role.as_deref() == Some("coordinator") && !row.is_chief {
                Some(COORDINATOR_AGENT_ICON)
            } else {
                gpui_sidebar_agent_icon(row.agent_icon.as_deref().or(row.agent_id.as_deref()))
            },
            view_icon: None,
            view_rows: Vec::new(),
            terminal: matches!(body, Some(Body::Terminal(_)))
                || self
                    .failed_start(key)
                    .is_some_and(|failed| failed.is_terminal()),
            computer: None,
            page: None,
            heard: false,
            dot: state.map(|(color, _)| color),
            doing: state.map(|(_, doing)| doing),
            both: !row.is_draft
                && !matches!(body, Some(Body::Failed(_)))
                && self.session_chat_agent(key).is_some()
                && (!row.non_cli_mode
                    || agents_in_terminal::shown(
                        shared_settings::shared_sidebar_settings_snapshot().object(),
                    )),
            body,
        }
    }
}

/// The project a session is of, as today's window names it.
pub(super) fn workspace_project_id(key: &SessionKey) -> String {
    match key.machine.remote_id() {
        Some(machine) => gpui_remote_scoped_project_id(machine, &key.project_id),
        None => key.project_id.clone(),
    }
}

/// The desktop's key for a session.
pub(crate) fn workspace_key(key: &SessionKey) -> GpuiWorkspaceTerminalSessionKey {
    match &key.machine {
        MachineId::Local => GpuiWorkspaceTerminalSessionKey::Local(GpuiLocalWorkspaceSessionKey {
            project_id: key.project_id.clone(),
            session_id: key.session_id.clone(),
        }),
        MachineId::Remote(machine_id) => {
            GpuiWorkspaceTerminalSessionKey::Remote(GpuiRemoteAttachSessionKey {
                remote_machine_id: machine_id.clone(),
                project_id: key.project_id.clone(),
                session_id: key.session_id.clone(),
            })
        }
    }
}
