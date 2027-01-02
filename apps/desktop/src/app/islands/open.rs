//! What opening a session does while the window shows Islands: the strip goes to it where it is open,
//! or it opens in its lane beside what is open there, as its chat or its terminal. Everything
//! that opens a session (a sidebar row, a notification, Quick Access, `ghostex focus`, one just
//! created) ends here instead of in a tab of today's window.

use ghostex_gx_core::{
    MachineId, SessionKey, is_pending_session_id,
    session_chat_view_unavailable_showing_cloud_pages, session_claude_cloud_page,
};
use ghostex_islands_core::{Action, Content, ContentId, ContentKind};
use gpui::{Context, Entity};
use serde_json::json;

use super::chats::{News, content_id, shell_id, workspace_key, workspace_project_id};
use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;
use crate::app::helpers::{GpuiRemoteAttachSessionReference, gpui_sidebar_agent_icon};
use crate::app::model::{
    GpuiBrowserRendererOpenReuse, GpuiLocalWorkspaceAttachIntent, GpuiPreferredAgentInterface,
    GpuiSidebarOpenBrowserUrlMessage, GpuiSidebarWorkspaceTerminalFocusMessage, TerminalSessionId,
};
use crate::app::native_chat::state::{NativeChatView, PendingDraftSend};
use crate::app::row_open::RowOpen;
use crate::app::session_chat_surfaces::session_chat_agent_for_icon;

impl GhostexGpuiApp {
    /// Takes a request to show a local session. `false` when this window shows today's window,
    /// which then opens it.
    pub(crate) fn islands_take_workspace_focus(
        &mut self,
        message: &GpuiSidebarWorkspaceTerminalFocusMessage,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.islands_on() {
            return false;
        }
        // The strip brings back its own sessions.
        if message.startup_restore {
            return true;
        }
        let session = SessionKey {
            machine: MachineId::Local,
            project_id: message.project_id.clone(),
            session_id: message.session_id.clone(),
        };
        let wants = self.wanted_view(&session, message.preferred_interface);
        // The one who asked already shows it as running (`gx_store_focus_local_session`).
        let intent = GpuiLocalWorkspaceAttachIntent::Attach.for_focus(message);
        let Some(opened) = self.islands_open_with_intent(session, wants, intent, cx) else {
            return true;
        };
        if message.force_remount {
            self.remount_island_terminal(shell_id(opened.id), cx);
        }
        // A terminal wakes its session as it attaches.
        if message.wake_sleeping && opened.kind == ContentKind::Chat {
            let params = json!({
                "projectId": message.project_id,
                "reason": "gpui-sidebar",
                "workspaceRestore": message.keep_sleeping,
                "sessionId": message.session_id,
            });
            cx.spawn(async move |_, _| {
                if let Err(error) = gx_rpc(None, "/api/wakeSession", params).await {
                    log::warn!("waking the chat of a new island failed: {error:?}");
                }
            })
            .detach();
        }
        true
    }

    /// The same for a session of another computer, whose terminal always wakes when it is opened.
    pub(crate) fn islands_take_remote_session(
        &mut self,
        session: &GpuiRemoteAttachSessionReference,
        preferred: GpuiPreferredAgentInterface,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.islands_on() {
            return false;
        }
        let session = SessionKey::remote(
            session.remote_machine_id.as_str(),
            session.project_id.as_str(),
            session.session_id.as_str(),
        );
        let wants = self.wanted_view(&session, preferred);
        self.islands_open(session, wants, true, cx);
        true
    }

    /// The view an open asks for; `None` for the one the session's agent opens in. One that said
    /// so before it had the session (session_chat_launch.rs) goes before what the request says.
    fn wanted_view(
        &mut self,
        session: &SessionKey,
        asked: GpuiPreferredAgentInterface,
    ) -> Option<GpuiPreferredAgentInterface> {
        let key = workspace_key(session);
        let chat = self.pending_agents_chat_launch_intents.remove(&key);
        if self.pending_agents_chat_launch_follow_view.remove(&key) {
            return None;
        }
        Some(if chat {
            GpuiPreferredAgentInterface::Chat
        } else {
            asked
        })
    }

    /// Opens a session in the strip and gives it the keyboard. One that is open already stays the
    /// chat or the terminal it is. Returns how it is there, if it is.
    pub(super) fn islands_open(
        &mut self,
        session: SessionKey,
        wants: Option<GpuiPreferredAgentInterface>,
        wake: bool,
        cx: &mut Context<Self>,
    ) -> Option<Content> {
        let intent = if wake {
            GpuiLocalWorkspaceAttachIntent::Wake
        } else {
            GpuiLocalWorkspaceAttachIntent::Attach
        };
        self.islands_open_with_intent(session, wants, intent, cx)
    }

    fn islands_open_with_intent(
        &mut self,
        session: SessionKey,
        wants: Option<GpuiPreferredAgentInterface>,
        intent: GpuiLocalWorkspaceAttachIntent,
        cx: &mut Context<Self>,
    ) -> Option<Content> {
        let wake = intent != GpuiLocalWorkspaceAttachIntent::Attach;
        let asked = self.take_row_open(&session);
        self.islands_user_opened(&session);
        if is_pending_session_id(&session.session_id) && self.failed_start(&session).is_none() {
            self.islands_wait_for_row(&session, asked, cx);
            return None;
        }
        if self.session_popups.containing(&session).is_some() && self.pops_out_now(&session) {
            self.islands_follow_popups(cx);
        }
        let open = self.islands.contents.id_of(&session);
        let open = open.and_then(|id| self.island_content(id, cx));
        if let Some(popped) = open.filter(|content| self.is_popped_out(content.id)) {
            self.session_popup_bring_forward_for_row(&session.to_sidebar_session_id(), cx);
            if wake && popped.kind == ContentKind::Terminal {
                self.wake_island_terminal_with_intent(shell_id(popped.id), intent, cx);
            }
            // The click selected its row; the strip still shows what it had.
            self.islands_focus_moved(cx);
            return Some(popped);
        }
        let Some(kind) = open
            .map(|content| content.kind)
            .or_else(|| self.island_kind(&session, wants))
        else {
            self.islands_pick_ended(Some(&session), cx);
            self.islands_open_cloud_chat(&session, cx);
            return None;
        };
        self.islands_uncover();
        let stage = self.islands_stage(cx);
        let content = self.island_opened(session.clone(), kind);
        // CDXC:Drafts 2026-12-28 WHY:
        // An island has no Agents tab, so the Chat launch intent that claims a new chat's first text never runs for it: a chat that a card started with text opened with an empty box. The island asks itself when it opens. A chat that is no draft any more has outlived that text.
        if open.is_none() && kind == ContentKind::Chat {
            let row = self.gx_store.core.presentation().session(&session);
            if row.is_none_or(|row| row.is_draft) {
                self.request_session_chat_launch_draft(shell_id(content.id), cx);
            }
        }
        let waited = self.island_gives_place(&session);
        let waited = waited.filter(|_| open.is_none());
        if let Some(pane) = waited {
            self.island_is_now(pane, content, session.clone(), cx);
        }
        let first = stage.read(cx).scene.lanes.list().is_empty();
        if first && self.gx_store_chat_is_unused(&session) == Some(true) {
            self.islands.lanes.message_boxes.insert(content.id);
        }
        let (row, order) = self.islands_row_for(&session, Some(content.id), cx);
        let over = match asked.filter(|_| waited.is_none()) {
            Some(RowOpen::InPlace) => self.islands_chats_by_use(cx),
            Some(RowOpen::Beside) | None => Vec::new(),
        };
        stage.update(cx, |stage, cx| {
            stage.open_content(content, &row, &order, &over, cx)
        });
        if wake && kind == ContentKind::Terminal {
            self.ensure_island_terminal(content.id, cx);
            self.wake_island_terminal_with_intent(shell_id(content.id), intent, cx);
        }
        self.islands_reconcile(cx);
        // The one who asked wants to type there, also when it had the focus all along.
        if self.islands.focused == Some(content.id) {
            self.islands_focus_moved(cx);
        }
        // Also when a swipe had been here before, so that the focus did not move.
        self.gx_store_update_sidebar_list(cx);
        Some(content)
    }

    /// Opens a side chat, or goes to it, as a pane of its own right of its main chat.
    ///
    /// CDXC:SideChats 2026-12-28 WHY:
    /// Flow opened Classic's side panel view of side chats as a pane. That view draws the tab Classic has on screen, which is none while Flow shows, so the pane stayed empty. In Flow every chat is a pane, and a side chat is one too.
    pub(crate) fn islands_open_side_chat(
        &mut self,
        side_chat: SessionKey,
        main: Option<SessionKey>,
        cx: &mut Context<Self>,
    ) {
        let open = self.islands.contents.id_of(&side_chat);
        if open.and_then(|id| self.island_content(id, cx)).is_none() {
            let main = main.or_else(|| self.gx_store_main_chat_of(&side_chat));
            let main = main.and_then(|main| self.islands.contents.id_of(&main));
            let content = self.island_opened(side_chat.clone(), ContentKind::Chat);
            if let Some(main) = main {
                self.islands.contents.came_from(content.id, main);
                if !self.is_popped_out(main) {
                    let stage = self.islands_stage(cx);
                    stage.update(cx, |stage, cx| {
                        stage.open_beside(content, Some(main), true, cx)
                    });
                }
            }
        }
        let chat = Some(GpuiPreferredAgentInterface::Chat);
        self.islands_open(side_chat, chat, true, cx);
    }

    /// The side chat was deleted: its pane closes at once, before the lists say so.
    pub(crate) fn islands_close_side_chat(
        &mut self,
        side_chat: &SessionKey,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.islands.contents.id_of(side_chat) {
            self.islands_take_news(News::gone(id), cx);
        }
    }

    /// The chats open in the strips, the one used last first: what a click in the sidebar opens a
    /// session in the place of. An agent's session is one in its terminal too; it goes on running
    /// like any chat that is closed here. A plain terminal is none: closing it would end it.
    pub(super) fn islands_chats_by_use(&self, cx: &gpui::App) -> Vec<ContentId> {
        let Some(stage) = self.islands.stage.as_ref() else {
            return Vec::new();
        };
        let lanes = &stage.read(cx).scene.lanes;
        let is_chat = |content: &Content| match content.kind {
            ContentKind::Chat => true,
            ContentKind::Terminal => self.island_agent_icon(shell_id(content.id)).is_some(),
            ContentKind::Page | ContentKind::View => false,
        };
        // The card of one that did not start stays until it is closed.
        let is_chat =
            |content: &Content| is_chat(content) && !self.island_is_failed_start(content.id);
        let mut chats: Vec<_> = lanes.contents().filter(is_chat).map(|c| c.id).collect();
        // After a start nothing was used yet, and each strip stands at the island it was left at.
        let left_at = lanes.contents_in_front();
        let used = &self.islands.by_use;
        chats.sort_by_key(|id| {
            let last = used.iter().position(|used| used == id);
            (std::cmp::Reverse(last), !left_at.contains(id))
        });
        chats
    }

    /// Opens a Claude cloud session that runs on claude.ai: its page, signed in as its account
    /// (`claude_cloud_tab_profile`), in the strip of its project. `false` for any other session.
    ///
    /// CDXC:Islands 2026-12-25 SEE-ALSO:
    /// Classic shows the page in the chat's own pane (app/claude_cloud_chat_page.rs, the user's decision on `session_claude_cloud_page` in packages/gx-core/src/claude_cloud.rs). In the strip it is a page like any other.
    pub(crate) fn islands_open_cloud_chat(
        &mut self,
        session: &SessionKey,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(url) = session_claude_cloud_page(&self.gx_store.core, session) else {
            return false;
        };
        let page = GpuiSidebarOpenBrowserUrlMessage {
            url,
            reuse: GpuiBrowserRendererOpenReuse::Exact,
            from_quick_header: false,
            project_id: None,
        };
        self.islands_open_session_link(&page, session, cx)
    }

    /// The session's id in the strip, given to it now if it has none.
    pub(super) fn island_opened(&mut self, session: SessionKey, kind: ContentKind) -> Content {
        let listed = self.gx_store.core.presentation().session(&session);
        let listed = listed.is_some();
        self.take_back_finishing(&session);
        self.islands.contents.opened(session, kind, listed)
    }

    /// How the strip has it open, or a popup has it from there.
    pub(super) fn island_content(&self, id: ContentId, cx: &gpui::App) -> Option<Content> {
        if let Some(popped) = self.islands.popped.get(&id) {
            let kind = popped.kind;
            return Some(Content { id, kind });
        }
        let stage = self.islands.stage.as_ref()?.read(cx);
        stage
            .scene
            .lanes
            .contents()
            .find(|content| content.id == id)
    }

    pub(crate) fn island_shows_chat(&self, shell: TerminalSessionId, cx: &gpui::App) -> bool {
        content_id(shell)
            .and_then(|id| self.island_content(id, cx))
            .is_some_and(|content| content.kind == ContentKind::Chat)
    }

    /// Whether a session opens as its chat or as its terminal; `None` when its chat is a claude.ai
    /// page (`islands_open_cloud_chat`). One the lists do not have yet was made a moment ago; it is
    /// looked at again when they do (`islands_news`).
    pub(super) fn island_kind(
        &self,
        session: &SessionKey,
        wants: Option<GpuiPreferredAgentInterface>,
    ) -> Option<ContentKind> {
        let row = self.gx_store.core.presentation().session(session);
        let agents = || self.gx_store_row_preferred_interface(session);
        let wants = wants.or_else(agents).unwrap_or_default();
        let terminal = match row {
            None => wants == GpuiPreferredAgentInterface::Terminal,
            Some(_) if session_claude_cloud_page(&self.gx_store.core, session).is_some() => {
                return None;
            }
            // Its first message starts it, and that is typed in the chat.
            Some(row) if row.claude_cloud.is_some() => false,
            Some(row) if row.side_chat_parent_session_id.is_some() => false,
            Some(row) if row.non_cli_mode || row.is_draft => {
                session_chat_view_unavailable_showing_cloud_pages(&self.gx_store.core, session)
            }
            Some(_) => {
                wants == GpuiPreferredAgentInterface::Terminal
                    || self.session_chat_agent(session).is_none()
            }
        };
        Some(if terminal {
            ContentKind::Terminal
        } else {
            ContentKind::Chat
        })
    }

    /// The agent whose chat Ghostex can show for this session, if there is one.
    pub(super) fn session_chat_agent(&self, session: &SessionKey) -> Option<&'static str> {
        let core = &self.gx_store.core;
        let row = core.presentation().session(session)?;
        if session_chat_view_unavailable_showing_cloud_pages(core, session) {
            return None;
        }
        gpui_sidebar_agent_icon(row.agent_icon.as_deref().or(row.agent_id.as_deref()))
            .and_then(session_chat_agent_for_icon)
    }

    /// The same island goes on with the session's terminal instead of its chat, or back.
    pub(crate) fn islands_switch_view(&mut self, shell: TerminalSessionId, cx: &mut Context<Self>) {
        let content = content_id(shell).and_then(|id| self.island_content(id, cx));
        let Some(Content { id, kind }) = content else {
            return;
        };
        let Some(session) = self.islands.contents.key(id).cloned() else {
            return;
        };
        let kind = match kind {
            ContentKind::Terminal if self.session_chat_agent(&session).is_none() => return,
            ContentKind::Terminal => ContentKind::Chat,
            _ => {
                // A linked computer shares its chats only.
                if let Some(machine) = session.machine.remote_id()
                    && self.offer_link_access(machine, cx)
                {
                    return;
                }
                ContentKind::Terminal
            }
        };
        self.islands_show_as(Content { id, kind }, cx);
    }

    /// Closes an island or a tab. What only has a terminal ends with it, as with a tab of today's
    /// window and with the same question first, and a page is gone; a session that has a chat goes
    /// on, whichever view of it was open.
    pub(super) fn islands_close(
        &mut self,
        close: Action,
        source: &'static str,
        cx: &mut Context<Self>,
    ) {
        let stage = self.islands_stage(cx);
        let closing = stage.read(cx).closing(close);
        if closing
            .iter()
            .any(|content| self.island_is_failed_start(content.id))
        {
            if self.islands_close_failed_starts(&closing, cx) {
                self.islands_close(close, source, cx);
            }
            return;
        }
        let waiting: Vec<_> = closing.iter().map(|content| content.id).collect();
        let pages = closing
            .iter()
            .filter_map(|content| {
                let page = self.islands.contents.page(content.id)?;
                Some((content.id, page.clone()))
            })
            .collect::<Vec<_>>();
        // For Reopen tab.
        let lanes = &stage.read(cx).scene.lanes;
        let left_of = |id: &ContentId| {
            let at = lanes.place(*id)?;
            let tabs = &lanes.tile(at.tile)?.tabs;
            Some(tabs.get(at.tab.checked_sub(1)?)?.content.id)
        };
        let behind: Vec<_> = pages.iter().map(|(id, _)| left_of(id)).collect();
        let (ended, ends): (Vec<_>, Vec<_>) = closing
            .into_iter()
            .filter(|content| content.kind == ContentKind::Terminal)
            .filter_map(|content| {
                let session = self.islands.contents.key(content.id)?.clone();
                Some((content.id, session))
            })
            .filter(|(_, session)| self.session_chat_agent(session).is_none())
            .unzip();
        if !ends.is_empty()
            && self.gx_store_ask_before_close(
                &ends,
                Box::new(move |app, cx| app.islands_close(close, source, cx)),
                cx,
            )
        {
            return;
        }
        for pane in waiting {
            self.island_pick_was_closed(pane, cx);
        }
        let focused = self.islands.focused;
        let closed = pages.iter().find(|(id, _)| Some(*id) == focused);
        let back = closed.and_then(|(id, _)| self.islands.contents.from(*id));
        self.islands_remember(&ended, cx, |_, cx| {
            stage.update(cx, |stage, cx| {
                stage.act(close, cx);
                if let Some(back) = back {
                    stage.go_back_to(back, cx);
                }
            });
        });
        // The keyboard and the sidebar are at the next island before the row goes.
        self.islands_reconcile(cx);
        for ((_, page), behind) in pages.into_iter().zip(behind) {
            self.close_island_page_tab(&page, cx);
            if let Some(behind) = behind {
                self.browser_closed_tabs
                    .note_pane(&page.project, page.tab, behind);
            }
        }
        for session in ends {
            let project = workspace_project_id(&session);
            let request = json!({
                "action": "close",
                "closeSource": source,
                "projectId": project,
                "sessionId": session.session_id,
                "skipReplacementFallback": true,
            });
            self.gx_store_run_tab_lifecycle_request(&request, cx);
        }
    }

    pub(super) fn islands_show_as(&mut self, content: Content, cx: &mut Context<Self>) {
        let Some(stage) = self.islands.stage.clone() else {
            return;
        };
        match self.islands.popped.get_mut(&content.id) {
            Some(popped) => popped.kind = content.kind,
            None => stage.update(cx, |stage, cx| {
                stage.replace_content(content.id, content, cx)
            }),
        }
        self.islands_reconcile(cx);
        if self.islands.focused == Some(content.id) {
            self.islands_focus_moved(cx);
        }
    }

    /// The island whose live chat is `view`.
    pub(crate) fn island_of_chat(&self, view: &Entity<NativeChatView>) -> Option<ContentId> {
        let chats = self.islands.chats.iter().map(|(id, chat)| (*id, chat));
        chats
            .chain(self.islands.finishing.iter())
            .find_map(|(id, chat)| (chat.view() == view).then_some(id))
    }

    /// A draft moved to another project or computer as it was sent: the same island goes on as the
    /// session it became, with the message already on screen (`follow_moved_draft_chat`).
    pub(crate) fn islands_follow_moved_draft(
        &mut self,
        island: ContentId,
        view: Entity<NativeChatView>,
        send: PendingDraftSend,
        session: SessionKey,
        cx: &mut Context<Self>,
    ) {
        if self.island_is_finishing(shell_id(island)) {
            self.finishing_draft_moved(island, view, send, session, cx);
            return;
        }
        let chat = self.island_opened(session.clone(), ContentKind::Chat);
        let shell_session_id = shell_id(chat.id);
        let config = self.island_chat_config(&session, shell_session_id, cx);
        view.update(cx, |view, cx| {
            view.rebind_moved_session(config, Some(send.submission), cx);
        });
        self.islands.chats.remove(&island);
        self.islands.finishing.take(island);
        self.host_island_chat(chat.id, &session, view, cx);
        self.refresh_session_chat_runtime_endpoints(false, cx);
        self.island_is_now(island, chat, session, cx);
        // It belongs to the strip of its new project, and the view goes along.
        self.islands_follow_lanes(cx);
    }

    /// The session of an island is `session` now, in another project or on another computer. The
    /// island stays where it is and shows it afresh, instead of closing while another one takes its
    /// place.
    pub(super) fn islands_go_on_as(
        &mut self,
        island: ContentId,
        session: SessionKey,
        cx: &mut Context<Self>,
    ) {
        let stage = self.islands_stage(cx);
        // It is open already, as when the user got to it first.
        if self.islands.contents.id_of(&session).is_some() {
            stage.update(cx, |stage, cx| stage.remove_contents(&[island], cx));
            self.popped_out_ended(island, cx);
            return;
        }
        let lanes = &stage.read(cx).scene.lanes;
        let shown = lanes.contents().find(|content| content.id == island);
        let popped = self.islands.popped.get(&island).map(|popped| popped.kind);
        let Some(kind) = shown.map(|content| content.kind).or(popped) else {
            return;
        };
        let now = self.island_opened(session.clone(), kind);
        self.island_is_now(island, now, session, cx);
        // It belongs to the strip of its new project, and the view goes along.
        self.islands_follow_lanes(cx);
    }

    /// The first message of the draft in this island made a worktree: the island goes on as the
    /// session there. The one who asks opens that session right after, which goes to it.
    ///
    /// CDXC:Worktrees 2026-12-26 WHY: opened as any other session it came in as a second pane while
    /// the draft's closed, and the message the user had just sent slid away and came back.
    /// Returns `false` when that chat is out of sight by now, and nothing is to be opened.
    pub(crate) fn islands_go_on_in_place(
        &mut self,
        draft: TerminalSessionId,
        row_id: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.islands_on() && self.island_is_finishing(draft) {
            return false;
        }
        let island = content_id(draft).filter(|id| self.island_content(*id, cx).is_some());
        let session = SessionKey::parse_sidebar_session_id(row_id);
        if let (true, Some(island), Some(session)) = (self.islands_on(), island, session) {
            self.islands_go_on_as(island, session, cx);
        }
        true
    }

    pub(super) fn island_is_now(
        &mut self,
        island: ContentId,
        chat: Content,
        session: SessionKey,
        cx: &mut Context<Self>,
    ) {
        let stage = self.islands_stage(cx);
        let was = self.islands.contents.key(island);
        if was.is_some() && self.islands.opened.as_ref() == was {
            self.islands.opened = Some(session.clone());
        }
        if let Some(popped) = self.islands.popped.remove(&island) {
            if let Some(draft) = self.islands.contents.key(island).cloned() {
                self.session_popup_goes_on_as(&draft, session, cx);
            }
            self.islands.popped.insert(chat.id, popped);
        }
        stage.update(cx, |stage, cx| stage.replace_content(island, chat, cx));
        self.islands_reconcile(cx);
    }
}
