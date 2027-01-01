//! What the app says when a terminal the user opened could not be attached: the reason in plain
//! words, and for a terminal of a project whose folder is missing, the mark's popover.
//!
//! CDXC:AppModal 2026-11-19 DECISION:
//! User, of "Couldn't open this terminal / Ghostex couldn't reconnect to it" shown when they opened
//! their shortpoint project, whose folder had been renamed outside Ghostex: "no idea why i saw this,
//! this dialog is super unclear from first glance". Every refusal now names its reason in the title
//! and the line: a terminal whose folder is gone names the folder; a terminal that no longer
//! exists, a Ghostex service that does not answer, a terminal that did not start and a call that
//! took too long each get their own title. The raw error stays behind Copy details
//! (CDXC:Notices 2026-11-06 in modals/modal_messages_and_toasts.rs).
//!
//! CDXC:AppModal 2026-11-19 WHY: a failed open never opens the Missing Project Folder dialog. It
//! did for a few hours (9a3853b53), and a chat that retries its terminal reopened that dialog
//! again and again, which is what the user could not get rid of on their shortpoint project.
//!
//! CDXC:Projects 2026-11-20 DECISION: User (Q4242, Q4244): no pop-up for a missing project folder.
//! A terminal of a project whose header wears the slashed computer opens no notice: its chat says
//! the folder is missing (server/src/project_folder_problem.rs), and a click on the session opens
//! the mark's popover under the project's header (native_sidebar/folder_mark.rs); a retry opens
//! nothing. A terminal whose own folder is gone inside a project that is still there (a removed
//! worktree folder) keeps the notice that names it.
//! SEE-ALSO: apps/desktop/src/bin/native_modal_demo/notice_modal.rs (the `terminal-*` preview
//! states, same words).

use crate::app::core::*;
use crate::app::helpers::board_gxserver::command_terminal_sessions::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::board_gxserver::typed_operations::*;
use crate::app::helpers::project::attach_terminal::*;
use crate::app::model::local_workspace_attach::*;
use ghostex_gx_core::StartFailureWords;

/// The title and line of a terminal-open failure that has no better place to send the user.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TerminalOpenFailureWords {
    pub(crate) title: &'static str,
    pub(crate) message: String,
}

impl TerminalOpenFailureWords {
    pub(crate) fn for_card(self, said: &str) -> StartFailureWords {
        StartFailureWords {
            title: self.title.to_string(),
            sentence: self.message,
            details: Some(said.trim().to_string()).filter(|said| !said.is_empty()),
        }
    }
}

/// The words for `error`, with `folder` the terminal's missing folder when gxserver named one.
pub(crate) fn terminal_open_failure_words(
    code: Option<&str>,
    message: &str,
    folder: Option<&str>,
) -> TerminalOpenFailureWords {
    if code == Some(RESTORE_BLOCKED_MISSING_FOLDER) {
        return TerminalOpenFailureWords {
            title: "This terminal's folder is missing",
            message: match folder {
                Some(folder) => format!(
                    "{folder} can't be reached, so the terminal can't start there. Put the folder back or connect its drive, then try again."
                ),
                None => "Its folder can't be reached, so the terminal can't start there. Put the folder back or connect its drive, then try again.".to_string(),
            },
        };
    }
    // CDXC:ChatImport 2026-12-05 DECISION:
    // An imported chat whose agent no longer has its transcript gets its terminal after its first
    // message (the user's pick "chat first"): that message hands it over to a new conversation of
    // its agent (server/src/chat_import/continued.rs). So the refusal says to send in the chat.
    if code == Some(RESTORE_BLOCKED_READ_ONLY_IMPORT) {
        return TerminalOpenFailureWords {
            title: "Send a message first",
            message: "This imported chat continues in Ghostex once you send it a message in its chat. Its terminal opens after that.".to_string(),
        };
    }
    if code == Some("notFound") {
        return TerminalOpenFailureWords {
            title: "This terminal no longer exists",
            message: "It was closed or removed. Pick another one in the sidebar.".to_string(),
        };
    }
    if gpui_command_terminal_attach_startup_not_ready(message)
        || gxserver_transport_failure_is_unreachable(message)
    {
        return TerminalOpenFailureWords {
            title: "Ghostex isn't responding",
            message: "Its background service didn't answer. Wait a moment and try again, or restart Ghostex.".to_string(),
        };
    }
    // CDXC:AppModal 2026-12-05 WHY: only a call that really timed out gets this card: gxserver's
    // `timeout` code, or a message saying something "timed out". Matching the word "timeout" put it
    // on "Could not configure gxserver read timeout.", a dropped connection where nothing waited.
    if code == Some("timeout") || message.to_ascii_lowercase().contains("timed out") {
        return TerminalOpenFailureWords {
            title: "Terminal took too long to open",
            message: "Ghostex didn't answer in time. Try again.".to_string(),
        };
    }
    if message.starts_with("gxserver did not confirm") {
        return TerminalOpenFailureWords {
            title: "The terminal didn't start",
            message: "Ghostex couldn't start it. Try again, or restart it from the sidebar."
                .to_string(),
        };
    }
    TerminalOpenFailureWords {
        title: "Couldn't open this terminal",
        message: "Ghostex couldn't reconnect to it. Try again, or restart it from the sidebar."
            .to_string(),
    }
}

impl GhostexGpuiApp {
    /// Tells the user why the terminal of `key` did not open (an account refusal has its own
    /// notice, `show_local_workspace_account_refusal_toast`). `opened_by_user`: a click in the
    /// sidebar asked for it, not a retry.
    pub(crate) fn show_local_workspace_terminal_open_failure(
        &mut self,
        key: &GpuiLocalWorkspaceSessionKey,
        error: &GpuiGxserverRpcError,
        opened_by_user: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        // A session of a project whose folder is missing: the project's header wears the mark and
        // the session's chat says so, so no notice. A click opens the mark's popover; a retry
        // opens nothing.
        if error.code.as_deref() == Some(RESTORE_BLOCKED_MISSING_FOLDER)
            && self.local_project_wears_folder_mark(&key.project_id)
        {
            if opened_by_user {
                self.open_folder_popover_for_local_project(&key.project_id, cx);
            }
            return;
        }
        // An imported chat that continues on its first message: opening it shows its chat, where
        // that message goes, and no notice.
        if error.code.as_deref() == Some(RESTORE_BLOCKED_READ_ONLY_IMPORT) {
            return;
        }
        // CDXC:SessionChat 2026-12-05 DECISION: the user picked "no Terminal card over a chat"
        // (Q570): a session open as a chat never gets a terminal-open card. Its chat already says
        // what is wrong ("Couldn't reach Ghostex", or its saved copy's "Ghostex is busy" line) and
        // retries by itself; the card spoke of a terminal the user had not asked for.
        if self.local_session_open_as_chat(key) {
            return;
        }
        let words = terminal_open_failure_words(
            error.code.as_deref(),
            &error.message,
            error.missing_folder.as_deref(),
        );
        let words = words.for_card(&error.message);
        if self.show_terminal_not_attached(key, words.clone(), cx) {
            return;
        }
        self.dispatch_gpui_workspace_action_toast_with_details(
            "warning",
            &words.title,
            &words.sentence,
            error.message.as_str(),
            cx,
        );
    }

    /// The same for one that is on screen and nobody asked for just now: its tab says so, unless
    /// something else does.
    pub(crate) fn say_surfaced_terminal_not_attached(
        &mut self,
        key: &GpuiLocalWorkspaceSessionKey,
        error: &GpuiGxserverRpcError,
        cx: &mut gpui::Context<Self>,
    ) {
        let code = error.code.as_deref();
        let said_elsewhere = code == Some("accountUnavailable")
            || code == Some(RESTORE_BLOCKED_READ_ONLY_IMPORT)
            || code == Some(RESTORE_BLOCKED_MISSING_FOLDER)
                && self.local_project_wears_folder_mark(&key.project_id);
        if said_elsewhere || self.local_session_open_as_chat(key) {
            return;
        }
        let words =
            terminal_open_failure_words(code, &error.message, error.missing_folder.as_deref());
        self.show_terminal_not_attached(key, words.for_card(&error.message), cx);
    }

    /// Whether the session of `key` shows as a chat: its tab is in Chat mode, or it is a Native
    /// chat, which always opens as one.
    fn local_session_open_as_chat(&self, key: &GpuiLocalWorkspaceSessionKey) -> bool {
        self.local_workspace_session_mappings
            .get(key)
            .is_some_and(|session_id| self.agents_chat_mode_sessions.contains(session_id))
            || self
                .gx_store
                .core
                .presentation()
                .is_native_chat_local_session(&key.project_id, &key.session_id)
    }
}
