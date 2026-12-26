//! Where words meant for a chat go while Ghostex Flow is on screen: notes from Files, Changes and web
//! pages (app/docs_annotation_feedback.rs) and Files' Reference in Session.
//!
//! CDXC:Islands 2026-12-25 WHY:
//! Both asked for the chat last clicked in Classic, which is behind Flow and can be another one, even of another project, so the words waited in a chat nobody saw. In Flow they go to the chat the user is in or was in last in the strip on screen, as long as it works in the project the strip's views show; else to the one the page or view was opened from, else to the nearest on screen. A chat that is out of sight and that the user was not in is never picked: with none left the caller says so.

use ghostex_gx_core::{ProjectKey, SessionKey};
use ghostex_islands_core::{ContentId, ContentKind, Lane};
use gpui::{App, Context};

use super::chats::{content_id, shell_id};
use super::stage::IslandsStage;
use crate::{GhostexGpuiApp, TerminalSessionId};

/// What takes the words that go to an island.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IslandWords {
    Chat,
    Terminal,
}

impl GhostexGpuiApp {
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
