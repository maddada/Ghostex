//! Install <Agent> on the "<Agent> isn't installed" notice (CDXC:AgentLauncher 2026-12-09 in
//! gx_store/create/agent.rs): installs the agent through gxserver's `/api/agentCliMaintenance`
//! with the method Settings > Agents would pick (the first one this computer can run), shows a
//! loading toast while it runs, then starts the chat that was refused. A failed install says why
//! and offers Pick another agent (Settings > Agents, where Run in terminal also lives).
use crate::GhostexGpuiApp;
use crate::app::helpers::gpui_gxserver_rpc_result;
use crate::app::window::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const ENDPOINT: &str = "/api/agentCliMaintenance";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How often the running install is re-read, as Settings > Agents does.
const POLL: Duration = Duration::from_millis(1500);
/// gxserver's own limit for one install job (`agent_cli::endpoint::run_and_wait`).
const INSTALL_LIMIT: Duration = Duration::from_secs(20 * 60);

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
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: toast_id.clone(),
                level: GpuiAppToastLevel::Info,
                title: format!("Installing {name}"),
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
                .spawn(async move { install_and_wait(&job_agent, &timer).await })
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
                    Err(reason) => app.upsert_gpui_app_toast(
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
                    ),
                }
            });
        })
        .detach();
    }
}

/// Reads the agent's CLI state, starts its install with the first runnable method and waits for
/// the job; `Ok` once the CLI is installed (also when it already was).
async fn install_and_wait(agent_id: &str, timer: &gpui::BackgroundExecutor) -> Result<(), String> {
    let read = || {
        gpui_gxserver_rpc_result(
            ENDPOINT,
            &json!({ "action": "read", "agentId": agent_id }),
            REQUEST_TIMEOUT,
        )
    };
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
                .unwrap_or("Ghostex has no way to install it on this computer.")
                .to_string()
        })?;
    let started = gpui_gxserver_rpc_result(
        ENDPOINT,
        &json!({
            "action": "start",
            "agentId": agent_id,
            "operation": "install",
            "methodId": method["id"],
        }),
        REQUEST_TIMEOUT,
    )?;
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
