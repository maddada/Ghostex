//! Where a click on a session's row in the sidebar opens the session. The click says it here, and
//! what puts the session in place (session_pane_placement.rs and sidebar_direct_focus.rs for
//! Classic, islands/open.rs for Flow) takes it. Flow's Back and
//! Forward say it too (navigation_history/controller.rs). Whatever else opens a session says nothing.
//!
//! CDXC:FocusRouting 2026-12-26 DECISION:
//! User: "please in flow make option + click on a sidebar session open it split (same in classic) while if i just regular click on it then we do similar to what we do in classic and we just replace the last selected session with this new one and go to it" and "if im focused on browser pane we just replace most recently focused chat pane in that project". So in Flow a click puts the session in the place of the chat used last in its project's strip, and Option-click (Alt on Windows and Linux) opens it in a new pane beside the one used last. In Classic Option-click splits the pane in front. Supersedes Option-click opening a window of the session's own; that is Popout in the row's menu, the pane's menu and its hotkey.

use ghostex_gx_core::SessionKey;
use gpui::Context;

use crate::app::core::*;
use crate::app::helpers::{GpuiRemoteAttachSessionKey, gpui_remote_scoped_project_id};
use crate::app::model::{TerminalSessionId, WorkspaceDropZone, WorkspacePaneId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowOpen {
    /// In the place of the chat used last.
    InPlace,
    /// In a pane beside the one used last.
    Beside,
}

/// The pane in front and the session it shows.
pub(crate) type FrontPane = (WorkspacePaneId, Option<TerminalSessionId>);

impl GhostexGpuiApp {
    /// Call it before the click opens the row.
    pub(crate) fn note_row_click(&mut self, row_id: &str, beside: bool) {
        let open = if beside {
            RowOpen::Beside
        } else {
            RowOpen::InPlace
        };
        self.row_open = SessionKey::parse_sidebar_session_id(row_id).map(|key| (key, open));
    }

    /// How the click on its row asked for `session`; `None` when no click did.
    pub(crate) fn take_row_open(&mut self, session: &SessionKey) -> Option<RowOpen> {
        let (_, open) = self.row_open.take_if(|(asked, _)| asked == session)?;
        Some(open)
    }

    pub(crate) fn take_open_beside(&mut self, session: &SessionKey) -> bool {
        self.take_row_open(session) == Some(RowOpen::Beside)
    }

    /// Classic: puts `shell`, a tab of `source`, in a pane of its own right of `front`. `false` when
    /// it is on screen already or `front` shows nothing else.
    pub(crate) fn split_beside_front(
        &mut self,
        source: WorkspacePaneId,
        shell: TerminalSessionId,
        (front, showed): FrontPane,
    ) -> bool {
        let workspace = &mut self.agents_workspace;
        let split = showed.is_some_and(|showed| showed != shell)
            && workspace.split_tab_to_pane(source, front, shell, WorkspaceDropZone::Right);
        if split && let Some(showed) = showed {
            // Opening it first may have put it in front there.
            let beside = workspace.focused_pane;
            workspace.select_tab(front, showed);
            workspace.set_focused_pane(beside);
        }
        split
    }

    pub(crate) fn front_pane(&self) -> FrontPane {
        let front = self.agents_workspace.focused_pane;
        (front, self.agents_workspace.active_session_in_pane(front))
    }

    /// Classic: a session of another computer opens in the pane in front, some of them only once that
    /// computer answered. Returns the pane it has to be split from when it was asked beside.
    pub(crate) fn remote_opens_beside(
        &mut self,
        key: &GpuiRemoteAttachSessionKey,
    ) -> Option<FrontPane> {
        let session = SessionKey::remote(
            key.remote_machine_id.as_str(),
            key.project_id.as_str(),
            key.session_id.as_str(),
        );
        let project = gpui_remote_scoped_project_id(&key.remote_machine_id, &key.project_id);
        let here = self.agents_workspace_project_id.as_deref() == Some(project.as_str());
        let front = self.front_pane();
        (self.take_open_beside(&session) && here && front.1.is_some()).then_some(front)
    }

    /// Splits the tab a session of another computer has now off `front`.
    pub(crate) fn split_remote_beside(
        &mut self,
        key: &GpuiRemoteAttachSessionKey,
        front: FrontPane,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.remote_attach_sessions.get(key).copied() else {
            return;
        };
        let Some(source) = self.agents_workspace.pane_id_for_session(shell) else {
            return;
        };
        // One in sight in another pane was gone to there.
        let in_sight = source != front.0
            && self.agents_workspace.active_session_in_pane(source) == Some(shell)
            && self
                .agents_workspace
                .rendered_leaf_order()
                .contains(&source);
        if !in_sight && self.split_beside_front(source, shell, front) {
            self.focus_agents_pane(self.agents_workspace.focused_pane, cx);
            self.persist_shell_layout_state();
            cx.notify();
        }
    }
}
