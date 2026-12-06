//! `/api/trayStatus`: what the tray icon and its menu show, in one answer the helper reads every
//! few seconds: the number of working agents, the ones waiting for you, their sessions by project,
//! Start at login, and a newer version when the app knows of one.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    constants::GXSERVER_VERSION, domain::DomainRepository, server::AppState,
    storage::open_gxserver_database,
};

pub(crate) const TRAY_STATUS_ENDPOINT: &str = "/api/trayStatus";

/// Projects and sessions per project the menu lists; the counts include every session.
const MAX_PROJECTS: usize = 12;
const MAX_SESSIONS_PER_PROJECT: usize = 15;
/// How often the app is asked whether an update exists (the tray reads its status every few seconds).
const UPDATE_READ_EVERY: Duration = Duration::from_secs(60);

static UPDATE_CACHE: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrayState {
    NeedsYou,
    Working,
    Done,
}

impl TrayState {
    fn word(self) -> &'static str {
        match self {
            TrayState::NeedsYou => "needsYou",
            TrayState::Working => "working",
            TrayState::Done => "done",
        }
    }
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
}

/// A phone summary row's state by the phone banner's rules (`live_activity::content::candidate_for`):
/// a question, an approval or any attention that is not a finish waits for you; a finish is done;
/// idle sessions are left out.
fn tray_state(row: &Value) -> Option<TrayState> {
    let activity = text(row, "activity");
    let attention_kind = row
        .get("attention")
        .filter(|value| value.is_object())
        .map(|attention| text(attention, "kind"))
        .unwrap_or("");
    let flag = |key: &str| row.get(key).and_then(Value::as_bool).unwrap_or(false);
    let questions = row
        .get("pendingQuestionCount")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let waits_on_user = flag("awaitingApproval") || flag("awaitingAnswer") || questions >= 1.0;
    if waits_on_user || (activity == "attention" && attention_kind != "finished") {
        return Some(TrayState::NeedsYou);
    }
    match activity {
        "working" => Some(TrayState::Working),
        "attention" => Some(TrayState::Done),
        _ => None,
    }
}

/// The status as JSON, from this computer's sessions and settings.
pub(crate) async fn tray_status(state: &AppState) -> Result<Value, String> {
    let rows = {
        let db = open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let projects = repository.list_projects().map_err(|error| error.message)?;
        let sessions = repository
            .list_sessions_excluding_stopped(None)
            .map_err(|error| error.message)?;
        let now = chrono::Utc::now().timestamp_millis();
        crate::live_activity::runtime::rows_of(&projects, &sessions, now).0
    };
    let mut working = 0_u32;
    let mut needs_you = 0_u32;
    // Projects in the order their first session appears in the summary, which is the sidebar's.
    let mut projects: Vec<(String, String, Vec<(TrayState, Value)>)> = Vec::new();
    for row in &rows {
        let Some(row_state) = tray_state(row) else {
            continue;
        };
        match row_state {
            TrayState::Working => working += 1,
            TrayState::NeedsYou => needs_you += 1,
            TrayState::Done => {}
        }
        let project_id = text(row, "projectId").to_string();
        let session_id = text(row, "sessionId").to_string();
        if project_id.is_empty() || session_id.is_empty() {
            continue;
        }
        let title = [text(row, "displayTitle"), text(row, "title")]
            .into_iter()
            .find(|title| !title.is_empty())
            .unwrap_or("Untitled session")
            .to_string();
        let session = json!({
            "projectId": project_id,
            "sessionId": session_id,
            "title": title,
            "state": row_state.word(),
        });
        match projects.iter_mut().find(|(id, _, _)| *id == project_id) {
            Some((_, _, sessions)) => sessions.push((row_state, session)),
            None => {
                let name = [text(row, "projectName"), text(row, "groupTitle")]
                    .into_iter()
                    .find(|name| !name.is_empty())
                    .unwrap_or("Project")
                    .to_string();
                projects.push((project_id, name, vec![(row_state, session)]));
            }
        }
    }
    let projects: Vec<Value> = projects
        .into_iter()
        .take(MAX_PROJECTS)
        .map(|(id, name, mut sessions)| {
            // Waiting first, then working, then done; the summary's order within each.
            sessions.sort_by_key(|(row_state, _)| match row_state {
                TrayState::NeedsYou => 0,
                TrayState::Working => 1,
                TrayState::Done => 2,
            });
            let sessions: Vec<Value> = sessions
                .into_iter()
                .take(MAX_SESSIONS_PER_PROJECT)
                .map(|(_, session)| session)
                .collect();
            json!({ "id": id, "name": name, "sessions": sessions })
        })
        .collect();
    let start_at_login =
        crate::computer_startup::ComputerStartupSettings::read(&state.paths).start_server;
    Ok(json!({
        "version": GXSERVER_VERSION,
        "working": working,
        "needsYou": needs_you,
        "projects": projects,
        "startServerAtLogin": start_at_login,
        "update": available_update(state).await,
    }))
}

/// The newer version the app reports, read at most once a minute. None while the app is closed:
/// only the app checks for updates.
async fn available_update(state: &AppState) -> Option<String> {
    if let Ok(cache) = UPDATE_CACHE.lock() {
        if let Some((read_at, version)) = cache.as_ref() {
            if read_at.elapsed() < UPDATE_READ_EVERY {
                return version.clone();
            }
        }
    }
    let status = crate::app_update::current_app_update_status(state).await;
    let version = status
        .get("updateAvailable")
        .and_then(Value::as_bool)
        .filter(|available| *available)
        .and_then(|_| status.get("availableVersion"))
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Ok(mut cache) = UPDATE_CACHE.lock() {
        *cache = Some((Instant::now(), version.clone()));
    }
    version
}
