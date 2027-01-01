// C1 wave-3 re-cluster: sidebar bridge message payloads for workspace terminal focus, rename, and browser tab/create-project events, moved verbatim out of the
// types1.rs..types6.rs chunk split (docs/2026-08-22/repo-restructure/SPLITS.md
// C1) into this descriptively named module per its FOLLOW-UPS.md note (pure
// move, no logic changes).

use crate::app::helpers::project::terminal_state_types::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::local_workspace_attach::*;
use crate::app::model::terminal_mount_slots::*;
use crate::app::model::terminal_session_state::*;
use crate::app::model::workspace::defaults::*;
use crate::app::model::workspace_tree::*;
use crate::prelude::*;

/// One account a session can be resumed under, as published by the owning
/// gxserver on the presentation session and forwarded verbatim by the sidebar
/// runtime (CDXC:AgentProviders 2026-09-03). `icon` is the sidebar agent icon id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuiSwitchableSessionAgent {
    pub(crate) agent_id: String,
    pub(crate) icon: Option<&'static str>,
    pub(crate) name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuiSidebarWorkspaceTabSession {
    pub(crate) activity: AgentTerminalActivity,
    pub(crate) working_directory: Option<String>,
    pub(crate) agent_icon: Option<&'static str>,
    pub(crate) agent_name: Option<String>,
    pub(crate) agent_session_id: Option<String>,
    pub(crate) key: GpuiWorkspaceTerminalSessionKey,
    pub(crate) kind: AgentsWorkspaceSessionKind,
    /*
    CDXC:Drafts 2026-08-28:
    The session is a draft: created from the sidebar, its agent CLI running,
    but no first prompt sent. Drafts are chat-eligible without an
    `agent_session_id`; a manually launched live Codex can also await its first hook.
    */
    pub(crate) is_draft: bool,
    pub(crate) is_generating_first_prompt_title: bool,
    pub(crate) presentation_state: TerminalSessionPresentationState,
    pub(crate) has_session_note: bool,
    pub(crate) stashed_prompt_count: u64,
    /// Empty when there is no compatible account, which hides the terminal
    /// action bar's "Switch Account" row.
    pub(crate) switchable_agents: Vec<GpuiSwitchableSessionAgent>,
    /// An orchestrator never takes Close After Done, so its action bar menu hides the row
    /// (CDXC:Sessions 2026-10-21 in server/src/close_after_done.rs).
    pub(crate) is_orchestrator: bool,
    /// True when gxserver presents this session as a Native chat (`nonCliMode`), including
    /// untouched imported chats that have no running terminal yet.
    pub(crate) is_native_chat: bool,
    pub(crate) title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuiSidebarWorkspaceTerminalFocusMessage {
    pub(crate) force_remount: bool,
    pub(crate) placement_target_session_id: Option<String>,
    pub(crate) preferred_interface: GpuiPreferredAgentInterface,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    /// CDXC:Navigation 2026-09-04 WHY:
    /// Set only by the sidebar's one-shot startup materialization of the persisted focused session.
    /// A sidebar click means "show me this session" and may switch the app to Agents; the restore replay must not, or the view the user quit on is lost.
    /// SEE-ALSO: `focus_local_workspace_terminal_from_message` in apps/desktop/src/app/workspace_events.rs.
    pub(crate) startup_restore: bool,
    /// CDXC:Navigation 2026-09-11 DECISION:
    /// User: a focus that lands on another project keeps that project's remembered view (Code, Browser, Kanban, Automate, Docs) instead of switching to Agents; only a session click inside the project already active still opens Agents.
    /// The store's focus (gx_store/focus_perform.rs; the sidebar runtime until 2026-09-25) sets this when the focused project changes and on a Space restore. Rust then selects the tab in the background and leaves the mode and keyboard focus alone unless the remembered view is Agents, the same rule `startup_restore` applies to the restart replay.
    /// SEE-ALSO: `select_local_workspace_terminal_keeping_view` in apps/desktop/src/app/workspace_terminals/open_local_terminal.rs, `pending_keep_view_remote_focus` in apps/desktop/src/app/core.rs.
    pub(crate) keep_view: bool,
    /// CDXC:FocusRouting 2026-09-20 WHY:
    /// The store's focus (gx_store/focus_perform.rs; the sidebar runtime until 2026-09-25) sets this when the session it is focusing is asleep, instead of awaiting its own `/api/wakeSession` before posting the focus. The attach plan then uses the Wake intent, which starts the provider, marks the row running and returns the attach metadata in one round trip, so the click no longer waits on a serial wake before anything moves.
    /// SEE-ALSO: `local_workspace_attach_intent_for_key` in apps/desktop/src/app/workspace_terminals/lifecycle.rs.
    pub(crate) wake_sleeping: bool,
    /// Set by focuses the user did not aim at the session itself (opening its project), so a mapped sleeping tab is selected like a tab-strip click instead of woken. See `select_sleeping_local_workspace_tab`.
    pub(crate) keep_sleeping: bool,
}

/// CDXC:SessionChat 2026-11-24 DECISION:
/// User: "pls make native chat default for all new useres and dont even offerthem anything about terminal based chat which we're taking out soon". Native Chat is the default interface variant whenever no explicit terminal override is specified; plain shell rows and explicit terminal actions still pass `Terminal`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GpuiPreferredAgentInterface {
    #[default]
    Chat,
    Terminal,
}

impl GpuiPreferredAgentInterface {
    pub(crate) fn from_str(value: &str) -> Option<Self> {
        match value {
            "chat" => Some(Self::Chat),
            "terminal" => Some(Self::Terminal),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Terminal => "terminal",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuiSidebarCreateProjectAgentMessage {
    pub(crate) account_id: Option<String>,
    pub(crate) agent_effort: Option<String>,
    pub(crate) agent_id: String,
    pub(crate) agent_model: Option<String>,
    /// What its message box opens with.
    pub(crate) first_input_draft: Option<String>,
    pub(crate) preferred_interface: GpuiPreferredAgentInterface,
    pub(crate) project_id: String,
    pub(crate) request_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuiSidebarCreateProjectTerminalMessage {
    pub(crate) project_id: String,
    pub(crate) request_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiBrowserRendererOpenReuse {
    Exact,
    None,
    Similar,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuiSidebarOpenBrowserUrlMessage {
    pub(crate) url: String,
    pub(crate) reuse: GpuiBrowserRendererOpenReuse,
    pub(crate) from_quick_header: bool,
    pub(crate) project_id: Option<String>,
}

impl GpuiSidebarOpenBrowserUrlMessage {
    /// A New Browser Tab (the ☰ menu's Browser row, a project header's New Browser Tab, Quick
    /// Access): a fresh tab on no address yet, which the user asked for as a Browser, not a link.
    pub(crate) fn is_new_browser_tab(&self) -> bool {
        self.reuse == GpuiBrowserRendererOpenReuse::None
            && self.url == ghostex_gx_core::NEW_BROWSER_PAGE
    }
}

/*
CDXC:Sessions 2026-07-28:
`command` is a fixed selector, not renderer-provided command text: it may only
be the literal "rename" (default), "name" (Pi), or "title" (Hermes Agent), and
Rust alone turns it into terminal input.
*/
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiWorkspaceTerminalRenameCommandKind {
    Name,
    Rename,
    Title,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuiSidebarWorkspaceTerminalRenameCommandMessage {
    pub(crate) command: GpuiWorkspaceTerminalRenameCommandKind,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) title: String,
}

/*
CDXC:SessionTitles 2026-07-29:
Rename delivery selects the target tab first, so its Ghostty surface may still
be mounting when the command arrives. The bounded timer below re-validates the
same exact target until the surface mounts; it never retargets or falls back.
*/
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuiWorkspaceRenameCommandDelivery {
    Delivered,
    SurfaceNotMounted,
    TargetInvalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GpuiWorkspaceTerminalRenameCommandTarget {
    pub(crate) pane_id: WorkspacePaneId,
    pub(crate) shell_session_id: TerminalSessionId,
    pub(crate) slot_id: AgentsTerminalBodyMountSlotId,
    pub(crate) needs_tab_selection: bool,
}

pub(crate) fn gpui_workspace_terminal_rename_command_target_from_model(
    workspace: &WorkspaceModel,
    local_workspace_session_mappings: &HashMap<GpuiLocalWorkspaceSessionKey, TerminalSessionId>,
    key: &GpuiLocalWorkspaceSessionKey,
) -> Option<GpuiWorkspaceTerminalRenameCommandTarget> {
    /*
    CDXC:SessionTitles 2026-06-27-02:27:
    Rename-command target selection is model-only until the final Ghostty owner check: require an existing local gxserver mapping, a Running Agents shell session, and a pane that owns that tab. Sleeping, mounting, restored, popped-out, stale, unmapped, command-pane, and fallback-focused terminals must not become rename targets.
    */
    let shell_session_id = local_workspace_session_mappings.get(key).copied()?;
    if !workspace.session(shell_session_id).is_some_and(|session| {
        session.presentation_state == TerminalSessionPresentationState::Running
    }) {
        return None;
    }
    let pane_id = workspace.pane_id_for_session(shell_session_id)?;
    let active_session_id = workspace
        .find_leaf(pane_id)
        .and_then(|leaf| leaf.tab_group.active_session_id());
    Some(GpuiWorkspaceTerminalRenameCommandTarget {
        pane_id,
        shell_session_id,
        slot_id: AgentsTerminalBodyMountSlotId {
            pane_id,
            session_id: shell_session_id,
        },
        needs_tab_selection: active_session_id != Some(shell_session_id),
    })
}
