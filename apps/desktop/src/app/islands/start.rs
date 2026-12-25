//! Terminals of the strip that run something: what the top row's Start runs, and an extension that
//! is a program of the terminal. Classic runs the first in its Commands pane
//! (titlebar/action_execution.rs).

use std::path::PathBuf;
use std::time::Duration;

use ghostex_gx_core::{ProjectKey, SessionKey, created_session, terminal_create_params};
use ghostex_islands_core::ContentId;
use gpui::Context;
use serde_json::json;

use super::chats::shell_id;
use crate::COMMAND_ACTION_STATUS_POLL_INTERVAL;
use crate::GhostexGpuiApp;
use crate::app::gx_store::{gx_rpc, gx_rpc_with_timeout};
use crate::app::helpers::*;
use crate::app::model::*;
use crate::app::session_chat::run_in_terminal::CLEAR_PROMPT_LINE;

const TIMEOUT: Duration = Duration::from_secs(30);

/// A second press of Run in terminal this soon after the first is not meant.
const PRESSED_TWICE: Duration = Duration::from_secs(2);

/// Answers of a server that turned the request down before it typed anything. `terminalBusy` is
/// another one, after which the next terminal is tried.
const TURNED_DOWN: [&str; 6] = [
    "approvalRequired",
    "approvalDenied",
    "ownerApprovalNeeded",
    "forbidden",
    "unauthorized",
    "notFound",
];

/// A chat's command for a terminal. `submit` presses Enter after it.
#[derive(Clone, PartialEq)]
pub(super) struct ChatCommand {
    chat: SessionKey,
    command: String,
    submit: bool,
}

/// What a terminal runs.
pub(crate) struct Run {
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) working_directory: Option<String>,
}

/// One time that Start ran an Action.
struct Started {
    command_id: String,
    run_id: String,
    /// Its shell writes there that it runs, and how it ended.
    status_file: PathBuf,
    sound: bool,
}

impl GhostexGpuiApp {
    /// Runs an Action of the project in view as a terminal of its strip. One it has there already
    /// starts anew where it is.
    pub(crate) fn islands_start(
        &mut self,
        action: &GpuiTitlebarAction,
        command: &str,
        cx: &mut Context<Self>,
    ) {
        let project = self
            .view_project_id()
            .and_then(ProjectKey::parse_workspace_project_id);
        let Some(project) = project else {
            return self.terminal_did_not_start("Choose a project in the sidebar first.", cx);
        };
        let command_id = action.command_id.as_str();
        let title = action.command_title();
        if action.run_mode == GpuiTitlebarActionRunMode::Debug {
            // It says what it runs.
            let line = gpui_shell_single_quote(&format!("$ {command}"));
            let run = Run {
                title: format!("Debug: {title}"),
                text: format!("printf '%s\\n' {line}\n{command}"),
                working_directory: None,
            };
            self.run_in_strip(project, run, None, None, cx);
            return;
        }
        self.begin_titlebar_quick_action_button_cooldown(cx);
        // The file is on this computer.
        let started = project.machine.is_local().then(|| {
            let run_id = create_gpui_command_action_run_id();
            Started {
                command_id: command_id.to_string(),
                status_file: gpui_command_action_status_file_named(&format!("flow-{run_id}")),
                run_id,
                sound: action.play_completion_sound,
            }
        });
        let text = started.as_ref().map_or_else(
            || command.to_string(),
            |started| {
                gpui_command_action_mounted_terminal_script_text(
                    &gpui_command_action_run_text(command, &started.run_id),
                    &started.status_file,
                )
            },
        );
        let run = Run {
            title,
            text,
            working_directory: None,
        };
        self.run_in_strip(project, run, Some(command_id.to_string()), started, cx);
    }

    /// `starts` is the Action it runs, whose terminal there is one of.
    fn run_in_strip(
        &mut self,
        project: ProjectKey,
        run: Run,
        starts: Option<String>,
        started: Option<Started>,
        cx: &mut Context<Self>,
    ) {
        let remote = project.machine.remote_id();
        let target = remote.map(|machine| self.gpui_remote_gxserver_request_target(machine));
        let Ok(target) = target.map_or(Ok(None), |target| target.map(Some).ok_or(())) else {
            return self.terminal_did_not_start(
                "That computer is not connected. Connect it, then try again.",
                cx,
            );
        };
        let contents = &self.islands.contents;
        let open = starts
            .as_deref()
            .and_then(|starts| contents.id_of_start(&project, starts));
        let before = open.and_then(|id| contents.key(id).cloned());
        if let (Some(id), Some(session)) = (open, &before) {
            // Its terminal stays while its program ends (`follow_island_session`).
            self.gx_store.reloading_sessions.push(session.clone());
            let stage = self.islands_stage(cx);
            stage.update(cx, |stage, cx| stage.focus_content(id, cx));
        }
        if let Some(started) = &started {
            self.dispatch_gpui_sidebar_command_run_state(
                &started.command_id,
                &started.run_id,
                GpuiSidebarCommandRunState::Running,
            );
        }
        let held = before.clone();
        cx.spawn(async move |app, cx| {
            let rpc = |path: &'static str, params| {
                gx_rpc_with_timeout(target.clone(), path, params, TIMEOUT)
            };
            let result = async {
                let session = match before {
                    Some(session) => {
                        // Over before it runs again: two would want the same port.
                        let ends = json!({
                            "projectId": session.project_id,
                            "sessionId": session.session_id,
                            "reason": "flow-start",
                        });
                        rpc("/api/sleepSession", ends).await?;
                        session
                    }
                    None => {
                        let title = Some(run.title.as_str());
                        let mut params = terminal_create_params(Some(&project.project_id), title);
                        if let Some(folder) = &run.working_directory {
                            params["cwd"] = json!(folder);
                        }
                        let made = rpc("/api/createSession", params).await?;
                        let made = created_session(&made, Some(&project.project_id));
                        let Some((of, id)) = made else {
                            return Ok(None);
                        };
                        SessionKey {
                            machine: project.machine.clone(),
                            project_id: of.unwrap_or_else(|| project.project_id.clone()),
                            session_id: id,
                        }
                    }
                };
                let start = json!({
                    "projectId": session.project_id,
                    "sessionId": session.session_id,
                    "startupText": run.text,
                });
                rpc("/api/startSessionProvider", start).await?;
                Ok(Some(session))
            }
            .await;
            let _ = app.update(cx, |app, cx| {
                let session = match result {
                    Ok(session) => session,
                    Err(error) => {
                        let error: crate::app::gx_store::GxRpcError = error;
                        app.terminal_did_not_start(&error.message, cx);
                        None
                    }
                };
                app.strip_runs(session, held, starts, started, cx);
            });
        })
        .detach();
    }

    fn strip_runs(
        &mut self,
        session: Option<SessionKey>,
        held: Option<SessionKey>,
        starts: Option<String>,
        started: Option<Started>,
        cx: &mut Context<Self>,
    ) {
        if let Some(held) = &held {
            let reloading = &mut self.gx_store.reloading_sessions;
            if let Some(at) = reloading.iter().position(|session| session == held) {
                reloading.remove(at);
            }
        }
        let open = held
            .as_ref()
            .and_then(|held| self.islands.contents.id_of(held));
        let shown = match (&session, open) {
            (_, Some(id)) => {
                self.wake_island_terminal(shell_id(id), cx);
                self.remount_island_terminal(shell_id(id), cx);
                Some(id)
            }
            (Some(session), None) => {
                let terminal = Some(GpuiPreferredAgentInterface::Terminal);
                let content = self.islands_open(session.clone(), terminal, false, cx);
                content.map(|content| content.id)
            }
            (None, None) => None,
        };
        if let (Some(id), Some(starts)) = (shown, starts) {
            self.islands.contents.set_starts(id, starts);
            self.persist_shell_layout_state();
        }
        let Some(started) = started else {
            return;
        };
        match shown.filter(|_| session.is_some()) {
            Some(id) => {
                self.islands.starts.insert(id, started.run_id.clone());
                self.follow_start(id, started, cx);
            }
            None => self.start_ended(&started, Some(1), cx),
        }
    }

    /// Waits for the end of what Start runs, for its sound and for Quick Access.
    fn follow_start(&mut self, id: ContentId, started: Started, cx: &mut Context<Self>) {
        cx.spawn(async move |app, cx| {
            loop {
                let wait = COMMAND_ACTION_STATUS_POLL_INTERVAL;
                cx.background_executor().timer(wait).await;
                let status = gpui_command_action_status_from_file(&started.status_file)
                    .filter(|status| status.run_id == started.run_id)
                    .filter(|status| status.status == GpuiCommandActionRunFileStatus::Idle);
                let over = app.update(cx, |app, cx| {
                    let open = app.islands.contents.key(id).is_some();
                    let again = app.islands.starts.get(&id) != Some(&started.run_id);
                    if status.is_none() && open && !again {
                        return false;
                    }
                    app.start_ended(&started, status.map(|status| status.exit_code), cx);
                    true
                });
                if over.unwrap_or(true) {
                    return;
                }
            }
        })
        .detach();
    }

    /// `code` is what it ended with. None when the user ended it, by closing it or with Start.
    fn start_ended(&mut self, started: &Started, code: Option<i32>, cx: &mut Context<Self>) {
        let _ = std::fs::remove_file(&started.status_file);
        let Some(exit_code) = code else {
            self.dispatch_gpui_sidebar_command_run_state(
                &started.command_id,
                &started.run_id,
                GpuiSidebarCommandRunState::Success,
            );
            return;
        };
        let completion = CommandPaneActionRunCompletion {
            close_terminal_on_exit: false,
            command_id: started.command_id.clone(),
            completed_tab: None,
            exit_code,
            play_completion_sound: started.sound,
            run_id: started.run_id.clone(),
        };
        self.dispatch_gpui_command_action_completions(vec![completion], cx);
    }

    /// Runs a program in a new terminal of the strip in view.
    pub(crate) fn islands_run(&mut self, project_id: &str, run: Run, cx: &mut Context<Self>) {
        if let Some(project) = ProjectKey::parse_workspace_project_id(project_id) {
            self.run_in_strip(project, run, None, None, cx);
        }
    }

    /// A chat's Run in terminal and Paste in terminal: types the command into a terminal of the
    /// strip that waits at its prompt, or into a new one in the chat's folder.
    ///
    /// CDXC:Islands 2026-12-25 DECISION:
    /// User (Q148): in Flow, Run in terminal reuses a free terminal of the strip and opens a new one only when there is none, as Classic does with its Commands pane (the 2026-10-24 decision in session_chat/run_in_terminal.rs). Free means that its server sees the shell itself waiting at its prompt (server/src/zmx/shell_prompt.rs), so nothing is typed into a running program. A computer whose server can't tell gets a new terminal.
    pub(crate) fn islands_run_chat_command(
        &mut self,
        chat: SessionKey,
        cwd: Option<String>,
        command: String,
        submit: bool,
        cx: &mut Context<Self>,
    ) {
        let project = chat.project_key();
        // The second press would find the first one's terminal busy and run it again in another.
        let pressed = ChatCommand {
            chat,
            command: command.clone(),
            submit,
        };
        if self.islands.chat_commands.contains(&pressed) {
            return;
        }
        self.islands.chat_commands.push(pressed.clone());
        let remote = project.machine.remote_id();
        let target = remote.map(|machine| self.gpui_remote_gxserver_request_target(machine));
        // One that is not connected is told so where the terminal would be made.
        let reachable = !matches!(target, Some(None));
        let target = target.flatten();
        let contents = self.strip_terminals(cx);
        let contents = contents.into_iter().filter(|_| reachable);
        let contents = contents.filter(|id| !self.islands.contents.is_of_start(*id));
        let terminals = contents
            .filter_map(|id| Some((id, self.islands.contents.key(id)?.clone())))
            .filter(|(_, session)| session.project_key() == project)
            .collect::<Vec<_>>();
        cx.spawn(async move |app, cx| {
            let moment = cx.background_executor().timer(PRESSED_TWICE);
            let mut taken = false;
            for (id, session) in terminals {
                let ids = json!({
                    "projectId": session.project_id,
                    "sessionId": session.session_id,
                });
                let mut asked = ids.clone();
                asked["withPrompt"] = json!(true);
                let read = gx_rpc(target.clone(), "/api/readSessionText", asked).await;
                if !read.is_ok_and(|read| read["atPrompt"] == json!(true)) {
                    continue;
                }
                // In one step with a last look on the server: it may have become busy since.
                let mut typed = ids;
                let enter = if submit { "\r" } else { "" };
                typed["text"] = json!(format!("{CLEAR_PROMPT_LINE}{command}{enter}"));
                typed["atPromptOnly"] = json!(true);
                let sent = gx_rpc(target.clone(), "/api/sendSessionText", typed).await;
                let code = sent.as_ref().err().and_then(|error| error.code.as_deref());
                // Any other error may come after the command was typed, as when the link to another
                // computer drops, and it must not run a second time.
                if code == Some("terminalBusy") {
                    continue;
                }
                let turned_down = code.is_some_and(|code| TURNED_DOWN.contains(&code));
                let _ = app.update(cx, |app, cx| match sent {
                    Ok(_) => app.islands_go_to(id, cx),
                    Err(error) if turned_down => app.dispatch_gpui_workspace_action_toast(
                        "warning",
                        "Command not sent",
                        &error.message,
                        cx,
                    ),
                    Err(_) => {
                        app.islands_go_to(id, cx);
                        app.dispatch_gpui_workspace_action_toast(
                            "warning",
                            "Command may not have arrived",
                            "Ghostex couldn't confirm that this terminal got it. Look there before you try again.",
                            cx,
                        );
                    }
                });
                taken = true;
                break;
            }
            if !taken {
                let made = app.update(cx, |app, cx| {
                    app.gx_store_create_command_terminal(project, cwd, command, submit, cx)
                });
                if let Ok(made) = made {
                    made.await;
                }
            }
            moment.await;
            let _ = app.update(cx, |app, _| {
                app.islands.chat_commands.retain(|sent| *sent != pressed);
            });
        })
        .detach();
    }

    fn terminal_did_not_start(&mut self, why: &str, cx: &mut Context<Self>) {
        self.dispatch_gpui_workspace_action_toast("warning", "Terminal didn't start", why, cx);
    }
}
