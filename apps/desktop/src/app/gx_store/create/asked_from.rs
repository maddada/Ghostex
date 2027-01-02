//! Whether the user is still where they asked for a new chat once it is there: only then it opens.
//! A chat takes a moment to be made, on another computer or in a worktree of its own much longer,
//! and by then the user may be reading or typing somewhere else.
//!
//! CDXC:FocusRouting 2026-12-28 DECISION:
//! User, on a new chat that gets ready while they are somewhere else: "You don't need to bring me back or put a blue dot on it or show toast. Since I sent message in that thread to create the worktree then blue dot should automatically when that session finishes". So the window stays where it is, nothing is announced, and the row gets its dot only once the chat has answered. The same in Flow and Classic, however the chat was made. A chat that is there at once after the click still opens.
//!
//! SEE-ALSO: focus_created.rs (the one opener, which asks here), apps/desktop/src/app/session_chat_fork_branches.rs (a chat that moves into its worktree).

use std::time::Duration;
use web_time::Instant;

use ghostex_gx_core::navigation_history::{NavigationHistoryEntry, sidebar_navigation_entry};
use ghostex_gx_core::{SessionKey, is_pending_session_id};

use crate::GhostexGpuiApp;
use crate::app::model::ShellFocusTarget;

/// A chat that is there this soon after it was asked for opens also when a key was pressed
/// meanwhile: who presses New session and starts to type means the new chat.
const AT_ONCE: Duration = Duration::from_secs(2);

/// Where the user was when they asked for a chat.
#[derive(Clone, Debug)]
pub(crate) struct AskedFrom {
    at: Instant,
    /// The chat, page or view they were on. More than one once another new chat opened from there
    /// by itself: they did not leave.
    stops: Vec<Option<String>>,
    page: Option<Page>,
    beside: Option<ShellFocusTarget>,
    /// They clicked away from the row that stands for the chat.
    left: bool,
    /// Their keys went to the chat they asked from, not to the new one. Off for a chat that takes
    /// the place of the one they are typing in.
    typing_stays: bool,
}

/// The page itself, or `None` for Flow's Inbox.
#[cfg(not(ghostex_web))]
type Page = Option<crate::app::claude_web::TakeoverPage>;
#[cfg(ghostex_web)]
type Page = std::convert::Infallible;

impl AskedFrom {
    /// The new chat takes the place of the one they are in, so what they type there is for it.
    pub(crate) fn in_its_place(mut self) -> Self {
        self.typing_stays = false;
        self
    }
}

fn stop_of(session: &SessionKey) -> String {
    NavigationHistoryEntry {
        project_id: session.project_key().to_workspace_project_id(),
        session_id: Some(session.to_sidebar_session_id()),
        ..Default::default()
    }
    .key()
}

impl GhostexGpuiApp {
    /// Where the user is now. Taken when they ask, before anything is awaited.
    pub(crate) fn gx_store_asked_from(&self) -> AskedFrom {
        AskedFrom {
            at: Instant::now(),
            stops: vec![self.users_stop()],
            page: self.page_in_front(),
            beside: self.focus_beside_the_chats(),
            left: false,
            typing_stays: true,
        }
    }

    /// The same for a chat whose row was shown at once: from when the row was, or was clicked last.
    /// Asked before the row becomes the chat's own (`gx_store_finish_pending_create`).
    pub(crate) fn gx_store_asked_for_row(
        &self,
        pending: Option<&SessionKey>,
        asked: AskedFrom,
    ) -> AskedFrom {
        let creates = &self.gx_store.create.pending_creates;
        let entry = pending.and_then(|key| creates.iter().find(|entry| entry.key == *key));
        let Some(entry) = entry else {
            return asked;
        };
        let mut from = entry.asked.clone();
        from.typing_stays &= asked.typing_stays;
        // Classic goes to the row in the click, so the user is on it until they go elsewhere. A row
        // that waited too long is gone by itself.
        if entry.selected
            && !self.flow_is_on()
            && entry.expires_at_ms > super::super::host::now_ms()
        {
            let on = self.gx_store.core.pending_focus();
            from.left = on != Some(&entry.key);
            if !from.left {
                from.stops.push(self.users_stop());
            }
        }
        from
    }

    /// The user clicked the row that stands for a chat on its way: that is where they want to be.
    pub(crate) fn gx_store_waiting_row_clicked(&mut self, row: &SessionKey) {
        if !is_pending_session_id(&row.session_id) {
            return;
        }
        let asked = self.gx_store_asked_from();
        let creates = &mut self.gx_store.create.pending_creates;
        if let Some(entry) = creates.iter_mut().find(|entry| entry.key == *row) {
            entry.asked = asked;
            entry.selected = true;
        }
    }

    /// Whether `created`, which they asked for, opens now.
    pub(crate) fn gx_store_still_where_asked(
        &self,
        asked: &AskedFrom,
        created: &SessionKey,
    ) -> bool {
        self.still_where_asked(asked, Some(created))
    }

    /// The same before there is a session.
    pub(crate) fn gx_store_still_there(&self, asked: &AskedFrom) -> bool {
        self.still_where_asked(asked, None)
    }

    /// The chat they were on ended by itself and another one is in front: they did not leave.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn gx_store_moved_by_itself(&self, asked: &mut AskedFrom) {
        asked.stops.push(self.users_stop());
    }

    fn still_where_asked(&self, asked: &AskedFrom, created: Option<&SessionKey>) -> bool {
        // They clicked a terminal since, which opens once its computer is connected.
        if self.row_waits_since(asked.at) {
            return false;
        }
        let page = self.page_in_front();
        if page.is_some() && page != asked.page {
            return false;
        }
        let beside = self.focus_beside_the_chats();
        if beside.is_some() && beside != asked.beside {
            return false;
        }
        // Its waiting tab may be in front already, with a website beside it that they type in.
        if typing_in_page() && typed_since(asked.at) {
            return false;
        }
        let shown = self.gx_store.core.focus().focused_session.as_ref();
        if created.is_some_and(|new| shown == Some(new) || self.new_chats_tab_in_front(new)) {
            return true;
        }
        let stop = self.users_stop();
        let on_its_row = created.is_some_and(|new| stop == Some(stop_of(new)));
        if asked.left || !on_its_row && !asked.stops.contains(&stop) {
            return false;
        }
        !(asked.typing_stays && asked.at.elapsed() > AT_ONCE && typed_since(asked.at))
    }

    /// Whether the user is on the chat with this shell id, with nothing in front of it. For a chat
    /// that goes on as another one.
    #[cfg(not(ghostex_web))]
    pub(crate) fn gx_store_user_is_on_chat(
        &self,
        shell: crate::TerminalSessionId,
        cx: &gpui::App,
    ) -> bool {
        let key = self.workspace_terminal_key_for_shell_session(shell);
        let is_it = |session: &SessionKey| {
            key.as_ref() == Some(&crate::app::islands::workspace_key(session))
        };
        let active = cx.active_window();
        let popup = self
            .session_popups
            .iter()
            .find(|popup| Some(popup.window) == active);
        if let Some(popup) = popup {
            return popup.active_key().as_ref().is_some_and(is_it);
        }
        if self.page_in_front().is_some() {
            return false;
        }
        // A website beside it has the keys, and `shell_focus` may still say the chat.
        if typing_in_page() {
            return false;
        }
        if self.islands_on() {
            return self.islands_focused_session().is_some_and(is_it);
        }
        // The keys may go to the side panel beside it: they still have the chat in front of them.
        // While they type there it stays: going along takes the panel and the keys away.
        if self.focus_beside_the_chats().is_some() {
            if self.side_panel_chat_key_for_shell_session(shell).is_some() {
                return true;
            }
            if self.types_beside_the_chats() {
                return false;
            }
        }
        let workspace = &self.agents_workspace;
        workspace.active_session_in_pane(workspace.focused_pane) == Some(shell)
            && self.agents_workspace_visible()
    }

    /// The browser build is for tests and shows one chat, which it asks about where it opens one
    /// (apps/gpui-web/src/app/chat_host.rs).
    #[cfg(ghostex_web)]
    pub(crate) fn gx_store_user_is_on_chat(
        &self,
        _shell: crate::TerminalSessionId,
        _cx: &gpui::App,
    ) -> bool {
        true
    }

    /// `created` opens by itself: who waits for another new chat where it was did not leave.
    pub(crate) fn gx_store_opens_where_asked(&mut self, asked: &AskedFrom, created: &SessionKey) {
        let classic = !self.flow_is_on();
        let on = self.gx_store.core.pending_focus().cloned();
        for entry in &mut self.gx_store.create.pending_creates {
            let waits_there = match classic && entry.selected {
                true => on.as_ref() == Some(&entry.key),
                false => entry.asked.stops.iter().any(|at| asked.stops.contains(at)),
            };
            if waits_there {
                entry.selected = false;
                entry.asked.stops.push(Some(stop_of(created)));
            }
        }
    }

    /// The pane they were on at `asked` made room for what they picked in it (an empty pane of
    /// Flow), which is still on its way: they did not leave.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn gx_store_pane_made_room(&mut self, asked: &AskedFrom) {
        let now = self.users_stop();
        for entry in &mut self.gx_store.create.pending_creates {
            if entry.asked.stops.iter().any(|at| asked.stops.contains(at)) {
                entry.asked.stops.push(now.clone());
            }
        }
    }

    fn users_stop(&self) -> Option<String> {
        #[cfg(not(ghostex_web))]
        if self.islands_on() {
            let stop = self.islands_navigation_stop().map(|stop| stop.key());
            return stop.or_else(|| self.islands_empty_stop());
        }
        let model = self.gx_store.sidebar_list.model();
        sidebar_navigation_entry(model, self.gx_store.core.focus()).map(|stop| stop.key())
    }

    fn flow_is_on(&self) -> bool {
        #[cfg(not(ghostex_web))]
        return self.islands_on();
        #[cfg(ghostex_web)]
        return false;
    }

    /// The Inbox, Usage, Claude's page and the like, in the place of the chats.
    fn page_in_front(&self) -> Option<Page> {
        #[cfg(not(ghostex_web))]
        {
            let page = self.takeover_page_on();
            (page.is_some() || self.islands_on() && self.islands_covered()).then_some(page)
        }
        #[cfg(ghostex_web)]
        None
    }

    /// Classic's side panel or Commands pane, while the keys go there.
    fn focus_beside_the_chats(&self) -> Option<ShellFocusTarget> {
        #[cfg(not(ghostex_web))]
        let on_chats =
            self.islands_on() || matches!(self.shell_focus, ShellFocusTarget::AgentsPane(_));
        #[cfg(ghostex_web)]
        let on_chats = self.shell_focus == ShellFocusTarget::Page;
        (!on_chats).then_some(self.shell_focus)
    }

    /// A key a moment ago, since the keys go there. The Enter that sent the message came before.
    #[cfg(not(ghostex_web))]
    fn types_beside_the_chats(&self) -> bool {
        use crate::app::voice_agent::typing::{USER_TYPING_WINDOW, composing_text};
        let recently = Instant::now().checked_sub(USER_TYPING_WINDOW);
        let since = recently.map_or(self.shell_focus_since, |at| at.max(self.shell_focus_since));
        typed_since(since) || composing_text()
    }

    /// Classic shows the new chat's own message box from the click on
    /// (sidebar_agent_launch_placeholder.rs).
    fn new_chats_tab_in_front(&self, created: &SessionKey) -> bool {
        #[cfg(not(ghostex_web))]
        return !self.islands_on() && self.agent_launch_placeholder_in_front(created);
        #[cfg(ghostex_web)]
        {
            let _ = created;
            false
        }
    }
}

#[cfg(not(ghostex_web))]
fn typed_since(at: Instant) -> bool {
    crate::app::voice_agent::typing::typed_since(at)
}

#[cfg(not(ghostex_web))]
fn typing_in_page() -> bool {
    crate::app::voice_agent::typing::typing_in_page()
}

/// The page does not watch its keys.
#[cfg(ghostex_web)]
fn typing_in_page() -> bool {
    false
}

#[cfg(ghostex_web)]
fn typed_since(_at: Instant) -> bool {
    false
}
