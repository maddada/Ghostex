//! Talking to gxserver: the hello line it starts the helper with, and its local HTTP API.

use std::{path::PathBuf, time::Duration};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::{Computer, Project, Session, SessionState, Snapshot};

/// What gxserver writes on the helper's stdin when it starts it (server/src/tray/supervisor.rs).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    #[serde(default)]
    pub protocol: u32,
    pub base_url: String,
    pub auth_token: String,
    /// gxserver itself, for Restart server.
    #[serde(default)]
    pub gxserver: PathBuf,
    /// The `ghostex` command beside it, which opens the app and saves settings.
    #[serde(default)]
    pub ghostex: PathBuf,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub protocol_version: u64,
    /// Ghostex's state folder, for the helper's own small records.
    #[serde(default)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub state_dir: Option<PathBuf>,
}

impl Hello {
    /// The connection `gxserver endpoint` prints, for `ghostex-tray action` run from the Omarchy
    /// widget, which has no hello of its own.
    pub fn from_endpoint(gxserver: &PathBuf, ghostex: &PathBuf) -> Option<Hello> {
        let output = crate::actions::quiet_command(gxserver)
            .arg("endpoint")
            .output()
            .ok()?;
        let endpoint: Value = serde_json::from_slice(&output.stdout).ok()?;
        Some(Hello {
            protocol: 1,
            base_url: endpoint.get("baseUrl")?.as_str()?.to_string(),
            auth_token: endpoint.get("authToken")?.as_str()?.to_string(),
            gxserver: gxserver.clone(),
            ghostex: ghostex.clone(),
            version: String::new(),
            protocol_version: endpoint
                .get("protocolVersion")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            state_dir: None,
        })
    }
}

fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(Duration::from_secs(8)))
            .build()
            .into()
    })
}

/// Posts `params` to `path` in gxserver's RPC envelope and returns its `result`.
pub fn call(hello: &Hello, path: &str, params: Value) -> Result<Value, String> {
    let body = json!({ "params": params, "protocolVersion": hello.protocol_version });
    let mut response = agent()
        .post(format!("{}{}", hello.base_url, path))
        .header("Authorization", format!("Bearer {}", hello.auth_token))
        .send_json(&body)
        .map_err(|error| error.to_string())?;
    let answer: Value = response
        .body_mut()
        .read_json()
        .map_err(|error| error.to_string())?;
    if answer.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(answer.get("result").cloned().unwrap_or(Value::Null))
    } else {
        Err(answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("gxserver refused it")
            .to_string())
    }
}

fn session_state(word: &str) -> Option<SessionState> {
    match word {
        "working" => Some(SessionState::Working),
        "needsYou" => Some(SessionState::NeedsYou),
        "done" => Some(SessionState::Done),
        _ => None,
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn count(value: &Value, key: &str) -> u32 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0) as u32
}

fn projects(value: &Value) -> Vec<Project> {
    value
        .get("projects")
        .and_then(Value::as_array)
        .map(|projects| {
            projects
                .iter()
                .map(|project| Project {
                    id: text(project, "id"),
                    name: text(project, "name"),
                    sessions: project
                        .get("sessions")
                        .and_then(Value::as_array)
                        .map(|sessions| {
                            sessions
                                .iter()
                                .filter_map(|session| {
                                    Some(Session {
                                        project_id: text(session, "projectId"),
                                        session_id: text(session, "sessionId"),
                                        title: text(session, "title"),
                                        state: session_state(&text(session, "state"))?,
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                    more_sessions: count(project, "moreSessions"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// gxserver's `/api/trayStatus` as a snapshot; one that is not reachable when it does not answer.
pub fn fetch(hello: &Hello) -> Snapshot {
    let Ok(status) = call(hello, "/api/trayStatus", json!({})) else {
        return Snapshot {
            reachable: false,
            version: hello.version.clone(),
            ..Snapshot::default()
        };
    };
    let computers = status
        .get("computers")
        .and_then(Value::as_array)
        .map(|computers| {
            computers
                .iter()
                .filter_map(|computer| {
                    let server_id = text(computer, "serverId");
                    let name = text(computer, "name");
                    (!server_id.is_empty() && !name.is_empty()).then(|| Computer {
                        server_id,
                        name,
                        working: count(computer, "working"),
                        needs_you: count(computer, "needsYou"),
                        projects: projects(computer),
                        more_projects: count(computer, "moreProjects"),
                        unavailable: computer
                            .get("unavailable")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Snapshot {
        reachable: true,
        version: text(&status, "version"),
        working: count(&status, "working"),
        needs_you: count(&status, "needsYou"),
        projects: projects(&status),
        more_projects: count(&status, "moreProjects"),
        computers,
        more_computers: count(&status, "moreComputers"),
        start_at_login: status.get("startServerAtLogin").and_then(Value::as_bool),
        // An older gxserver sends none: off.
        broadcast_mode: status.get("broadcastMode").and_then(Value::as_bool) == Some(true),
        update: status
            .get("update")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}
