//! A chat or a terminal that is being started: what was asked for, which Try again asks for once
//! more, what went wrong, and what became of it.

use ghostex_gx_core::protocol::SessionKind;
use ghostex_gx_core::{
    DEFAULT_TERMINAL_SESSION_TITLE, MachineId, ProjectKey, SessionKey, StartFailure,
    StartFailureWords, Starting, agent_session_default_title, resolve_sidebar_agent,
    start_failure_words,
};
use gpui::Context;
use serde::{Deserialize, Serialize};

use super::super::GxRpcError;
use super::super::unified_new_session::PendingDraftMove;
use super::agent::agent_not_installed_name;
use crate::GhostexGpuiApp;
#[cfg(not(ghostex_web))]
use crate::app::helpers::board_gxserver::command_terminal_sessions::gpui_command_terminal_attach_startup_not_ready;
#[cfg(not(ghostex_web))]
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::GpuiGxserverRpcError;
#[cfg(not(ghostex_web))]
use crate::app::helpers::board_gxserver::typed_operations::gxserver_transport_failure_is_unreachable;
use crate::app::helpers::gpui_remote_machine_name_from_settings;
use crate::app::remote_conn::sidebar_rpc::GPUI_REMOTE_GXSERVER_REQUEST_FAILED;

/// What was asked for, which Try again asks for once more.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Start {
    pub(super) project: ProjectKey,
    pub(super) what: StartWhat,
    /// Its row in the sidebar.
    pub(super) title: String,
    pub(super) agent_id: Option<String>,
    pub(super) agent_icon: Option<String>,
    pub(super) agent_name: Option<String>,
    /// Where the user was when they asked, for a start without a row, which would know it itself.
    #[serde(skip)]
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(super) asked: Option<super::AskedFrom>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum StartWhat {
    Agent {
        /// As the launcher named it.
        launch_id: String,
        group_id: Option<String>,
        account_id: Option<String>,
        run_location: Option<String>,
        /// Text its message box is to open with.
        first_input_draft: Option<String>,
        /// The draft it was to replace keeps its text until it has, also over a restart.
        #[serde(skip)]
        draft_move: Option<PendingDraftMove>,
    },
    Terminal {
        subgroup: Option<String>,
    },
}

impl Start {
    pub(crate) fn terminal(project: ProjectKey, subgroup: Option<String>) -> Self {
        Self {
            project,
            what: StartWhat::Terminal { subgroup },
            title: DEFAULT_TERMINAL_SESSION_TITLE.to_string(),
            agent_id: None,
            agent_icon: None,
            agent_name: None,
            asked: None,
        }
    }

    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn asked_from(mut self, asked: super::AskedFrom) -> Self {
        self.asked = Some(asked);
        self
    }

    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn remote_terminal(machine_id: &str, project_id: &str) -> Self {
        let project = ProjectKey {
            machine: MachineId::Remote(machine_id.to_string()),
            project_id: project_id.to_string(),
        };
        Self::terminal(project, None)
    }

    pub(crate) fn project(&self) -> &ProjectKey {
        &self.project
    }

    /// The text that the chat is to open with.
    #[cfg(not(ghostex_web))]
    pub(super) fn handed(&self) -> Option<&str> {
        let handed = match &self.what {
            // Its old draft still has it.
            StartWhat::Agent {
                first_input_draft,
                draft_move: None,
                ..
            } => first_input_draft.as_deref(),
            _ => None,
        };
        handed.filter(|text| !text.trim().is_empty())
    }

    pub(crate) fn is_terminal(&self) -> bool {
        matches!(self.what, StartWhat::Terminal { .. })
    }
}

/// Why it did not start, as far as anybody said.
#[derive(Clone, Debug, Default)]
pub(crate) struct StartProblem {
    pub(super) code: Option<String>,
    pub(super) message: String,
    unanswered: bool,
}

impl From<&GxRpcError> for StartProblem {
    fn from(error: &GxRpcError) -> Self {
        Self {
            code: error.code.clone(),
            message: error.message.clone(),
            unanswered: error.unanswered,
        }
    }
}

impl StartProblem {
    /// What another computer answered, or that it did not.
    pub(super) fn from_other_computer(error: &str) -> Self {
        let unanswered = error == GPUI_REMOTE_GXSERVER_REQUEST_FAILED;
        Self {
            // A computer's own words come without their code.
            code: (!unanswered).then(|| "refused".to_string()),
            message: if unanswered {
                String::new()
            } else {
                error.to_string()
            },
            unanswered,
        }
    }

    pub(crate) fn says(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..Self::default()
        }
    }

    /// The project's folder is missing, which its header says.
    pub(super) fn folder_is_gone(&self) -> bool {
        self.code.as_deref() == Some(ghostex_gx_core::PROJECT_FOLDER_MISSING)
    }

    /// `why` is a sentence for the user.
    pub(crate) fn refused(why: impl Into<String>) -> Self {
        Self {
            code: Some("refused".to_string()),
            message: why.into(),
            ..Self::default()
        }
    }

    /// Its folder was seen to be missing before anyone was asked.
    pub(super) fn no_folder() -> Self {
        Self {
            code: Some(ghostex_gx_core::PROJECT_FOLDER_MISSING.to_string()),
            ..Self::default()
        }
    }

    pub(super) fn unanswered(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            unanswered: true,
            ..Self::default()
        }
    }
}

/// Where a chat or terminal that was made goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Landed {
    /// Its row was closed meanwhile, so nothing opens.
    Closed,
    /// It took the place of the card of a start that failed before, and the user is somewhere else by
    /// now (failed_start.rs).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    Behind,
    InFront,
}

impl GhostexGpuiApp {
    pub(super) fn start_words(&self, start: &Start, problem: &StartProblem) -> StartFailureWords {
        let machine = start.project.machine.remote_id();
        let computer = machine.map(|machine| {
            gpui_remote_machine_name_from_settings(machine)
                .unwrap_or_else(|| "The other computer".to_string())
        });
        let connected = machine.is_none_or(|id| match start.what {
            StartWhat::Agent { .. } => self.gpui_remote_gxserver_chat_target(id).is_some(),
            StartWhat::Terminal { .. } => self.gpui_remote_gxserver_request_target(id).is_some(),
        });
        let project = self.gx_store.core.presentation().project(&start.project);
        // The home of chats without a project has no name anybody gave it.
        let project = project.filter(|project| !project.is_home && !project.is_no_project);
        let name = start.agent_name.as_deref().unwrap_or("the agent");
        start_failure_words(&StartFailure {
            starting: match start.what {
                StartWhat::Agent { .. } => Starting::Agent(name),
                StartWhat::Terminal { .. } => Starting::Terminal,
            },
            project: project.as_ref().map(|project| project.title.as_str()),
            computer: computer.as_deref(),
            connected,
            unanswered: problem.unanswered,
            code: problem.code.as_deref(),
            message: &problem.message,
        })
    }

    /// The row that stands for a start while it is on its way.
    pub(super) fn gx_store_stage_start(
        &mut self,
        start: &Start,
        focus: bool,
        cx: &mut Context<Self>,
    ) -> Option<SessionKey> {
        let terminal = start.is_terminal();
        let row = self.gx_store_stage_pending_session(
            &start.project,
            if terminal {
                SessionKind::Terminal
            } else {
                SessionKind::Agent
            },
            &start.title,
            !terminal,
            start.agent_id.as_deref(),
            start.agent_icon.as_deref(),
            start.agent_name.as_deref(),
            focus,
            cx,
        )?;
        #[cfg(not(ghostex_web))]
        if !terminal {
            self.tie_agent_launch_placeholder(&row);
        }
        Some(row)
    }

    /// What Classic makes itself, with its attach plan, did not start: as below, by gxserver's
    /// answer to that one.
    #[cfg(not(ghostex_web))]
    pub(crate) fn gx_store_native_start_failed(
        &mut self,
        start: Start,
        error: &GpuiGxserverRpcError,
        cx: &mut Context<Self>,
    ) {
        let unreachable = error.code.is_none()
            && (gxserver_transport_failure_is_unreachable(&error.message)
                || gpui_command_terminal_attach_startup_not_ready(&error.message));
        let problem = StartProblem {
            code: error.code.clone(),
            message: error.message.clone(),
            unanswered: unreachable,
        };
        if problem.folder_is_gone() && start.project.machine.is_local() {
            self.gx_store_answer_project_path_unavailable(&start.project.project_id, cx);
            if start.handed().is_some() {
                self.gx_store_start_failed(None, start, problem, cx);
            }
            return;
        }
        let missing = agent_not_installed_name(problem.code.as_deref(), &problem.message)
            .filter(|_| !start.is_terminal())
            .map(str::to_string);
        if let Some(name) = missing {
            self.show_agent_not_installed_notice(&name, &problem.message, None, cx);
            if start.handed().is_some() {
                self.gx_store_start_failed(None, start, problem, cx);
            }
            return;
        }
        self.gx_store_start_failed(None, start, problem, cx);
    }

    /// An agent as Classic on Windows is asked for one.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn gx_store_start_of_agent(
        &self,
        project_id: &str,
        agent_id: &str,
        account_id: Option<&str>,
        first_input_draft: Option<&str>,
        draft_move: Option<PendingDraftMove>,
    ) -> Start {
        // A moved draft brings its text along itself.
        let moved = draft_move.as_ref().map(|moved| moved.text.as_str());
        let first_input_draft = first_input_draft.filter(|draft| moved != Some(*draft));
        let project = ProjectKey::local(project_id);
        let agent = resolve_sidebar_agent(self.gx_store_launch_hud().as_deref(), agent_id);
        let name = agent.as_ref().map(|agent| agent.name.clone());
        Start {
            what: StartWhat::Agent {
                launch_id: agent_id.to_string(),
                group_id: Some(project.to_sidebar_group_id()),
                account_id: account_id.map(str::to_string),
                run_location: None,
                first_input_draft: first_input_draft.map(str::to_string),
                draft_move,
            },
            title: agent_session_default_title(name.as_deref()),
            agent_id: Some(agent_id.to_string()),
            agent_icon: agent.and_then(|agent| agent.icon),
            agent_name: name,
            asked: Some(self.gx_store_asked_from()),
            project,
        }
    }

    /// Try again: the same once more, for the row that is there.
    #[cfg(not(ghostex_web))]
    pub(super) fn gx_store_start_again(
        &mut self,
        start: Start,
        pending: SessionKey,
        cx: &mut Context<Self>,
    ) {
        match start.what {
            StartWhat::Terminal { subgroup } => {
                self.gx_store_make_terminal(start.project, subgroup, Some(pending), cx)
                    .detach();
            }
            StartWhat::Agent {
                launch_id,
                group_id,
                account_id,
                run_location,
                first_input_draft,
                draft_move,
            } => {
                self.gx_store.unified_sidebar.pending_draft_move = draft_move;
                self.gx_store_launch_agent_for(
                    &launch_id,
                    group_id.as_deref(),
                    account_id.as_deref(),
                    run_location.as_deref(),
                    first_input_draft.as_deref(),
                    Some(pending),
                    cx,
                );
            }
        }
    }

    /// What stopped it has a notice of its own: an agent that isn't installed, with a button that
    /// installs it, a project whose folder is missing, or hooks to be asked about. The start goes,
    /// unless something of the user's is in it: that keeps its place, with the card. Its row then.
    pub(super) fn gx_store_start_has_its_notice(
        &mut self,
        pending: Option<SessionKey>,
        start: Start,
        problem: StartProblem,
        cx: &mut Context<Self>,
    ) -> Option<SessionKey> {
        #[cfg(not(ghostex_web))]
        if self.typed_for_start(pending.as_ref(), &start, cx) {
            return self.gx_store_start_failed(pending, start, problem, cx);
        }
        #[cfg(ghostex_web)]
        let _ = problem;
        self.gx_store_cancel_pending_session(pending.as_ref(), cx);
        let group = start.project.to_sidebar_group_id();
        self.cancel_agent_launch_placeholder_for_group(pending.as_ref(), Some(&group), cx);
        None
    }

    /// The page has no cards.
    #[cfg(ghostex_web)]
    pub(super) fn gx_store_try_row_again(&mut self, _row: &str, _cx: &mut Context<Self>) {}

    /// The page says it in a toast.
    #[cfg(ghostex_web)]
    pub(crate) fn gx_store_start_failed(
        &mut self,
        pending: Option<SessionKey>,
        start: Start,
        problem: StartProblem,
        cx: &mut Context<Self>,
    ) -> Option<SessionKey> {
        self.gx_store_cancel_pending_session(pending.as_ref(), cx);
        let words = self.start_words(&start, &problem);
        self.gx_store_create_toast("warning", &words.title, Some(&words.sentence), cx);
        None
    }
}
