//! Install <Agent> on the "<Agent> isn't installed" notice (CDXC:AgentLauncher 2026-12-09 in
//! gx_store/create/agent.rs): installs the agent through gxserver's `/api/agentCliMaintenance`
//! with the method Settings > Agents would pick (the first one that computer can run), shows a
//! loading toast while it runs, then starts the chat that was refused. A failed install says why
//! and offers Pick another agent (Settings > Agents, where Run in terminal also lives).
//!
//! CDXC:AgentLauncher 2026-12-18 WHY: GitHub #1839: the install ran on this computer even when the
//! refused chat was for a project on another computer, which still had no agent afterwards. The
//! install runs on the computer of the refused chat's project, through the same remote call
//! Settings > Agents makes with that computer picked (remote_conn/settings_rpc.rs).
use crate::GhostexGpuiApp;
use crate::app::helpers::{
    gpui_gxserver_rpc_result, gpui_remote_gxserver_post_typed_operation,
    gpui_remote_machine_name_from_settings,
};
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::remote_conn::settings_rpc::settings_remote_answer;
use crate::app::window::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
};
use ghostex_gx_core::ProjectKey;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const ENDPOINT: &str = "/api/agentCliMaintenance";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How often the running install is re-read, as Settings > Agents does.
const POLL: Duration = Duration::from_millis(1500);
/// gxserver's own limit for one install job (`agent_cli::endpoint::run_and_wait`).
const INSTALL_LIMIT: Duration = Duration::from_secs(20 * 60);

/// The computer an install runs on: this one, or another one by its name and connection.
enum InstallComputer {
    Here,
    Remote {
        name: String,
        target: GpuiRemoteGxserverRequestTarget,
    },
}

impl InstallComputer {
    /// One `/api/agentCliMaintenance` call on that computer.
    fn call(&self, params: &Value) -> Result<Value, String> {
        match self {
            Self::Here => gpui_gxserver_rpc_result(ENDPOINT, params, REQUEST_TIMEOUT),
            Self::Remote { name, target } => {
                match gpui_remote_gxserver_post_typed_operation(
                    target,
                    ENDPOINT,
                    params,
                    REQUEST_TIMEOUT,
                ) {
                    Ok((status_code, body)) => settings_remote_answer(name, status_code, &body),
                    Err(_) => Err(format!(
                        "{name} did not answer. Check that it is still connected in Settings > Devices."
                    )),
                }
            }
        }
    }
}

impl GhostexGpuiApp {
    pub(crate) fn install_missing_agent_from_notice(
        &mut self,
        agent_id: String,
        name: String,
        group_id: Option<String>,
        account_id: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let toast_id = format!("gpui-app-toast-agent-installing-{agent_id}");
        let remote_machine_id = group_id
            .as_deref()
            .and_then(ProjectKey::parse_sidebar_group_id)
            .and_then(|project| project.machine.remote_id().map(str::to_string));
        let computer = match remote_machine_id {
            None => InstallComputer::Here,
            Some(machine_id) => {
                let name = gpui_remote_machine_name_from_settings(&machine_id)
                    .unwrap_or_else(|| machine_id.clone());
                match self.gpui_remote_gxserver_request_target(&machine_id) {
                    Some(target) => InstallComputer::Remote { name, target },
                    None => {
                        self.show_agent_install_failed(
                            &agent_id,
                            &name,
                            format!("{name} is not connected. Connect to it in Settings > Devices first."),
                            cx,
                        );
                        return;
                    }
                }
            }
        };
        let title = match &computer {
            InstallComputer::Here => format!("Installing {name}"),
            InstallComputer::Remote { name: computer, .. } => {
                format!("Installing {name} on {computer}")
            }
        };
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id: toast_id.clone(),
                level: GpuiAppToastLevel::Info,
                title,
                description: Some("Your chat opens when it's done.".to_string()),
                copy_text: None,
                action: None,
                loading: true,
                persistent: true,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
        let background = cx.background_executor().clone();
        let job_agent = agent_id.clone();
        cx.spawn(async move |this, cx| {
            let timer = background.clone();
            let result = background
                .spawn(async move { install_and_wait(&computer, &job_agent, &timer).await })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.remove_gpui_app_toast(&toast_id, cx);
                match result {
                    Ok(()) => app.gx_store_request_agent_launch(
                        &agent_id,
                        group_id.as_deref(),
                        account_id.as_deref(),
                        cx,
                    ),
                    Err(reason) => app.show_agent_install_failed(&agent_id, &name, reason, cx),
                }
            });
        })
        .detach();
    }

    fn show_agent_install_failed(
        &mut self,
        agent_id: &str,
        name: &str,
        reason: String,
        cx: &mut gpui::Context<Self>,
    ) {
        self.upsert_gpui_sidebar_toast(
            GpuiAppToast {
                id: format!("gpui-app-toast-agent-install-failed-{agent_id}"),
                level: GpuiAppToastLevel::Error,
                title: format!("Couldn't install {name}"),
                description: Some(reason.clone()),
                copy_text: Some(reason),
                action: Some(GpuiAppToastAction::OpenAgentSettings),
                loading: false,
                persistent: false,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS * 2,
                epoch: 0,
            },
            cx,
        );
    }
}

/// Reads the agent's CLI state, starts its install with the first runnable method and waits for
/// the job; `Ok` once the CLI is installed (also when it already was).
async fn install_and_wait(
    computer: &InstallComputer,
    agent_id: &str,
    timer: &gpui::BackgroundExecutor,
) -> Result<(), String> {
    let read = || computer.call(&json!({ "action": "read", "agentId": agent_id }));
    let state = read()?;
    if state["executablePath"].is_string() {
        return Ok(());
    }
    let methods = state["methods"].as_array().cloned().unwrap_or_default();
    let method = methods
        .iter()
        .find(|method| {
            method["unavailableReason"].is_null()
                && method["command"]
                    .as_str()
                    .is_some_and(|command| !command.trim().is_empty())
        })
        .ok_or_else(|| {
            methods
                .first()
                .and_then(|method| method["unavailableReason"].as_str())
                .unwrap_or("Ghostex has no way to install it on that computer.")
                .to_string()
        })?;
    let started = computer.call(&json!({
        "action": "start",
        "agentId": agent_id,
        "operation": "install",
        "methodId": method["id"],
    }))?;
    let job_id = started["job"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let deadline = Instant::now() + INSTALL_LIMIT;
    loop {
        timer.timer(POLL).await;
        let state = read()?;
        let job = &state["job"];
        if !job_id.is_empty() && job["id"].as_str() != Some(job_id.as_str()) {
            return Err("The install stopped before it finished.".to_string());
        }
        match job["status"].as_str() {
            Some("queued" | "running") if Instant::now() < deadline => continue,
            Some("queued" | "running") => {
                return Err("The install took too long. Try it in Settings > Agents.".to_string());
            }
            Some("succeeded") if state["executablePath"].is_string() => return Ok(()),
            _ => return Err(failure_reason(job)),
        }
    }
}

/// The job's error with the last line its installer printed, which usually says why.
fn failure_reason(job: &Value) -> String {
    let error = job["error"]
        .as_str()
        .filter(|error| !error.trim().is_empty())
        .unwrap_or("The install didn't finish.")
        .trim()
        .to_string();
    let last_line = job["output"]
        .as_str()
        .and_then(|output| output.lines().rev().find(|line| !line.trim().is_empty()))
        .map(|line| strip_ansi(line).trim().to_string());
    match last_line {
        Some(line) if !error.contains(&line) => format!("{error} {line}"),
        _ => error,
    }
}

/// `line` without ANSI CSI sequences (colours, cursor moves).
fn strip_ansi(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            while let Some(next) = chars.next() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
            continue;
        }
        plain.push(ch);
    }
    plain
}
