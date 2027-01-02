//! Opening a chat's file in a browser: Open in Embedded Browser and Open in External Browser on a
//! file link, and a click on an HTML, SVG or PDF link while Settings > File opening says Browser.
//! The computer that has the file hands out a link to it (`browserLink`,
//! server/src/project_docs/browser_link.rs, where the user's decision is), which this computer's
//! Browser or the system browser opens, through the connection for a chat on another computer.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::Window;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::machine_urls::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::helpers::titlebar::urls_and_sessions::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::runtime_state::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::session_chat_context_menu::{
    GpuiSessionChatFileResolutionError, resolve_session_chat_file,
};
use crate::app::switch_requests::AgentShow;
use crate::app::window::toast::*;
use crate::prelude::*;
use crate::shared_settings;

/// Where a browser link is asked for and opened.
enum BrowserLinkComputer {
    Local {
        project_id: String,
    },
    Remote {
        key: GpuiRemoteAttachSessionKey,
        target: GpuiRemoteGxserverRequestTarget,
    },
}

impl GhostexGpuiApp {
    /// Open in Embedded Browser (`external: Some(false)`), Open in External Browser
    /// (`Some(true)`), or where web links open (`None`: an older chat core's single row).
    pub(crate) fn open_session_chat_file_in_browser(
        &mut self,
        session_id: TerminalSessionId,
        path: &str,
        external: Option<bool>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let trimmed = path.trim();
        if trimmed.is_empty() || trimmed.chars().count() > GPUI_PROJECT_CONTRACT_STRING_MAX_CHARS {
            return;
        }
        let external = external.unwrap_or_else(|| {
            !shared_settings::shared_sidebar_settings_snapshot().web_links_open_in_app()
        });
        if let Some(key) = self.remote_chat_file_key(session_id) {
            self.open_remote_chat_file_in_browser(key, trimmed, external, window, cx);
            return;
        }
        let context = match self.session_chat_file_resolution_context(session_id) {
            Ok(context) => context,
            Err(_) => {
                self.report_session_chat_file_open_failure(
                    "That session's project folder is unavailable.",
                    cx,
                );
                return;
            }
        };
        let gx_session_id = self.local_gx_session_id(session_id);
        let trimmed = trimmed.to_string();
        let path = trimmed.clone();
        let background = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let resolved = background
                .spawn(async move { resolve_session_chat_file(context, &path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match resolved {
                Ok(resolved) if !resolved.is_directory => this.open_local_file_in_browser(
                    resolved.project_id,
                    gx_session_id,
                    resolved.file_path,
                    external,
                    None,
                    window,
                    cx,
                ),
                Ok(_) | Err(GpuiSessionChatFileResolutionError::NotFile) => {
                    this.report_session_chat_file_open_failure("That path is not a file.", cx)
                }
                Err(GpuiSessionChatFileResolutionError::InvalidPath) => {}
                Err(GpuiSessionChatFileResolutionError::ProjectUnavailable) => this
                    .report_session_chat_file_open_failure(
                        "That session's project folder is unavailable.",
                        cx,
                    ),
                Err(GpuiSessionChatFileResolutionError::NotFound) => {
                    this.copy_unresolved_session_chat_file_path(&trimmed, cx)
                }
            });
        })
        .detach();
    }

    /// A file of this computer, in a browser through this computer's gxserver. `session` is the
    /// gxserver session whose chat names a file outside the project.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_local_file_in_browser(
        &mut self,
        project_id: String,
        session: Option<String>,
        file_path: PathBuf,
        external: bool,
        agent_show: Option<AgentShow>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let path = file_path.to_string_lossy().into_owned();
        self.request_browser_link(
            BrowserLinkComputer::Local { project_id },
            session,
            path,
            &file_path,
            external,
            agent_show,
            window,
            cx,
        );
    }

    /// A file of a chat on another computer, through that computer's gxserver and this
    /// computer's connection to it.
    pub(crate) fn open_remote_chat_file_in_browser(
        &mut self,
        key: GpuiRemoteAttachSessionKey,
        path: &str,
        external: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(target) = self.gpui_remote_gxserver_request_target(&key.remote_machine_id) else {
            let computer = gpui_remote_machine_name_from_settings(&key.remote_machine_id)
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "The session's computer".to_string());
            self.report_session_chat_file_open_failure(
                &format!("{computer} is offline or not connected. Reconnect it, then try again."),
                cx,
            );
            return;
        };
        let session = Some(key.session_id.clone());
        let display = PathBuf::from(path);
        self.request_browser_link(
            BrowserLinkComputer::Remote { key, target },
            session,
            path.to_string(),
            &display,
            external,
            None,
            window,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn request_browser_link(
        &mut self,
        computer: BrowserLinkComputer,
        session: Option<String>,
        path: String,
        display: &Path,
        external: bool,
        agent_show: Option<AgentShow>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let keep_keyboard = agent_show.is_some();
        let mut params = serde_json::json!({
            "action": "browserLink",
            "path": path,
        });
        if let Some(session) = session.filter(|session| !session.is_empty()) {
            params["sessionId"] = serde_json::json!(session);
        }
        let (local_project_id, remote) = match computer {
            BrowserLinkComputer::Local { project_id } => {
                params["projectId"] = serde_json::json!(project_id);
                (Some(project_id), None)
            }
            BrowserLinkComputer::Remote { key, target } => {
                params["projectId"] = serde_json::json!(key.project_id);
                (None, Some((key, target)))
            }
        };
        let destination = if external { "your browser" } else { "Browser" };
        self.report_session_chat_file_opening(destination, display, cx);
        let background = cx.background_executor().clone();
        let request_remote = remote.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = background
                .spawn(async move {
                    match request_remote {
                        Some((_, target)) => gpui_remote_gxserver_rpc_result(
                            &target,
                            "/api/runProjectDocsAction",
                            &params,
                            Duration::from_secs(30),
                        ),
                        None => gpui_gxserver_rpc_result(
                            "/api/runProjectDocsAction",
                            &params,
                            Duration::from_secs(30),
                        ),
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let link = match &answer {
                    Ok(value) => value
                        .get("linkPath")
                        .and_then(serde_json::Value::as_str)
                        .filter(|link| link.starts_with('/')),
                    Err(_) => None,
                };
                let Some(link) = link else {
                    this.remove_gpui_app_toast(GPUI_SESSION_CHAT_FILE_OPENING_TOAST_ID, cx);
                    let reason = browser_link_failure(&answer, remote.as_ref().map(|(key, _)| key));
                    this.report_session_chat_file_open_failure(&reason, cx);
                    this.restore_show(agent_show, cx);
                    return;
                };
                match remote {
                    // The system browser reaches the other computer's gxserver through this
                    // computer's tunnel; the Browser opens that computer's own address in a tab
                    // of its project, which the Browser reaches the same way.
                    Some((_, target)) if external => {
                        let url = format!("http://127.0.0.1:{}{link}", target.local_port);
                        if let Err(error) = gpui_open_external_http_url(&url) {
                            this.report_session_chat_file_open_failure(&error, cx);
                        }
                    }
                    Some((key, target)) => {
                        let url = format!(
                            "http://127.0.0.1:{}{link}",
                            gpui_remote_gxserver_port(&target.machine_id, &target.execution_target)
                        );
                        this.open_remote_machine_loopback_link(
                            &url,
                            GpuiRemoteProjectReference {
                                remote_machine_id: key.remote_machine_id,
                                project_id: key.project_id,
                            },
                            cx,
                        );
                    }
                    None => {
                        let url = format!(
                            "http://{GPUI_GXSERVER_LOCAL_API_HOST}:{}{link}",
                            gpui_local_gxserver_api_port()
                        );
                        if external {
                            if let Err(error) = gpui_open_external_http_url(&url) {
                                this.report_session_chat_file_open_failure(&error, cx);
                            }
                        } else {
                            if let Some(show) = &agent_show
                                && !this.agent_show_allows_file(
                                    show,
                                    local_project_id.as_deref().unwrap_or_default(),
                                    shared_settings::SharedFileOpenTarget::Browser,
                                    window,
                                    cx,
                                )
                            {
                                this.restore_show(Some(show.clone()), cx);
                                return;
                            }
                            let previous_press = this.agent_show_press;
                            this.agent_show_press = keep_keyboard;
                            this.open_browser_url_from_renderer_command(
                                GpuiSidebarOpenBrowserUrlMessage {
                                    url,
                                    // An agent's --show of the same file brings its tab to the
                                    // front and loads it anew instead of adding a second one.
                                    reuse: if keep_keyboard {
                                        GpuiBrowserRendererOpenReuse::Exact
                                    } else {
                                        GpuiBrowserRendererOpenReuse::None
                                    },
                                    from_quick_header: false,
                                    project_id: local_project_id,
                                },
                                window,
                                cx,
                            );
                            this.agent_show_press = previous_press;
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// The gxserver id of a session of this computer, which gxserver asks the chat of.
    fn local_gx_session_id(&self, session_id: TerminalSessionId) -> Option<String> {
        match self.workspace_terminal_key_for_shell_session(session_id)? {
            GpuiWorkspaceTerminalSessionKey::Local(key) => Some(key.session_id),
            GpuiWorkspaceTerminalSessionKey::Remote(_) => None,
        }
    }
}

/// Why no link came back: gxserver's own reason, a computer too old for browser links, or one
/// that could not be reached.
fn browser_link_failure(
    answer: &Result<serde_json::Value, String>,
    remote: Option<&GpuiRemoteAttachSessionKey>,
) -> String {
    let computer = || {
        remote
            .and_then(|key| gpui_remote_machine_name_from_settings(&key.remote_machine_id))
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "The session's computer".to_string())
    };
    match answer {
        Ok(value) => match value.get("error").and_then(serde_json::Value::as_str) {
            // A gxserver from before browser links refuses the action (project_docs/actions.rs).
            Some("Unsupported Files action.") if remote.is_some() => format!(
                "{} runs an older Ghostex that can't open files in a browser. Update Ghostex there, then try again.",
                computer()
            ),
            Some(error) if !error.trim().is_empty() => error.to_string(),
            // Or answers it as an ordinary Files request, without a link.
            _ if remote.is_some() => format!(
                "{} runs an older Ghostex that can't open files in a browser. Update Ghostex there, then try again.",
                computer()
            ),
            _ => "Ghostex couldn't make a browser link for this file.".to_string(),
        },
        Err(_) if remote.is_some() => format!(
            "Couldn't reach {}. Check that it is on and connected, then try again.",
            computer()
        ),
        Err(error) => error.clone(),
    }
}
