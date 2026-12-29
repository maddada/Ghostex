//! The one main coordinator of a project that is on several computers, as gxserver sees it: for
//! `ghostex agents send --main-coordinator`, `ghostex coordinator list` and the reviews an
//! extension sends. gx-core's own rule (packages/gx-core/src/main_coordinators.rs) works it out from
//! what each connected computer says, so it is the one with the gold crown in the apps, except that
//! gxserver leaves out a computer whose Agent access is off, which the apps still show.
//!
//! CDXC:Coordinators 2026-12-29 WHY:
//! A computer that is away can't be asked, so its last answer stays in memory: without it the crown
//! would seem to be on this computer, and `write_to` could not say that it is elsewhere. After a
//! restart of gxserver that is forgotten, and until it is back the ones that answer count.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use ghostex_gx_core::protocol::PresentationSnapshot;
use ghostex_gx_core::{
    Core, MachineId, ProjectJoining, ProjectKey, SessionKey as ListedSession, SessionSortMode,
    SidebarSettings,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::connected_computers::ConnectedComputer;
use crate::domain::DomainStateError;
use crate::ids::create_global_session_ref;
use crate::server::{read_cached_full_presentation_snapshot_in_sequence, AppState};

/// `{ projectId? }`: the main coordinator of each project of this computer (or of that one).
pub const JOINED_MAIN_ENDPOINT: &str = "/api/readJoinedMainCoordinators";

/// A computer that takes longer counts as away.
const ANSWER_WITHIN: Duration = Duration::from_secs(8);
/// How long an answer is used again, for a command that asks several times in a row.
const FRESH_FOR: Duration = Duration::from_secs(3);
/// How long a computer that is away still counts, so one the user removed doesn't lead for good.
const KEPT_FOR: Duration = Duration::from_secs(24 * 60 * 60);

struct Answer {
    at: Instant,
    snapshot: PresentationSnapshot,
}

/// What each computer said last, by its server id.
static ANSWERS: LazyLock<Mutex<HashMap<String, Answer>>> = LazyLock::new(Mutex::default);

fn answers() -> std::sync::MutexGuard<'static, HashMap<String, Answer>> {
    ANSWERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A coordinator on one of the computers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MainCoordinator {
    pub(crate) server_id: String,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) title: String,
}

impl MainCoordinator {
    pub(crate) fn wire(&self) -> Value {
        json!({
            "globalRef": create_global_session_ref(&self.server_id, &self.project_id, &self.session_id),
            "projectId": self.project_id,
            "sessionId": self.session_id,
            "title": self.title,
        })
    }
}

/// Who leads one project of this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectsMain {
    pub(crate) project_id: String,
    /// The one with the gold crown, on whichever computer it is.
    pub(crate) leads: MainCoordinator,
    /// The same one, or while its computer is away the one to write to instead.
    pub(crate) write_to: MainCoordinator,
    pub(crate) picked_at: Option<String>,
}

/// The main coordinator of `only`, or of every project here that has one. Asks the connected
/// computers, so call it from a blocking thread and hold no database connection.
pub(crate) fn joined_mains(
    state: &AppState,
    only: Option<&str>,
) -> Result<Vec<ProjectsMain>, DomainStateError> {
    let in_reach = ask_computers();
    from_answers(state, only, &in_reach)
}

/// [`joined_mains`] from what the computers said last, without waiting: they are asked again
/// meanwhile, for the next look. For a list that is only drawn.
pub(crate) fn remembered_mains(state: &AppState, only: Option<&str>) -> Vec<ProjectsMain> {
    static ASKING: AtomicBool = AtomicBool::new(false);
    // One round at a time, however often a page is looked at.
    if !ASKING.swap(true, Ordering::AcqRel) {
        std::thread::spawn(|| {
            ask_computers();
            ASKING.store(false, Ordering::Release);
        });
    }
    let in_reach: Vec<String> = answers().keys().cloned().collect();
    from_answers(state, only, &in_reach).unwrap_or_default()
}

fn from_answers(
    state: &AppState,
    only: Option<&str>,
    in_reach: &[String],
) -> Result<Vec<ProjectsMain>, DomainStateError> {
    let server_id = &state.metadata.server_id;
    let own = {
        let db = crate::storage::open_gxserver_database(&state.paths)
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        read_cached_full_presentation_snapshot_in_sequence(state, &db, server_id)?
            .http_icon_refs_snapshot()
    };
    let own = PresentationSnapshot::deserialize(own.as_ref())
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let settings =
        crate::shared_settings_file::read_shared_settings(&state.paths).unwrap_or_default();
    let joining = ProjectJoining::of(&SidebarSettings::from_settings_json(
        &settings,
        SessionSortMode::LastActivity,
    ));
    let mut answers = answers();
    answers.retain(|_, answer| answer.at.elapsed() < KEPT_FOR);
    let others: Vec<(String, PresentationSnapshot, bool)> = answers
        .iter()
        .filter(|(id, _)| *id != server_id)
        .map(|(id, answer)| (id.clone(), answer.snapshot.clone(), in_reach.contains(id)))
        .collect();
    drop(answers);
    Ok(work_out(server_id, own, others, joining, only))
}

/// `others`: each other computer's list, and whether it answers now.
fn work_out(
    server_id: &str,
    own: PresentationSnapshot,
    others: Vec<(String, PresentationSnapshot, bool)>,
    joining: ProjectJoining,
    only: Option<&str>,
) -> Vec<ProjectsMain> {
    let projects: Vec<String> = own
        .projects
        .iter()
        .map(|project| project.project_id.clone())
        .filter(|project_id| only.is_none_or(|only| only == project_id))
        .collect();
    let away: Vec<MachineId> = others
        .iter()
        .filter(|(_, _, in_reach)| !in_reach)
        .map(|(id, ..)| MachineId::Remote(id.clone()))
        .collect();
    let computers = std::iter::once((MachineId::Local, server_id.to_string(), own)).chain(
        others
            .into_iter()
            .map(|(id, snapshot, _)| (MachineId::Remote(id.clone()), id, snapshot)),
    );
    let mut core = Core::reading(
        computers,
        chrono::Utc::now().timestamp_millis().max(0) as u64,
    );
    core.set_project_joining(joining);
    core.mark_away(&away);
    let presentation = core.presentation();
    let named = |key: ListedSession| MainCoordinator {
        title: presentation
            .loaded(&key.machine)
            .and_then(|loaded| loaded.server_session(&key.project_id, &key.session_id))
            .map(|session| session.title.clone())
            .unwrap_or_default(),
        server_id: key.machine.remote_id().unwrap_or(server_id).to_string(),
        project_id: key.project_id,
        session_id: key.session_id,
    };
    projects
        .into_iter()
        .filter_map(|project_id| {
            let project = ProjectKey::local(project_id.as_str());
            let leads = presentation.main_coordinator_of(&project)?;
            let write_to = presentation
                .main_coordinator_in_reach(&project)
                .unwrap_or_else(|| leads.clone());
            Some(ProjectsMain {
                leads: named(leads),
                write_to: named(write_to),
                picked_at: presentation.main_coordinator_picked_at(&project),
                project_id,
            })
        })
        .collect()
}

/// Asks every connected computer at once and keeps what it says. Answers the ones that did in time.
fn ask_computers() -> Vec<String> {
    let mut in_reach = Vec::new();
    let (tell, told) = mpsc::channel();
    let mut asked = 0;
    for computer in crate::connected_computers::list() {
        if !computer.agent_access || computer.waiting.is_some() {
            continue;
        }
        let is_fresh = answers()
            .get(&computer.server_id)
            .is_some_and(|answer| answer.at.elapsed() < FRESH_FOR);
        if is_fresh {
            in_reach.push(computer.server_id.clone());
            continue;
        }
        asked += 1;
        let tell = tell.clone();
        std::thread::spawn(move || {
            let snapshot = read_computer(&computer);
            let answered = snapshot.is_some();
            // Kept here, so what a slow computer says after the wait counts at the next look.
            if let Some(snapshot) = snapshot {
                let at = Instant::now();
                answers().insert(computer.server_id.clone(), Answer { at, snapshot });
            }
            let _ = tell.send(answered.then_some(computer.server_id));
        });
    }
    let until = Instant::now() + ANSWER_WITHIN;
    for _ in 0..asked {
        let left = until.saturating_duration_since(Instant::now());
        let Ok(answered) = told.recv_timeout(left) else {
            break;
        };
        in_reach.extend(answered);
    }
    in_reach
}

/// That computer's projects with its main coordinators only: its whole list can be megabytes. One
/// that is reached only over an approved link lets just the list through (`pairs::allowed`), so
/// there all of it is read and the rest dropped.
fn read_computer(computer: &ConnectedComputer) -> Option<PresentationSnapshot> {
    const LIST: &str = "/api/readPresentationSnapshot";
    let mut wanted = json!({ "iconRefs": true, "slim": true });
    let mut answer = if computer.base_url.is_empty() {
        crate::connected_computers::read_over_link(&computer.server_id, LIST, wanted)?
    } else {
        let ask = |path, params| crate::gbots::call_computer(computer, path, params);
        if let Ok(listed) = ask("/api/listCoordinators", json!({})) {
            let mains = listed["coordinators"].as_array()?.iter();
            wanted["onlySessions"] = mains
                .filter(|row| row["isMainCoordinator"] == json!(true))
                .map(|row| json!({ "projectId": row["projectId"], "sessionId": row["sessionId"] }))
                .collect();
        }
        ask(LIST, wanted).ok()?
    };
    mains_of(answer.get_mut("snapshot")?.take())
}

/// A computer's answer with only its main coordinators. A slim one has no `groups`, which a whole
/// list always has.
fn mains_of(mut answer: Value) -> Option<PresentationSnapshot> {
    let answered = answer.as_object_mut()?;
    answered.entry("groups").or_insert_with(|| json!([]));
    let mut snapshot: PresentationSnapshot = match serde_json::from_value(answer) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            eprintln!("[gxserver] could not read a computer's main coordinators: {error}");
            return None;
        }
    };
    snapshot
        .sessions
        .rows
        .retain(|session| session.is_main_coordinator);
    Some(snapshot)
}

/// `/api/readJoinedMainCoordinators`.
pub(crate) fn read_joined_mains(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let only = params.get("projectId").and_then(Value::as_str);
    let projects: Vec<Value> = joined_mains(state, only)?
        .iter()
        .map(|project| {
            json!({
                "projectId": project.project_id,
                "main": project.leads.wire(),
                "writeTo": project.write_to.wire(),
                "pickedAt": project.picked_at,
            })
        })
        .collect();
    Ok(json!({ "projects": projects }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(
        project_id: &str,
        created_at: &str,
        picked_at: Option<&str>,
    ) -> PresentationSnapshot {
        let mut lead = json!({
            "sessionId": "G1", "projectId": project_id, "groupId": "active", "kind": "agent",
            "surface": "workspace", "zmxName": "g1", "sortKey": "0", "alias": "Lead",
            "visibleInSidebarByDefault": true, "title": format!("{project_id} lead"),
            "activity": "idle", "lifecycleState": "running", "createdAt": created_at,
            "updatedAt": created_at, "coordinatorRole": "coordinator", "isMainCoordinator": true,
        });
        if let Some(at) = picked_at {
            lead["mainCoordinatorPickedAt"] = json!(at);
        }
        serde_json::from_value(json!({
            "revision": 1,
            "generatedAt": created_at,
            "projects": [{
                "projectId": project_id, "title": "Garden", "path": "/home/me/garden",
                "pathState": "available", "groupIds": ["active"], "sortKey": "0",
                "gitRemoteOriginUrl": "https://github.com/example/garden.git",
                "gitRepositoryRootPath": "/home/me/garden",
                "createdAt": created_at, "updatedAt": created_at,
            }],
            "groups": [{
                "groupId": "active", "projectId": project_id, "title": "Active",
                "sessionIds": ["G1"], "sortKey": "0",
            }],
            "sessions": [lead],
        }))
        .unwrap()
    }

    /// A message for a project's main coordinator reaches the one with the gold crown, or this
    /// computer's own while that one is away.
    #[test]
    fn a_message_goes_to_the_one_that_leads_or_the_one_here() {
        let find = |in_reach: bool| {
            let here = computer("P1", "2026-11-01T00:00:00.000Z", None);
            let there = computer(
                "P2",
                "2026-12-01T00:00:00.000Z",
                Some("2026-12-20T10:00:00.000Z"),
            );
            // As another computer answers a slim question.
            let mut answer = serde_json::to_value(there).unwrap();
            answer.as_object_mut().unwrap().remove("groups");
            let others = vec![("S2b".to_string(), mains_of(answer).unwrap(), in_reach)];
            work_out("S1a", here, others, ProjectJoining::default(), Some("P1"))
                .pop()
                .unwrap()
        };
        let found = find(true);
        assert_eq!(found.leads.server_id, "S2b");
        assert_eq!(found.leads.title, "P2 lead");
        assert_eq!(found.write_to, found.leads);
        assert_eq!(found.picked_at.as_deref(), Some("2026-12-20T10:00:00.000Z"));
        let away = find(false);
        assert_eq!(away.leads.server_id, "S2b");
        assert_eq!(away.write_to.server_id, "S1a");
    }
}
