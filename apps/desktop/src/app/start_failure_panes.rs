//! The tab of a chat or terminal that did not start, in Classic: the one that was waiting for it,
//! or one of its own. The session list has its row, so the tabs keep it like any other
//! (`push_kept_pending_refs` in packages/gx-core/src/selectors.rs), and it goes on as the session's
//! tab once that exists.

use ghostex_gx_core::{ProjectKey, SessionKey, StartFailureWords};
use gpui::{Context, Entity};
use std::rc::Rc;

use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::islands::workspace_key;
use crate::app::model::*;
use crate::app::native_chat::start_failure_card::StartFailurePane;
use crate::app::native_chat::state::NativeChatView;

impl GhostexGpuiApp {
    fn tab_of_failed_start(&self, key: &SessionKey) -> Option<TerminalSessionId> {
        match workspace_key(key) {
            GpuiWorkspaceTerminalSessionKey::Local(key) => {
                self.local_workspace_session_mappings.get(&key).copied()
            }
            GpuiWorkspaceTerminalSessionKey::Remote(key) => {
                self.remote_attach_sessions.get(&key).copied()
            }
        }
    }

    fn map_tab_of_start(&mut self, key: &SessionKey, tab: TerminalSessionId) {
        match workspace_key(key) {
            GpuiWorkspaceTerminalSessionKey::Local(key) => {
                self.local_workspace_session_mappings.insert(key, tab);
            }
            GpuiWorkspaceTerminalSessionKey::Remote(key) => {
                self.remote_attach_sessions.insert(key, tab);
            }
        }
    }

    pub(crate) fn unmap_tab_of_start(&mut self, key: &SessionKey) -> Option<TerminalSessionId> {
        match workspace_key(key) {
            GpuiWorkspaceTerminalSessionKey::Local(key) => {
                self.local_workspace_session_mappings.remove(&key)
            }
            GpuiWorkspaceTerminalSessionKey::Remote(key) => {
                self.remote_attach_sessions.remove(&key)
            }
        }
    }

    /// Its tab, while its project is the one on screen.
    pub(crate) fn shown_tab_of_failed_start(&self, key: &SessionKey) -> Option<TerminalSessionId> {
        self.tab_of_failed_start(key)
            .filter(|_| self.shows_project_of(key))
    }

    fn shows_project(&self, project: &ProjectKey) -> bool {
        let project = project.to_workspace_project_id();
        self.agents_workspace_project_id.as_deref() == Some(project.as_str())
    }

    fn shows_project_of(&self, key: &SessionKey) -> bool {
        self.shows_project(&key.project_key())
    }

    /// The tab that was put up for the chat when it was asked for is that of the start that failed.
    /// Tabs are numbered by project, so one of a project that is not shown waits until it is.
    pub(crate) fn hand_over_staged_tabs(&mut self) {
        let mut handed = Vec::new();
        for failed in self.failed_starts() {
            if let Some(tab) = failed.staged_tab()
                && self.shows_project_of(failed.key())
            {
                handed.push((failed.key().clone(), tab));
            }
        }
        for (key, tab) in handed {
            self.failed_start_has_its_tab(&key);
            if self.agents_workspace.pane_id_for_session(tab).is_some() {
                self.map_tab_of_start(&key, tab);
            }
        }
    }

    fn make_tab_for_failed_start(
        &mut self,
        key: &SessionKey,
        front: bool,
        cx: &mut Context<Self>,
    ) -> Option<TerminalSessionId> {
        let pane = self.agents_workspace.focused_pane;
        let shown = self.agents_workspace.active_session_in_pane(pane);
        let tab = self.agents_workspace.add_mounting_session_to_pane(pane)?;
        if let Some(shown) = shown.filter(|_| !front) {
            self.agents_workspace.select_tab(pane, shown);
        }
        self.map_tab_of_start(key, tab);
        self.failed_start_has_a_new_tab(key, cx);
        Some(tab)
    }

    pub(crate) fn show_failed_start_tab(
        &mut self,
        key: &SessionKey,
        front: bool,
        cx: &mut Context<Self>,
    ) {
        if front && !self.shows_project_of(key) {
            let project = key.project_key().to_workspace_project_id();
            // The store goes there too: the window follows it, and came back from here at its next word.
            self.gx_store_focus_project(&project, cx);
            self.swap_agents_workspace_to_project_id(Some(project), cx);
        }
        // Shown with its project, when the user goes there.
        if !self.shows_project_of(key) {
            return;
        }
        self.hand_over_staged_tabs();
        let known = self.tab_of_failed_start(key);
        let known = known.filter(|tab| self.agents_workspace.pane_id_for_session(*tab).is_some());
        let Some(tab) = known.or_else(|| self.make_tab_for_failed_start(key, front, cx)) else {
            return;
        };
        let title = self
            .failed_start(key)
            .map(|failed| failed.title().to_string());
        let mut sessions = self.agents_workspace.terminal_sessions.iter_mut();
        if let Some(session) = sessions.find(|session| session.id == tab) {
            if let Some(title) = title {
                session.title = title;
            }
            // Nothing is to be started or attached for it.
            session.set_presentation_state_with_startup_eligibility(
                TerminalSessionPresentationState::Mounting,
                false,
            );
        }
        self.failed_start_keeps_its_box(key, cx);
        let pane = self.agents_workspace.pane_id_for_session(tab);
        if let Some(pane) = pane.filter(|_| front) {
            self.agents_workspace.select_tab(pane, tab);
            self.focus_shell_target(ShellFocusTarget::AgentsPane(pane), cx);
            self.scroll_workspace_pane_active_tab(pane);
            self.failed_start_is_in_front(key, cx);
        }
        self.update_active_mode_cef_child_visibility(cx);
        self.persist_shell_layout_state();
        cx.notify();
    }

    /// The message box that was there before the chat was, with what the user typed in it.
    pub(crate) fn box_of_failed_start(&self, key: &SessionKey) -> Option<Entity<NativeChatView>> {
        let staged = self
            .failed_start(key)
            .and_then(|failed| failed.staged_tab());
        if let Some(tab) = staged {
            let project = key.project_key().to_workspace_project_id();
            if self.shows_project_of(key) {
                return self.native_chat_views.get(&tab).cloned();
            }
            let parked = self.parked_agents_chat_runtimes_by_project.get(&project)?;
            return parked.native_views.get(&tab).cloned();
        }
        if !self.shows_project_of(key) {
            return None;
        }
        let view = self
            .native_chat_views
            .get(&self.tab_of_failed_start(key)?)?;
        Some(view.clone())
    }

    /// A box with something in it stays under the card. An empty one is not shown, for nothing
    /// typed there would be sent.
    pub(crate) fn failed_start_keeps_its_box(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let card = self.failed_start(key).map(|failed| failed.card().clone());
        let chat = self.box_of_failed_start(key);
        if let (Some(chat), Some(card)) = (chat, card)
            && !chat.read(cx).is_untouched_draft()
        {
            chat.update(cx, |chat, cx| {
                chat.start_failure = Some(card);
                cx.notify();
            });
            self.failed_start_has_its_box(key);
        }
    }

    /// Whether the tab is of a chat or terminal that was never made, also with its message box.
    pub(crate) fn did_not_start_in_tab(&self, tab: TerminalSessionId) -> bool {
        !self.no_start_failed()
            && self
                .workspace_terminal_session_key(tab)
                .is_some_and(|key| self.failed_start(&key).is_some())
    }

    /// The card that fills the tab: of a start that failed, or of a terminal that could not be
    /// attached. `None` when there is none, or the chat draws it over its message box.
    pub(crate) fn start_failure_in_tab(&self, tab: TerminalSessionId) -> Option<&StartFailurePane> {
        if self.no_start_failed() {
            return None;
        }
        let key = self.workspace_terminal_session_key(tab)?;
        if let Some(failed) = self.failed_start(&key) {
            return Some(failed.pane()).filter(|_| !failed.is_boxed());
        }
        let terminal = self.terminals_not_attached.get(&workspace_key(&key))?;
        let runs = self.agents_gpui_engine_terminals.contains_key(&tab)
            || self.agents_chat_mode_sessions.contains(&tab);
        Some(terminal).filter(|_| !runs)
    }

    fn no_start_failed(&self) -> bool {
        self.terminals_not_attached.is_empty() && self.failed_starts().next().is_none()
    }

    /// Closes the tabs among `tabs` that hold the card of a start that failed, and tells which are
    /// left. None are when one asks first.
    pub(crate) fn close_failed_start_tabs(
        &mut self,
        tabs: Vec<TerminalSessionId>,
        cx: &mut Context<Self>,
    ) -> Vec<TerminalSessionId> {
        let mut rest = Vec::new();
        let mut failed = Vec::new();
        for tab in tabs {
            let key = self.workspace_terminal_session_key(tab);
            match key.filter(|key| self.failed_start(key).is_some()) {
                Some(key) => failed.push(key),
                None => rest.push(tab),
            }
        }
        for key in &failed {
            self.close_failed_start(key, cx);
        }
        if failed.iter().any(|key| self.failed_start(key).is_some()) {
            return Vec::new();
        }
        rest
    }

    /// The terminal of `key`, which is there, could not be attached: its tab says so. `false` when
    /// it has none in sight.
    pub(crate) fn show_terminal_not_attached(
        &mut self,
        key: &GpuiLocalWorkspaceSessionKey,
        words: StartFailureWords,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.local_workspace_session_mappings.get(key).copied() else {
            return false;
        };
        if self.agents_workspace_project_id.as_deref() != Some(key.project_id.as_str())
            || self.agents_gpui_engine_terminals.contains_key(&tab)
            || self.agents_chat_mode_sessions.contains(&tab)
            || self.agents_workspace.pane_id_for_session(tab).is_none()
        {
            return false;
        }
        let of = GpuiWorkspaceTerminalSessionKey::Local(key.clone());
        if let Some(known) = self.terminals_not_attached.get(&of) {
            let card = known.card.clone();
            card.update(cx, |card, cx| card.say(Some(words), cx));
            return true;
        }
        let app = cx.weak_entity();
        let (again, closed) = (key.clone(), key.clone());
        let its = app.clone();
        let try_again = Rc::new(move |_: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = its.update(cx, |app, cx| app.attach_terminal_again(&again, cx));
        });
        let close = Rc::new(move |_: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = app.update(cx, |app, cx| {
                let tab = app.local_workspace_session_mappings.get(&closed).copied();
                let pane = tab.and_then(|tab| app.agents_workspace.pane_id_for_session(tab));
                if let (Some(tab), Some(pane)) = (tab, pane) {
                    app.close_agents_tab(pane, tab, "tabCloseButton", cx);
                }
            });
        });
        let card = StartFailurePane::new(words, try_again, close, cx);
        self.terminals_not_attached.insert(of, card);
        self.request_keyboard_for_tab_in_front(tab);
        cx.notify();
        true
    }

    fn attach_terminal_again(
        &mut self,
        key: &GpuiLocalWorkspaceSessionKey,
        cx: &mut Context<Self>,
    ) {
        let of = GpuiWorkspaceTerminalSessionKey::Local(key.clone());
        let tab = self.local_workspace_session_mappings.get(key).copied();
        let pane = tab.and_then(|tab| self.agents_workspace.pane_id_for_session(tab));
        let (Some(card), Some(pane)) = (self.terminals_not_attached.get(&of), pane) else {
            return;
        };
        card.card.clone().update(cx, |card, cx| card.say(None, cx));
        self.spawn_local_workspace_attach_plan(
            key.clone(),
            GpuiLocalWorkspaceAttachIntent::Attach,
            pane,
            true,
            GpuiLocalWorkspaceAttachOrigin::WakeRecovery,
            cx,
        );
    }

    fn request_keyboard_for_tab_in_front(&mut self, tab: TerminalSessionId) {
        let pane = self.agents_workspace.pane_id_for_session(tab);
        if let Some(pane) = pane
            && self.shell_focus == ShellFocusTarget::AgentsPane(pane)
            && self.agents_workspace.active_session_in_pane(pane) == Some(tab)
        {
            self.request_keyboard_handoff(PendingKeyboardHandoff {
                target: self.shell_focus,
                session_id: Some(tab),
                command_session_id: None,
            });
        }
    }

    /// The session exists now, and goes on in the tab. Whether the user is looking at it. `tab` is
    /// its number in its project, and `typed` what is in its message box.
    pub(crate) fn failed_start_tab_was_made(
        &mut self,
        pending: &SessionKey,
        real: &SessionKey,
        tab: Option<TerminalSessionId>,
        typed: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let shown = self.shows_project_of(pending);
        let mapped = self.unmap_tab_of_start(pending).filter(|_| shown);
        // Its project went off the screen meanwhile, with its tabs.
        let parked = tab.filter(|_| !shown && pending.project_key() == real.project_key());
        if let Some(tab) = parked {
            let project = pending.project_key().to_workspace_project_id();
            let chats = self.parked_agents_chat_runtimes_by_project.get(&project);
            let chat = chats.and_then(|parked| parked.native_views.get(&tab).cloned());
            match chat {
                Some(chat) => chat.update(cx, |chat, _| chat.start_failure = None),
                None => self.box_opens_with(real, typed),
            }
            self.give_parked_tab(pending, tab, real, cx);
            return false;
        }
        let Some(tab) = mapped else {
            self.box_opens_with(real, typed);
            return false;
        };
        // The list may have brought a tab for it already.
        if let Some(other) = self.unmap_tab_of_start(real).filter(|other| *other != tab)
            && let Some(pane) = self.agents_workspace.pane_id_for_session(other)
        {
            self.remove_agents_chat_surface_for_session(other, cx);
            self.agents_workspace.close_tab(pane, other);
        }
        self.map_tab_of_start(real, tab);
        match self.native_chat_views.get(&tab) {
            Some(chat) => chat.update(cx, |chat, cx| {
                chat.start_failure = None;
                cx.notify();
            }),
            None => self.box_opens_with(real, typed),
        }
        // Binds the message box to the session, which sends what was to be sent.
        if self.agents_chat_mode_sessions.contains(&tab) {
            self.reconcile_agents_pane_surfaces(cx);
        }
        self.persist_shell_layout_state();
        cx.notify();
        let pane = self.agents_workspace.focused_pane;
        self.shows_project_of(real)
            && self.agents_workspace.active_session_in_pane(pane) == Some(tab)
    }

    pub(crate) fn close_failed_start_tab(&mut self, key: &SessionKey, cx: &mut Context<Self>) {
        let shown = self.shows_project_of(key);
        let Some(tab) = self.unmap_tab_of_start(key).filter(|_| shown) else {
            return;
        };
        let Some(pane) = self.agents_workspace.pane_id_for_session(tab) else {
            return;
        };
        let in_front = self.shell_focus == ShellFocusTarget::AgentsPane(pane)
            && self.agents_workspace.active_session_in_pane(pane) == Some(tab);
        self.agents_chat_mode_sessions.remove(&tab);
        self.remove_agents_chat_surface_for_session(tab, cx);
        self.agents_workspace.close_tab(pane, tab);
        if in_front {
            let next = ShellFocusTarget::AgentsPane(self.agents_workspace.focused_pane);
            self.focus_shell_target(next, cx);
            self.scroll_workspace_pane_active_tab(self.agents_workspace.focused_pane);
        }
        self.persist_shell_layout_state();
        cx.notify();
    }
}
