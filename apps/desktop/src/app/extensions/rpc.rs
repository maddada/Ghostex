use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread;
use std::time::Duration;

use futures::StreamExt as _;

use crate::app::core::*;
use crate::app::extensions::types::*;
use crate::app::helpers::{
    gpui_background_command, gpui_bundled_ghostex_cli_resource_dir, gpui_gxserver_rpc_result,
};
use crate::cef;
use crate::prelude::*;

use super::{
    GpuiExtensionBridgeResponder, GpuiExtensionCloseHandler, GpuiExtensionPermission,
    GpuiExtensionSurfaceContext, extension_permission_error_response, require_extension_permission,
};

const EXTENSION_COMMAND_OUTPUT_MAX_BYTES: usize = 4 * 1024 * 1024;

impl GhostexGpuiApp {
    pub(crate) fn handle_extension_bridge_event(
        &mut self,
        event: cef::ExtensionBridgeEvent,
        surface_context: GpuiExtensionSurfaceContext,
        responder: GpuiExtensionBridgeResponder,
        close_handler: Option<GpuiExtensionCloseHandler>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.handle_extension_bridge_event_inner(
            event,
            surface_context,
            responder,
            close_handler,
            None,
            cx,
        );
    }

    pub(crate) fn handle_extension_bridge_event_in_window(
        &mut self,
        event: cef::ExtensionBridgeEvent,
        surface_context: GpuiExtensionSurfaceContext,
        responder: GpuiExtensionBridgeResponder,
        close_handler: Option<GpuiExtensionCloseHandler>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.handle_extension_bridge_event_inner(
            event,
            surface_context,
            responder,
            close_handler,
            Some(window),
            cx,
        );
    }

    fn handle_extension_bridge_event_inner(
        &mut self,
        event: cef::ExtensionBridgeEvent,
        surface_context: GpuiExtensionSurfaceContext,
        responder: GpuiExtensionBridgeResponder,
        close_handler: Option<GpuiExtensionCloseHandler>,
        window: Option<&mut gpui::Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Ok(request) = parse_bridge_request(&event.payload) else {
            responder(error_response(
                "",
                "invalidRequest",
                "The extension request is invalid.",
            ));
            return;
        };
        let Some(extension) = self
            .extensions_snapshot
            .installed
            .get(&event.extension_id)
            .cloned()
        else {
            responder(error_response(
                &request.request_id,
                "notFound",
                "The extension is not installed.",
            ));
            return;
        };
        if !extension.enabled {
            responder(error_response(
                &request.request_id,
                "operationFailed",
                "The extension is disabled.",
            ));
            return;
        }

        let required_permission = match request.method.as_str() {
            "cli" => Some(GpuiExtensionPermission::Cli),
            "exec" => Some(GpuiExtensionPermission::Exec),
            "sessions.open" | "projects.open" => Some(GpuiExtensionPermission::SessionsOpen),
            "spaces.open" => Some(GpuiExtensionPermission::SpacesRead),
            "ui.openInbox" => Some(GpuiExtensionPermission::InboxRead),
            "agents.start" => Some(GpuiExtensionPermission::AgentsStart),
            _ => None,
        };
        if let Some(permission) = required_permission
            && let Err(error) = require_extension_permission(&extension, permission)
        {
            responder(extension_permission_error_response(
                &request.request_id,
                &event.extension_id,
                &request.method,
                error,
            ));
            return;
        }

        match request.method.as_str() {
            "context" => responder(success_response(
                &request.request_id,
                if surface_context.is_sidebar_page {
                    self.sidebar_page_context(&event.extension_id)
                } else {
                    self.extension_context_payload(&surface_context)
                },
            )),
            "settings.get" => responder(success_response(
                &request.request_id,
                serde_json::json!(extension.preferences),
            )),
            "storage.get" => {
                let Some(key) = request_text(&request.params, "key", 128) else {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Storage requires a valid key.",
                    ));
                    return;
                };
                responder(success_response(
                    &request.request_id,
                    extension
                        .storage
                        .get(key)
                        .cloned()
                        .unwrap_or(serde_json::Value::Null),
                ));
            }
            "settings.set" => {
                let Some(values) = request
                    .params
                    .get("values")
                    .and_then(serde_json::Value::as_object)
                else {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Settings values must be an object.",
                    ));
                    return;
                };
                if values
                    .values()
                    .any(|value| !value.is_string() && !value.is_boolean() && !value.is_number())
                {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Setting values must be strings, booleans, or numbers.",
                    ));
                    return;
                }
                self.run_extension_state_rpc(
                    event.extension_id,
                    request.request_id,
                    serde_json::json!({ "preferences": values }),
                    "preferences",
                    responder,
                    cx,
                );
            }
            "storage.set" => {
                let Some(key) = request_text(&request.params, "key", 128) else {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Storage requires a valid key.",
                    ));
                    return;
                };
                let value = request
                    .params
                    .get("value")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let mut storage = serde_json::Map::new();
                storage.insert(key.to_string(), value);
                self.run_extension_state_rpc(
                    event.extension_id,
                    request.request_id,
                    serde_json::json!({ "storage": storage }),
                    "storage",
                    responder,
                    cx,
                );
            }
            "ui.setBadge" => {
                let Some(lines) = request
                    .params
                    .get("lines")
                    .and_then(serde_json::Value::as_array)
                else {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Badge lines must be an array.",
                    ));
                    return;
                };
                if lines.len() > 3
                    || lines
                        .iter()
                        .any(|line| line.as_str().is_none_or(|line| line.chars().count() > 32))
                {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Badge lines must contain at most three strings of 32 characters.",
                    ));
                    return;
                }
                self.run_extension_rpc(
                    "/api/extensionBadge",
                    serde_json::json!({ "id": event.extension_id, "lines": lines }),
                    request.request_id,
                    responder,
                    cx,
                );
            }
            "ui.toast" => {
                let Some(message) = request_text(&request.params, "message", 2_000) else {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Toast message is required.",
                    ));
                    return;
                };
                // The toast is titled with the extension's name, not its id (CDXC:Notices 2026-11-06, Q1410).
                let title = if extension.title.trim().is_empty() {
                    extension.id.as_str()
                } else {
                    extension.title.as_str()
                };
                self.dispatch_gpui_workspace_action_toast("info", title, message, cx);
                responder(success_response(
                    &request.request_id,
                    serde_json::Value::Null,
                ));
            }
            "ui.close" => {
                responder(success_response(
                    &request.request_id,
                    serde_json::Value::Null,
                ));
                if let Some(close) = close_handler {
                    close();
                }
            }
            /*
            CDXC:Extensions 2026-11-19 DECISION:
            User, after the Git extension's modal got stuck on screen with no way to close it: fix closing "for any extension modal (Escape, a close button ...)". The bridge sends this when the page let an Escape through (sidebar_bridge_manifest.rs), and it closes only a modal or popup; a view or panel ignores it, since closing there would switch the window away.
            */
            "ui.escape" => {
                responder(success_response(
                    &request.request_id,
                    serde_json::Value::Null,
                ));
                if matches!(
                    surface_context.placement,
                    GpuiExtensionPlacement::Modal | GpuiExtensionPlacement::Popup
                ) && let Some(close) = close_handler
                {
                    close();
                }
            }
            // A sidebar extension's web page: the token it calls the extension API with
            // (extensions/web_blocks.rs, cef/sidebar_bridge_manifest.rs).
            "page.session" => self.run_extension_rpc(
                "/api/extensionPageToken",
                serde_json::json!({ "extension": event.extension_id }),
                request.request_id,
                responder,
                cx,
            ),
            "sessions.open" => {
                let Some(session) = request_text(&request.params, "session", 256) else {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Session reference (<projectId>:<sessionId>) is required.",
                    ));
                    return;
                };
                if let Some(window) = window {
                    self.focus_local_chat(session, window, cx);
                    responder(success_response(
                        &request.request_id,
                        serde_json::Value::Null,
                    ));
                } else {
                    responder(error_response(
                        &request.request_id,
                        "operationFailed",
                        "No active window to open the session.",
                    ));
                }
            }
            "projects.open" => {
                let Some(project) = request_text(&request.params, "project", 512) else {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Project id or path is required.",
                    ));
                    return;
                };
                if let Some(window) = window {
                    match self.open_custom_sidebar_project(project, window, cx) {
                        Ok(()) => responder(success_response(
                            &request.request_id,
                            serde_json::Value::Null,
                        )),
                        Err(message) => {
                            responder(error_response(&request.request_id, "notFound", &message))
                        }
                    }
                } else {
                    responder(error_response(
                        &request.request_id,
                        "operationFailed",
                        "No active window to open the project.",
                    ));
                }
            }
            "spaces.open" => {
                let Some(space_id) = request_text(&request.params, "spaceId", 256) else {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Space id is required.",
                    ));
                    return;
                };
                let known = self
                    .gx_store
                    .sidebar_list
                    .view()
                    .spaces
                    .iter()
                    .any(|space| space.id == space_id);
                if !known {
                    responder(error_response(
                        &request.request_id,
                        "notFound",
                        "There is no Space with this id.",
                    ));
                    return;
                }
                let before = self.gx_store_space_switch_before(&serde_json::json!({
                    "type": "selectSpace",
                    "spaceId": space_id,
                }));
                let section_key = self.gx_store.sidebar_ui.state().section_key();
                self.gx_store_apply_sidebar_ui_intent(
                    ghostex_gx_core::SidebarUiIntent::SetSectionSpace {
                        section_key,
                        space_id: space_id.to_string(),
                    },
                    cx,
                );
                if let Some(before) = before {
                    self.gx_store_restore_space_switch_focus(before, cx);
                }
                self.sync_space_tint();
                self.broadcast_extension_context_changes(cx);
                responder(success_response(
                    &request.request_id,
                    serde_json::Value::Null,
                ));
            }
            "ui.openInbox" => {
                self.open_inbox_catch_up(cx);
                responder(success_response(
                    &request.request_id,
                    serde_json::Value::Null,
                ));
            }
            "agents.start" => {
                let Some(project) = request_text(&request.params, "project", 512) else {
                    responder(error_response(
                        &request.request_id,
                        "invalidRequest",
                        "Project id or path is required.",
                    ));
                    return;
                };
                let agent = request_text(&request.params, "agent", 64).map(str::to_string);
                let draft = request_text(&request.params, "draft", 4_000).map(str::to_string);
                match self.start_custom_sidebar_session(project, agent, draft, cx) {
                    Ok(()) => responder(success_response(
                        &request.request_id,
                        serde_json::Value::Null,
                    )),
                    Err(message) => {
                        responder(error_response(&request.request_id, "notFound", &message))
                    }
                }
            }
            "page.look" => responder(success_response(
                &request.request_id,
                self.sidebar_page_look(),
            )),
            "sidebar.ready" => {
                self.note_custom_sidebar_ready(&event.extension_id);
                responder(success_response(
                    &request.request_id,
                    serde_json::Value::Null,
                ));
            }
            "sidebar.pong" => {
                let ping_id = request.params.get("id").and_then(serde_json::Value::as_u64);
                self.note_custom_sidebar_pong(&event.extension_id, ping_id);
                responder(success_response(
                    &request.request_id,
                    serde_json::Value::Null,
                ));
            }
            "cli" => {
                let cwd = self.extension_page_directory(&surface_context);
                self.run_extension_cli(request, cwd, responder, cx);
            }
            "exec" => run_extension_exec(
                request,
                self.extension_page_directory(&surface_context),
                responder,
                cx,
            ),
            _ => responder(error_response(
                &request.request_id,
                "invalidRequest",
                "Unknown extension bridge method.",
            )),
        }
    }

    fn run_extension_state_rpc(
        &mut self,
        id: String,
        request_id: String,
        patch: serde_json::Value,
        result_field: &'static str,
        responder: GpuiExtensionBridgeResponder,
        cx: &mut gpui::Context<Self>,
    ) {
        let params = serde_json::json!({ "id": id, "patch": patch });
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move {
                    extension_rpc_result("/api/updateExtensionState", &params).and_then(|value| {
                        value
                            .get("extension")
                            .and_then(|value| value.get("state"))
                            .and_then(|value| value.get(result_field))
                            .cloned()
                            .ok_or_else(|| "gxserver returned invalid extension state.".to_string())
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                responder(result_response(&request_id, result));
                this.refresh_extensions_in_background(cx);
            });
        })
        .detach();
    }

    fn run_extension_rpc(
        &mut self,
        path: &'static str,
        params: serde_json::Value,
        request_id: String,
        responder: GpuiExtensionBridgeResponder,
        cx: &mut gpui::Context<Self>,
    ) {
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move { extension_rpc_result(path, &params) })
                .await;
            let _ = this.update(cx, |this, cx| {
                responder(result_response(&request_id, result));
                this.refresh_extensions_in_background(cx);
            });
        })
        .detach();
    }

    fn extension_page_directory(&self, surface: &GpuiExtensionSurfaceContext) -> Option<PathBuf> {
        let project = self.extension_page_project(surface);
        crate::app::helpers::gpui_active_local_project_directory(project).map(Path::to_path_buf)
    }

    fn run_extension_cli(
        &mut self,
        request: ExtensionBridgeRequest,
        cwd: Option<PathBuf>,
        responder: GpuiExtensionBridgeResponder,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(verb) = request_text(&request.params, "verb", 128)
            .filter(|verb| !verb.chars().any(char::is_whitespace))
            .map(str::to_string)
        else {
            responder(error_response(
                &request.request_id,
                "invalidRequest",
                "CLI verb is invalid.",
            ));
            return;
        };
        let Some(args) = request
            .params
            .get("args")
            .and_then(serde_json::Value::as_array)
            .and_then(|args| {
                args.iter()
                    .map(|arg| arg.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
            })
        else {
            responder(error_response(
                &request.request_id,
                "invalidRequest",
                "CLI args must be strings.",
            ));
            return;
        };
        let request_id = request.request_id;
        let background = cx.background_executor().clone();
        cx.spawn(async move |_this, _cx| {
            let result = background
                .spawn(async move { run_ghostex_cli(&verb, &args, cwd.as_deref()) })
                .await;
            responder(result_response(&request_id, result));
        })
        .detach();
    }
}

#[derive(Clone)]
struct ExtensionBridgeRequest {
    request_id: String,
    method: String,
    params: serde_json::Value,
}

fn parse_bridge_request(payload: &str) -> Result<ExtensionBridgeRequest, ()> {
    let value: serde_json::Value = serde_json::from_str(payload).map_err(|_| ())?;
    let object = value.as_object().ok_or(())?;
    let request_id = request_text(&value, "requestId", 128)
        .ok_or(())?
        .to_string();
    let method = request_text(&value, "method", 64).ok_or(())?.to_string();
    let params = object
        .get("params")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    if !params.is_object() {
        return Err(());
    }
    Ok(ExtensionBridgeRequest {
        request_id,
        method,
        params,
    })
}

fn request_text<'a>(value: &'a serde_json::Value, key: &str, max_chars: usize) -> Option<&'a str> {
    value
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.chars().count() <= max_chars)
}

pub(crate) fn extension_rpc_result(
    path: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    gpui_gxserver_rpc_result(path, params, Duration::from_secs(30))
}

fn success_response(request_id: &str, result: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "requestId": request_id, "ok": true, "result": result })
}

fn error_response(request_id: &str, code: &str, message: &str) -> serde_json::Value {
    serde_json::json!({
        "requestId": request_id,
        "ok": false,
        "error": { "code": code, "message": message },
    })
}

fn result_response(
    request_id: &str,
    result: Result<serde_json::Value, String>,
) -> serde_json::Value {
    match result {
        Ok(value) => success_response(request_id, value),
        Err(_) => error_response(
            request_id,
            "operationFailed",
            "The extension operation failed.",
        ),
    }
}

fn ghostex_cli_executable() -> Result<PathBuf, String> {
    if let Ok(directory) = gpui_bundled_ghostex_cli_resource_dir() {
        return Ok(directory.join(if cfg!(target_os = "windows") {
            "ghostex.exe"
        } else {
            "ghostex"
        }));
    }
    let current = std::env::current_exe().map_err(|_| "Ghostex CLI is unavailable.".to_string())?;
    let sibling = current.with_file_name(if cfg!(target_os = "windows") {
        "ghostex.exe"
    } else {
        "ghostex"
    });
    sibling
        .is_file()
        .then_some(sibling)
        .ok_or_else(|| "Ghostex CLI is unavailable.".to_string())
}

fn run_ghostex_cli(
    verb: &str,
    args: &[String],
    cwd: Option<&Path>,
) -> Result<serde_json::Value, String> {
    let mut command = gpui_background_command(ghostex_cli_executable()?);
    crate::restore_wayland_display_for_process_command(&mut command);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = command
        .arg(verb)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "Could not run the Ghostex CLI.".to_string())?;
    Ok(serde_json::json!({
        "exitCode": output.status.code().unwrap_or(-1),
        "stdout": bounded_output(&output.stdout),
        "stderr": bounded_output(&output.stderr),
    }))
}

enum ExecMessage {
    Chunk(&'static str, String),
    Finished(i32),
    Failed,
}

fn run_extension_exec(
    request: ExtensionBridgeRequest,
    project_directory: Option<PathBuf>,
    responder: GpuiExtensionBridgeResponder,
    cx: &mut gpui::Context<GhostexGpuiApp>,
) {
    let Some(command) = request_text(&request.params, "command", 128 * 1024).map(str::to_string)
    else {
        responder(error_response(
            &request.request_id,
            "invalidRequest",
            "Command is required.",
        ));
        return;
    };
    let cwd = request
        .params
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .map(|path| {
            if path.is_relative() {
                project_directory.as_ref().map(|base| base.join(&path))
            } else {
                Some(path)
            }
        })
        .unwrap_or(project_directory);
    let Some(cwd) = cwd else {
        responder(error_response(
            &request.request_id,
            "invalidRequest",
            "Open a local project or provide an absolute working directory for this command.",
        ));
        return;
    };
    if !cwd.is_dir() {
        responder(error_response(
            &request.request_id,
            "invalidRequest",
            "Working directory does not exist.",
        ));
        return;
    }
    let request_id = request.request_id;
    let (sender, mut receiver) = futures::channel::mpsc::unbounded();
    thread::spawn(move || run_streaming_command(&command, Some(&cwd), sender));
    cx.spawn(async move |_this, _cx| {
        let mut stdout = String::new();
        let mut stderr = String::new();
        while let Some(message) = receiver.next().await {
            match message {
                ExecMessage::Chunk(stream, text) => {
                    let target = if stream == "stdout" {
                        &mut stdout
                    } else {
                        &mut stderr
                    };
                    if target.len() < EXTENSION_COMMAND_OUTPUT_MAX_BYTES {
                        let remaining = EXTENSION_COMMAND_OUTPUT_MAX_BYTES - target.len();
                        target.extend(text.chars().take(remaining));
                    }
                    responder(serde_json::json!({
                        "requestId": request_id,
                        "chunk": { "stream": stream, "text": text },
                    }));
                }
                ExecMessage::Finished(exit_code) => {
                    responder(success_response(
                        &request_id,
                        serde_json::json!({
                            "exitCode": exit_code,
                            "stdout": stdout,
                            "stderr": stderr,
                        }),
                    ));
                    break;
                }
                ExecMessage::Failed => {
                    responder(error_response(
                        &request_id,
                        "operationFailed",
                        "Could not run the command.",
                    ));
                    break;
                }
            }
        }
    })
    .detach();
}

fn run_streaming_command(
    command: &str,
    cwd: Option<&Path>,
    sender: futures::channel::mpsc::UnboundedSender<ExecMessage>,
) {
    #[cfg(target_os = "windows")]
    let mut process = {
        let mut command_process = gpui_background_command("powershell.exe");
        command_process.args(["-NoProfile", "-Command", command]);
        command_process
    };
    #[cfg(not(target_os = "windows"))]
    let mut process = {
        let mut command_process = gpui_background_command("/bin/zsh");
        crate::restore_wayland_display_for_process_command(&mut command_process);
        command_process.args(["-lc", command]);
        command_process
    };
    if let Some(cwd) = cwd {
        process.current_dir(cwd);
    }
    let Ok(mut child) = process
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    else {
        let _ = sender.unbounded_send(ExecMessage::Failed);
        return;
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_sender = sender.clone();
    let stdout_thread = thread::spawn(move || stream_pipe(stdout, "stdout", stdout_sender));
    let stderr_sender = sender.clone();
    let stderr_thread = thread::spawn(move || stream_pipe(stderr, "stderr", stderr_sender));
    let status = child.wait();
    let _ = stdout_thread.join();
    let _ = stderr_thread.join();
    match status {
        Ok(status) => {
            let _ = sender.unbounded_send(ExecMessage::Finished(status.code().unwrap_or(-1)));
        }
        Err(_) => {
            let _ = sender.unbounded_send(ExecMessage::Failed);
        }
    }
}

fn stream_pipe(
    pipe: Option<impl std::io::Read>,
    stream: &'static str,
    sender: futures::channel::mpsc::UnboundedSender<ExecMessage>,
) {
    let Some(pipe) = pipe else {
        return;
    };
    use std::io::Read as _;
    let mut reader = BufReader::new(pipe);
    let mut buffer = [0_u8; 8 * 1024];
    loop {
        let Ok(count) = reader.read(&mut buffer) else {
            break;
        };
        if count == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&buffer[..count]).into_owned();
        let _ = sender.unbounded_send(ExecMessage::Chunk(stream, text));
    }
}

fn bounded_output(bytes: &[u8]) -> String {
    String::from_utf8_lossy(&bytes[..bytes.len().min(EXTENSION_COMMAND_OUTPUT_MAX_BYTES)])
        .into_owned()
}
