//! A session's links: opening one where Settings says, removing one, and linking a suggested one.
//!
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/link_chips.rs and
//! apps/desktop/src/app/native_sidebar/links_list.rs (what sends these),
//! server/src/server/route_http/session_links.rs (`/api/addSessionLink`, `/api/removeSessionLink`).

use ghostex_gx_core::SessionKey;
use serde_json::{Value, json};

use super::gx_rpc;
use super::gx_rpc_with_timeout;
use crate::GhostexGpuiApp;
use crate::app::model::{GpuiBrowserRendererOpenReuse, GpuiSidebarOpenBrowserUrlMessage};

/// A merge or a Fix task runs several `gh` calls on the server (the repo's merge method, the
/// failing logs), each allowed up to 45 seconds.
const PULL_REQUEST_RPC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

impl GhostexGpuiApp {
    /// Answers `showSessionLinks {sessionId}`, `openSessionLink {url, sessionId}`, `removeSessionLink {sessionId, key}`, `removeSessionLinks {sessionId, keys}`,
    /// `restoreSessionLink {sessionId, key}`, `pinSessionLink {sessionId, key, pinned}` and
    /// `addSessionLink {sessionId, link}`, `watchSessionLink {sessionId, key, watched}`,
    /// `sessionPullRequestAction {sessionId, key, action}` and
    /// `sessionPullRequestTask {sessionId, key, kind}`; the session is named by its sidebar id.
    pub(crate) fn gx_store_run_session_links(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        match command.get("type").and_then(Value::as_str) {
            Some("setSessionLinksFolded") => {
                let (Some(section), Some(folded)) = (
                    command.get("section").and_then(Value::as_str),
                    command.get("folded").and_then(Value::as_bool),
                ) else {
                    return true;
                };
                let mut sections =
                    crate::app::native_sidebar::links_list::folded_session_link_groups();
                sections.retain(|known| known != section);
                if folded {
                    sections.push(section.to_string());
                }
                // A browser page has no settings write (its Settings patch answers with a toast),
                // so its folds live in the page's own copy of the settings until it reloads.
                #[cfg(ghostex_web)]
                {
                    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
                    let mut object = settings.object().clone();
                    object.insert("sessionLinksFoldedGroups".to_string(), json!(sections));
                    crate::shared_settings::install(object);
                    cx.notify();
                }
                #[cfg(not(ghostex_web))]
                self.handle_gpui_app_modal_update_settings_patch_message(
                    &json!({
                        "patch": { "sessionLinksFoldedGroups": sections },
                        "source": "sessionLinks:fold",
                    }),
                    cx,
                );
                true
            }
            // The row's menu, while the sidebar shows no links (`sidebarSessionLinks` Off).
            Some("showSessionLinks") => {
                if let Some(session_id) = command.get("sessionId").and_then(Value::as_str) {
                    self.native_sidebar.links_card_from_menu = true;
                    self.open_session_links_card(session_id.to_string(), cx);
                }
                true
            }
            Some("openSessionLink") => {
                if let Some(url) = command
                    .get("url")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
                {
                    let session_id = command.get("sessionId").and_then(Value::as_str);
                    self.open_session_link(url.to_string(), session_id, cx);
                }
                true
            }
            // Every suggestion's ×: each key is removed by its own `/api/removeSessionLink`, one
            // after the other, because gxserver reads and writes a session's links whole for each.
            Some("removeSessionLinks") => {
                let Some(session) = command
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .and_then(SessionKey::parse_sidebar_session_id)
                else {
                    return true;
                };
                let Some(remote) = self.session_links_machine(&session) else {
                    return true;
                };
                let keys: Vec<Value> = command
                    .get("keys")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                cx.spawn(async move |this, cx| {
                    for key in keys {
                        let params = json!({
                            "projectId": session.project_id,
                            "sessionId": session.session_id,
                            "key": key,
                        });
                        if let Err(error) =
                            gx_rpc(remote.clone(), "/api/removeSessionLink", params).await
                        {
                            let _ = this.update(cx, |this, cx| {
                                this.dispatch_gpui_workspace_action_toast(
                                    "error",
                                    "Couldn't remove the links",
                                    &error.message,
                                    cx,
                                );
                            });
                            break;
                        }
                    }
                })
                .detach();
                true
            }
            // Merge, Ready for review or Close on a PR row (Q5404): gxserver runs it with the
            // machine's own gh, and the toast says how it went.
            Some("sessionPullRequestAction") => {
                let Some(session) = command
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .and_then(SessionKey::parse_sidebar_session_id)
                else {
                    return true;
                };
                let Some(remote) = self.session_links_machine(&session) else {
                    return true;
                };
                let action = command
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let failure = match action.as_str() {
                    "merge" => "Couldn't merge the PR",
                    "ready" => "Couldn't mark the PR ready",
                    _ => "Couldn't close the PR",
                };
                let params = json!({
                    "projectId": session.project_id,
                    "sessionId": session.session_id,
                    "key": command.get("key").cloned().unwrap_or(Value::Null),
                    "action": action,
                });
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc_with_timeout(
                        remote,
                        "/api/sessionPullRequestAction",
                        params,
                        PULL_REQUEST_RPC_TIMEOUT,
                    )
                    .await;
                    let _ = this.update(cx, |this, cx| match answer {
                        Ok(answer) => {
                            let result = answer.get("result").unwrap_or(&answer);
                            let message = result
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("Done.")
                                .to_string();
                            this.dispatch_gpui_workspace_action_toast("info", &message, "", cx);
                        }
                        Err(error) => this.dispatch_gpui_workspace_action_toast(
                            "error",
                            failure,
                            &error.message,
                            cx,
                        ),
                    });
                })
                .detach();
                true
            }
            // Fix or Resolve on a PR row (Q5403): gxserver writes the task and it goes after
            // what is in the session's chat box, for the person to read and send.
            Some("sessionPullRequestTask") => {
                let Some(session) = command
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .and_then(SessionKey::parse_sidebar_session_id)
                else {
                    return true;
                };
                let Some(remote) = self.session_links_machine(&session) else {
                    return true;
                };
                let params = json!({
                    "projectId": session.project_id,
                    "sessionId": session.session_id,
                    "key": command.get("key").cloned().unwrap_or(Value::Null),
                    "kind": command.get("kind").cloned().unwrap_or(Value::Null),
                });
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc_with_timeout(
                        remote,
                        "/api/sessionPullRequestTask",
                        params,
                        PULL_REQUEST_RPC_TIMEOUT,
                    )
                    .await;
                    let _ = this.update(cx, |this, cx| match answer {
                        Ok(answer) => {
                            let result = answer.get("result").unwrap_or(&answer);
                            let text = result
                                .get("text")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            this.put_pull_request_task_in_chat(&session, &text, cx);
                        }
                        Err(error) => this.dispatch_gpui_workspace_action_toast(
                            "error",
                            "Couldn't write the task",
                            &error.message,
                            cx,
                        ),
                    });
                })
                .detach();
                true
            }
            Some(
                kind @ ("removeSessionLink" | "addSessionLink" | "restoreSessionLink"
                | "pinSessionLink" | "watchSessionLink"),
            ) => {
                let Some(session) = command
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .and_then(SessionKey::parse_sidebar_session_id)
                else {
                    return true;
                };
                let Some(remote) = self.session_links_machine(&session) else {
                    return true;
                };
                let (path, params, failure) = if kind == "pinSessionLink" {
                    (
                        "/api/pinSessionLink",
                        json!({
                            "projectId": session.project_id,
                            "sessionId": session.session_id,
                            "key": command.get("key").cloned().unwrap_or(Value::Null),
                            "pinned": command.get("pinned").and_then(Value::as_bool).unwrap_or(true),
                        }),
                        "Couldn't pin the link",
                    )
                } else if kind == "watchSessionLink" {
                    (
                        "/api/watchSessionLink",
                        json!({
                            "projectId": session.project_id,
                            "sessionId": session.session_id,
                            "key": command.get("key").cloned().unwrap_or(Value::Null),
                            "watched": command.get("watched").and_then(Value::as_bool).unwrap_or(true),
                        }),
                        "Couldn't change Watch for the PR",
                    )
                } else if kind == "restoreSessionLink" {
                    (
                        "/api/restoreSessionLink",
                        json!({
                            "projectId": session.project_id,
                            "sessionId": session.session_id,
                            "key": command.get("key").cloned().unwrap_or(Value::Null),
                        }),
                        "Couldn't restore the link",
                    )
                } else if kind == "removeSessionLink" {
                    (
                        "/api/removeSessionLink",
                        json!({
                            "projectId": session.project_id,
                            "sessionId": session.session_id,
                            "key": command.get("key").cloned().unwrap_or(Value::Null),
                        }),
                        "Couldn't remove the link",
                    )
                } else {
                    (
                        "/api/addSessionLink",
                        json!({
                            "projectId": session.project_id,
                            "sessionId": session.session_id,
                            "link": command.get("link").cloned().unwrap_or(Value::Null),
                            "source": "user",
                        }),
                        "Couldn't link it",
                    )
                };
                cx.spawn(async move |this, cx| {
                    if let Err(error) = gx_rpc(remote, path, params).await {
                        let _ = this.update(cx, |this, cx| {
                            this.dispatch_gpui_workspace_action_toast(
                                "error",
                                failure,
                                &error.message,
                                cx,
                            );
                        });
                    }
                })
                .detach();
                true
            }
            _ => false,
        }
    }

    /// A Fix or Resolve task in the session's chat box, after what is there; when the session has
    /// no chat in this window, on the clipboard with a toast that says so.
    fn put_pull_request_task_in_chat(
        &mut self,
        session: &SessionKey,
        text: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if text.trim().is_empty() {
            return;
        }
        // The browser build keeps one chat view per session it shows.
        #[cfg(ghostex_web)]
        let put = match self.native_chats.get(session).map(|(_, view)| view.clone()) {
            Some(view) => {
                view.update(cx, |view, cx| view.append_prompt(text, cx));
                true
            }
            None => false,
        };
        #[cfg(not(ghostex_web))]
        let put = match self.session_popup_shell_session(session) {
            Some(shell) => {
                self.append_to_session_chat_composer(shell, text, cx);
                true
            }
            None => false,
        };
        if !put {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
            self.dispatch_gpui_workspace_action_toast(
                "info",
                "Task copied",
                "Open the chat and paste it there.",
                cx,
            );
        }
    }

    /// Opens a PR, issue or Linear page in Ghostex's Browser, or in the default browser when
    /// Settings > General > Browser > Open session links in says so.
    ///
    /// CDXC:SessionLinks 2026-10-24 DECISION:
    /// User: "user can pick to open in embedded or external browser in settings (default to embedded)" (`sessionLinkOpenTarget`: `embedded` or `external`). A Work mode card's own chips keep opening the ticket in the Work view (CDXC:WorkMode 2026-10-09).
    /// A session's links list just opened (its card, the header's "+N" list): gxserver reads its
    /// links now instead of on their usual schedule (`/api/refreshSessionLinks`,
    /// server/src/server/session_links_sync.rs `want_session_links_now`).
    pub(crate) fn want_session_links_now(&self, key: &SessionKey, cx: &mut gpui::Context<Self>) {
        let Some(remote) = self.session_links_machine(key) else {
            return;
        };
        let params = json!({ "projectId": key.project_id, "sessionId": key.session_id });
        cx.spawn(async move |_, _| {
            let _ = gx_rpc(remote, "/api/refreshSessionLinks", params).await;
        })
        .detach();
    }

    /// The gxserver that owns `session`'s links: `Some(None)` for this computer's,
    /// `Some(Some(tunnel))` for a remote machine's while its tunnel is up, `None` while it is not.
    ///
    /// CDXC:SessionLinks 2026-10-27 WHY:
    /// The links card's pin, remove and undo, a suggestion's link and the card's refresh were sent only for this computer's sessions, so a remote machine's session opened no card and its links could not be changed. They go to the machine that owns the session, like a remote row's sleep or close (gx_store/sidebar_remote.rs); its gxserver allows these calls from a remote client (server/src/protocol.rs).
    pub(crate) fn session_links_machine(
        &self,
        session: &SessionKey,
    ) -> Option<Option<crate::app::model::GpuiRemoteGxserverRequestTarget>> {
        match session.machine.remote_id() {
            None => Some(None),
            Some(machine_id) => self
                .gpui_remote_gxserver_request_target(machine_id)
                .map(Some),
        }
    }

    /// `session_id` (a sidebar session id) is the session whose link it is: the page opens in its
    /// project (`gx_store_open_browser_url_in_session_project`).
    pub(crate) fn open_session_link(
        &mut self,
        url: String,
        session_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        if crate::app::slack_links::open_clicked(&url, None, cx) {
            return;
        }
        let external = crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get("sessionLinkOpenTarget")
            .and_then(Value::as_str)
            == Some("external");
        // Without the built-in browser the link goes straight out, with no project switch first
        // (CDXC:CefRuntime 2026-12-08 in app/helpers/web_runtime_removed.rs).
        #[cfg(not(ghostex_web))]
        let external = external || crate::app::helpers::web_runtime_removed::web_runtime_removed();
        if external {
            crate::app::helpers::gpui_open_external_url(&url, cx);
            return;
        }
        let message = GpuiSidebarOpenBrowserUrlMessage {
            url,
            reuse: GpuiBrowserRendererOpenReuse::Exact,
            from_quick_header: false,
            project_id: None,
        };
        self.gx_store_open_browser_url_in_session_project(message, session_id, cx);
    }
}
