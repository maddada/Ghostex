//! Export: the dialog's session and the file gxserver writes for it. Ported from the old runtime's
//! `export-transcript.ts`.
//!
//! CDXC:TranscriptExport 2026-08-20 / CDXC:TranscriptExport 2026-08-24:
//! Export opens its dialog on the include-toggle options stage; the daemon call only runs
//! when the user confirms it there. This host parks which session the dialog is about (local or
//! remote), because the dialog is a separate child window with no gxserver client of its own; the
//! dialog sends only its toggles, and the exported path stays here. The export is a daemon
//! operation on the machine that runs the agent, so the path it returns is absolute on THAT
//! machine, and a remote export has nothing to reveal here.
//!
//! CDXC:TranscriptExport 2026-12-23 DECISION:
//! User (Q2393): "i don't need this handoff interface to be shown i think. we need to just call it export and put it bit hidden in the menus. to actually switch between machines or switch agents it's all done from the machine picker pill or the model picker ui". So this only writes the file. Supersedes the follow-up session it started, on the model picked in the chat's model picker (2026-09-21) or on another computer (2026-10-25).
//!
//! SEE-ALSO: apps/desktop/src/app/window/export_transcript_modal.rs (the dialog).

use ghostex_gx_core::SessionKey;
use serde_json::{Value, json};

use super::calls;
use crate::GhostexGpuiApp;
use crate::app::window::{ExportTranscriptIncludeOptions, ExportTranscriptTurnCount};

const EXPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// `countSessionTranscriptTurns`'s answer.
fn turn_count(answer: &Value) -> ExportTranscriptTurnCount {
    let number = |value: &Value| value.as_u64().map(|number| number as usize);
    match (
        answer.get("turns").and_then(number),
        answer.get("bytes").and_then(number),
        answer.get("lastTurnsBytes").and_then(Value::as_array),
    ) {
        (Some(turns), Some(whole_bytes), Some(sizes)) => ExportTranscriptTurnCount::Counted {
            turns,
            whole_bytes,
            last_turns_bytes: sizes.iter().filter_map(number).collect(),
        },
        _ => ExportTranscriptTurnCount::Failed,
    }
}

/// The session the open dialog is about.
#[derive(Clone, Debug)]
struct ExportRequest {
    request_id: String,
    session: SessionKey,
}

#[derive(Default)]
pub(crate) struct ExportTranscriptHost {
    request: Option<ExportRequest>,
    sequence: u64,
}

impl GhostexGpuiApp {
    /// Opens the Export dialog for a sidebar session id (`exportSessionTranscript`).
    pub(crate) fn git_export_session_transcript(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(session) = SessionKey::parse_sidebar_session_id(sidebar_session_id) else {
            return;
        };
        // A remote session can be exported before its row has arrived; this computer's are all here.
        let remote = !session.machine.is_local();
        let listed = self
            .gx_store
            .core
            .presentation()
            .session(&session)
            .is_some();
        if !remote && !listed {
            return;
        }
        let host = &mut self.gx_store.git.export;
        host.sequence += 1;
        let request_id = format!(
            "export-transcript-{:x}-{}",
            web_time::SystemTime::now()
                .duration_since(web_time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis())
                .unwrap_or_default(),
            host.sequence
        );
        host.request = Some(ExportRequest {
            request_id: request_id.clone(),
            session,
        });
        let message = json!({
            "canReveal": !remote,
            "modal": "exportTranscriptResult",
            "requestId": request_id,
            "type": "open",
        });
        self.open_app_modal_from_bridge(message, cx);
    }

    /// A command from the dialog (`handleGpuiExportTranscriptModalCommand`), after the dialog's
    /// field allowlist.
    pub(crate) fn git_export_transcript_modal_command(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let request_id = command
            .get("requestId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        match command.get("type").and_then(Value::as_str) {
            Some("cancelExportSessionTranscript") => {
                let host = &mut self.gx_store.git.export;
                if request_id.is_some()
                    && host.request.as_ref().map(|request| &request.request_id)
                        == request_id.as_ref()
                {
                    host.request = None;
                }
            }
            Some("runExportSessionTranscript") => {
                if let Some(request_id) = request_id {
                    let toggle = |key: &str| command.get(key).and_then(Value::as_bool);
                    self.git_run_export(
                        &request_id,
                        toggle("includeCommands") != Some(false),
                        toggle("includePatches") != Some(false),
                        toggle("includeReasoning") == Some(true),
                        toggle("finalAnswerOnly") == Some(true),
                        command.get("lastTurns").and_then(Value::as_u64),
                        cx,
                    );
                }
            }
            Some("countExportSessionTranscriptTurns") => {
                if let Some(request_id) = request_id {
                    let toggle = |key: &str| command.get(key).and_then(Value::as_bool);
                    self.git_count_export_turns(
                        &request_id,
                        ExportTranscriptIncludeOptions {
                            commands: toggle("includeCommands") == Some(true),
                            patches: toggle("includePatches") == Some(true),
                            reasoning: toggle("includeReasoning") == Some(true),
                            final_answer_only: toggle("finalAnswerOnly") == Some(true),
                        },
                        cx,
                    );
                }
            }
            _ => {}
        }
    }

    /// The dialog's Export button (`runExportSessionTranscriptForDialog`). A failure surfaces the
    /// daemon's own message inside the dialog.
    #[allow(clippy::too_many_arguments)]
    fn git_run_export(
        &mut self,
        request_id: &str,
        include_commands: bool,
        include_patches: bool,
        include_reasoning: bool,
        final_answer_only: bool,
        last_turns: Option<u64>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(request) = self
            .gx_store
            .git
            .export
            .request
            .clone()
            .filter(|request| request.request_id == request_id)
        else {
            return;
        };
        let remote = !request.session.machine.is_local();
        let target = match request.session.machine.remote_id() {
            Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                Some(target) => Some(target),
                None => {
                    return self.git_post_export_result(
                        &request.request_id,
                        Err("Remote gxserver request failed.".to_string()),
                        cx,
                    );
                }
            },
            None => None,
        };
        let mut params = json!({
            "includeCommands": include_commands,
            "includePatches": include_patches,
            "includeReasoning": include_reasoning,
            "finalAnswerOnly": final_answer_only,
            "projectId": request.session.project_id,
            "sessionId": request.session.session_id,
        });
        if let Some(last_turns) = last_turns {
            params["lastTurns"] = json!(last_turns);
        }
        cx.spawn(async move |this, cx| {
            let result = calls::call(
                target,
                "/api/exportSessionTranscript",
                params,
                remote.then_some(EXPORT_TIMEOUT),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                let still_open = this
                    .gx_store
                    .git
                    .export
                    .request
                    .as_ref()
                    .is_some_and(|open| open.request_id == request.request_id);
                if !still_open {
                    return;
                }
                let answer = result.map_err(|error| error.message).and_then(|answer| {
                    answer
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|path| !path.trim().is_empty())
                        .map(|path| (path.to_string(), !remote))
                        .ok_or_else(|| "gxserver did not return the exported file.".to_string())
                });
                this.git_post_export_result(&request.request_id, answer, cx);
            });
        })
        .detach();
    }

    /// History's count for the open dialog (`/api/countSessionTranscriptTurns` on the computer that
    /// runs the session). A computer that doesn't know the endpoint is from before the slider.
    fn git_count_export_turns(
        &mut self,
        request_id: &str,
        include: ExportTranscriptIncludeOptions,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(request) = self
            .gx_store
            .git
            .export
            .request
            .clone()
            .filter(|request| request.request_id == request_id)
        else {
            return;
        };
        let remote = !request.session.machine.is_local();
        let target = match request.session.machine.remote_id() {
            Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                Some(target) => Some(target),
                None => {
                    return self.push_gpui_export_transcript_turn_count(
                        include,
                        ExportTranscriptTurnCount::Failed,
                        cx,
                    );
                }
            },
            None => None,
        };
        let params = json!({
            "includeCommands": include.commands,
            "includePatches": include.patches,
            "includeReasoning": include.reasoning,
            "finalAnswerOnly": include.final_answer_only,
            "projectId": request.session.project_id,
            "sessionId": request.session.session_id,
        });
        cx.spawn(async move |this, cx| {
            let result = calls::call(
                target,
                "/api/countSessionTranscriptTurns",
                params,
                remote.then_some(EXPORT_TIMEOUT),
            )
            .await;
            let count = match result {
                Ok(answer) => turn_count(&answer),
                Err(error)
                    if error.code.as_deref() == Some("notFound")
                        && error.message.starts_with("No gxserver endpoint") =>
                {
                    ExportTranscriptTurnCount::Unsupported
                }
                Err(_) => ExportTranscriptTurnCount::Failed,
            };
            let _ = this.update(cx, |this, cx| {
                this.push_gpui_export_transcript_turn_count(include, count, cx);
            });
        })
        .detach();
    }

    /// The export's answer, into the open dialog; the path is held here for Reveal in Finder, so
    /// Reveal never trusts a path posted back by the dialog (`CDXC:TranscriptExport 2026-08-24`).
    fn git_post_export_result(
        &mut self,
        request_id: &str,
        result: Result<(String, bool), String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let message = match result {
            Ok((path, can_reveal)) => {
                self.pending_export_transcript_reveal_path = can_reveal.then(|| path.clone());
                let computer = self
                    .gx_store
                    .git
                    .export
                    .request
                    .as_ref()
                    .map(|request| request.session.machine.clone())
                    .filter(|_| !can_reveal)
                    .and_then(|machine| self.coordinator_remote_computer_name(&machine));
                json!({
                    "canReveal": can_reveal,
                    "computer": computer,
                    "ok": true,
                    "path": path,
                    "requestId": request_id,
                    "type": "exportSessionTranscriptResult",
                })
            }
            Err(error) => {
                self.pending_export_transcript_reveal_path = None;
                json!({
                    "canReveal": false,
                    "error": error,
                    "ok": false,
                    "requestId": request_id,
                    "type": "exportSessionTranscriptResult",
                })
            }
        };
        if self.receive_gpui_export_transcript_result(&message, cx) {
            return;
        }
        self.dispatch_open_gpui_app_modal_message(message, cx);
    }
}

#[cfg(test)]
mod turn_count_tests {
    use super::turn_count;
    use crate::app::window::ExportTranscriptTurnCount;
    use serde_json::json;

    #[test]
    fn a_count_answer_reads_as_turns_and_sizes_and_anything_else_as_failed() {
        assert_eq!(
            turn_count(&json!({"turns": 2, "bytes": 90, "lastTurnsBytes": [40, 90]})),
            ExportTranscriptTurnCount::Counted {
                turns: 2,
                whole_bytes: 90,
                last_turns_bytes: vec![40, 90],
            }
        );
        // An export's answer (a computer that wrote a file instead) is no count.
        assert_eq!(
            turn_count(&json!({"path": "/x.md", "bytes": 90})),
            ExportTranscriptTurnCount::Failed
        );
    }
}
