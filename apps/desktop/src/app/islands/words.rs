//! Where words meant for a chat go while Ghostex Flow is on screen: notes from Files, Changes and web
//! pages (app/docs_annotation_feedback.rs) and Files' Reference in Session.
//!
//! CDXC:Islands 2026-12-25 WHY:
//! Both asked for the chat last clicked in Classic, which is behind Flow and can be another one, even of another project, so the words waited in a chat nobody saw. In Flow they go to the chat the user is in or was in last in the strip on screen, as long as it works in the project the strip's views show; else to the one the page or view was opened from, else to the nearest on screen. A chat that is out of sight and that the user was not in is never picked: with none left the caller says so.

use ghostex_gx_core::{ProjectKey, SessionKey};
use ghostex_islands_core::{ContentId, ContentKind, Lane};
use gpui::{App, Context, Entity};

use super::chats::{content_id, shell_id};
use super::pages::PageKey;
use super::stage::IslandsStage;
use crate::app::element::cef_surface::CefSurface;
use crate::app::model::{BrowserRuntimeOwner, ProjectWorkareaCefSurfaceSlotKey};
use crate::{GhostexGpuiApp, TerminalSessionId};

/// What takes the words that go to an island.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IslandWords {
    Chat,
    Terminal,
}

/// A website or view that keeps its own project, which notes were written on.
///
/// CDXC:Islands 2026-12-25 WHY:
/// Such a pane can be in the strip of another project, and its notes went to the chat in front there, which works on something else. They go to a chat of the pane's own project: the one it was opened from, else the one the user was with last, in whichever strip that is. In its own project's strip, which its worktrees share, they go to the chat in front like all others.
pub(crate) struct NotedPage {
    project: ProjectKey,
    /// What its project is called in a sentence.
    pub(crate) project_name: String,
    pane: Option<ContentId>,
}

impl GhostexGpuiApp {
    /// The website in the Browser tab `target` names, when it is in the strip of another project.
    pub(crate) fn noted_website(&self, target: uuid::Uuid, cx: &App) -> Option<NotedPage> {
        let (tab, owner) = self.browser_tab_of_notification(target)?;
        let project = match owner {
            BrowserRuntimeOwner::Live => self.browser_tabs_project_id.clone()?,
            BrowserRuntimeOwner::Parked(project) => project,
        };
        let page = PageKey { project, tab };
        let pane = self.islands.contents.id_of_page(&page);
        self.noted_page(&page.project, pane, cx)
    }

    /// The same for a view whose page is `surface`.
    pub(crate) fn noted_view(
        &self,
        slot: ProjectWorkareaCefSurfaceSlotKey,
        surface: &Entity<CefSurface>,
        cx: &App,
    ) -> Option<NotedPage> {
        let scope = self.view_scope_where(slot, |page| page.surface == *surface)?;
        let pane = self.view_pane_of(&scope);
        self.noted_page(scope.project.as_deref()?, pane, cx)
    }

    fn noted_page(&self, project: &str, pane: Option<ContentId>, cx: &App) -> Option<NotedPage> {
        let key = ProjectKey::parse_workspace_project_id(project)?;
        let away = self.islands_on() && !self.strip_in_view_is_of(&key, cx);
        away.then(|| {
            let name = Some(self.island_project_name(project));
            let name = name.filter(|name| !name.is_empty());
            NotedPage {
                project: key,
                project_name: name.unwrap_or_else(|| "its project".to_string()),
                pane,
            }
        })
    }

    /// Whether the strip on screen works in `project`, or is the one it shares with its worktrees.
    fn strip_in_view_is_of(&self, project: &ProjectKey, cx: &App) -> bool {
        let stage = self.islands.stage.as_ref().map(|stage| stage.read(cx));
        let lane = stage.and_then(|stage| stage.scene.lanes.current());
        let strip = lane.and_then(|lane| self.islands.lanes.flow(lane.id));
        let own = self.gx_store_flow_lane_of_project(project);
        self.islands_project_in_view(cx).as_ref() == Some(project)
            || strip.is_some_and(|strip| own.as_deref() == Some(strip))
    }

    /// The chat, or the agent in a terminal, that notes written on `page` go to.
    pub(crate) fn island_for_notes_on(
        &self,
        page: &NotedPage,
        cx: &App,
    ) -> Option<TerminalSessionId> {
        let contents = &self.islands.contents;
        let from = page.pane.and_then(|pane| contents.opener(pane));
        let from = from.and_then(|session| contents.id_of(session));
        let last = self.islands.last_agents.get(&page.project).copied();
        let lanes = &self.islands.stage.as_ref()?.read(cx).scene.lanes;
        // Nobody was with one since the app started: the one in front in its strip, else the one
        // opened last.
        let front = lanes.all().filter_map(|lane| lane.focused());
        let mut others = contents.ids();
        others.sort_by_key(|id| std::cmp::Reverse(id.0));
        let mut open = from
            .into_iter()
            .chain(last)
            .chain(front.map(|tile| tile.content().id))
            .chain(others);
        let chat = open.find(|id| {
            let session = contents.key(*id);
            session.is_some_and(|session| session.project_key() == page.project)
                && self.island_agent_icon(shell_id(*id)).is_some()
                && self.island_content(*id, cx).is_some()
        });
        chat.map(shell_id)
    }

    /// Whether `shell` is an island the user doesn't see now, in the strip or in a popup.
    pub(crate) fn island_out_of_sight(&self, shell: TerminalSessionId) -> bool {
        content_id(shell).is_some_and(|id| !self.island_works(id))
    }

    /// Whether `shell` is an island and the keyboard is in another one.
    pub(crate) fn island_without_keyboard(&self, shell: TerminalSessionId) -> bool {
        content_id(shell).is_some_and(|id| self.islands.focused != Some(id))
    }

    /// The chat, or the agent in a terminal, that words from this strip go to.
    pub(crate) fn islands_chat_in_front(&self) -> Option<TerminalSessionId> {
        let chat = self.islands.chat_in_front.filter(|_| self.islands_on());
        chat.map(shell_id)
    }

    /// The same, looked up: `project` is the one the views of `lane` show.
    pub(super) fn islands_find_chat_in_front(
        &self,
        stage: &IslandsStage,
        lane: &Lane,
        project: &ProjectKey,
    ) -> Option<ContentId> {
        let contents = &self.islands.contents;
        let last = self.islands.last_chats.get(&lane.id).map(|(chat, _)| *chat);
        let from = lane
            .focused()
            .and_then(|tile| contents.goes_with(tile.content().id));
        let near = std::iter::once_with(|| stage.nearest_first()).flatten();
        let mut open = last
            .into_iter()
            .chain(from)
            .chain(near)
            .filter(|id| lane.place(*id).is_some());
        open.find(|id| {
            let session = contents.key(*id);
            session.is_some_and(|session| session.project_key() == *project)
                && self.island_agent_icon(shell_id(*id)).is_some()
        })
    }

    /// Where `session` is in the window's layout on screen. A file or page keeps the session it was
    /// opened from by its key, because Classic's numbers start again in every project.
    pub(crate) fn session_on_show(&self, session: &SessionKey) -> Option<TerminalSessionId> {
        match self.islands_on() {
            true => self.island_shell_session(session),
            false => self.session_popup_shell_session(session),
        }
    }

    /// What takes words in an island, also one whose terminal is not attached. `None` when it is not
    /// open.
    pub(crate) fn island_takes_words(
        &self,
        shell: TerminalSessionId,
        cx: &App,
    ) -> Option<IslandWords> {
        match self.island_content(content_id(shell)?, cx)?.kind {
            ContentKind::Chat => Some(IslandWords::Chat),
            ContentKind::Terminal => Some(IslandWords::Terminal),
            _ => None,
        }
    }

    /// Adds `text` to what is written in the chat box of an island, or pastes it into its terminal.
    /// One that was let go is attached again and takes nothing yet. `reveal` goes to the island either
    /// way. False when nothing there took the words.
    pub(crate) fn add_words_to_island(
        &mut self,
        shell: TerminalSessionId,
        text: &str,
        reveal: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.island_agent_icon(shell).is_none() {
            return false;
        }
        let taken = match self.island_takes_words(shell, cx) {
            Some(IslandWords::Chat) => {
                self.append_to_session_chat_composer(shell, text, cx);
                self.start_island_chat_out_of_sight(shell, cx);
                true
            }
            Some(IslandWords::Terminal) => {
                let terminal = self.island_terminal_record(shell);
                match terminal.map(|terminal| terminal.view.clone()) {
                    Some(view) => view.update(cx, |view, cx| view.paste_as_a_whole(text, cx)),
                    None => {
                        self.attach_island_terminal_again(shell, cx);
                        false
                    }
                }
            }
            None => false,
        };
        if reveal {
            self.go_to_island(shell, cx);
        }
        cx.notify();
        taken
    }

    fn go_to_island(&mut self, shell: TerminalSessionId, cx: &mut Context<Self>) -> Option<()> {
        let id = content_id(shell)?;
        let stage = self.islands.stage.clone()?;
        let lane = stage.read(cx).scene.lanes.current()?;
        let content = lane.contents().find(|content| content.id == id)?;
        stage.update(cx, |stage, cx| stage.open_beside(content, None, true, cx));
        self.islands_reconcile(cx);
        Some(())
    }
}
