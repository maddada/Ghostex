//! `/api/trayStatus`: what the tray icon and its menu show, in one answer the helper reads every
//! few seconds: the number of working agents, the ones waiting for you, their sessions by project
//! on this computer and on each connected computer, Start at login, and a newer version when the
//! app knows of one.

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

/// Projects and sessions per project the menu lists; the counts include every session, and what is
/// left out is counted too (`moreProjects`, `moreSessions`), so the menu can say so.
const MAX_PROJECTS: usize = 12;
const MAX_SESSIONS_PER_PROJECT: usize = 15;
/// How often the app is asked whether an update exists (the tray reads its status every few seconds).
const UPDATE_READ_EVERY: Duration = Duration::from_secs(60);

static UPDATE_CACHE: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);
/// The longest this computer's sessions are kept for the tray while no event says they changed.
const HERE_KEPT_FOR: Duration = Duration::from_secs(30);

/// This computer's sessions as the tray last grouped them, with the event count they were read at.
///
/// CDXC:Tray 2026-12-08 WHY:
/// The tray asks every 2.5 s, and grouping read every project and live session and built each one's
/// sidebar and phone row: about 175 ms of gxserver for 2.4 KB of answer on a machine with 396
/// projects and 177 live sessions (measured 2026-12-08), all day, mostly while nothing changed.
/// Every change the sidebar shows is broadcast on the event hub, so the grouping is kept until any
/// event is broadcast; `HERE_KEPT_FOR` bounds it for a change nothing announces (a time running out).
static HERE_CACHE: Mutex<Option<HereCache>> = Mutex::new(None);

struct HereCache {
    /// Broadcast mode as the cached words were masked under.
    broadcast: bool,
    /// The gxserver it was read for, so two in one process (tests) never share it.
    state_dir: std::path::PathBuf,
    changes: u64,
    read_at: Instant,
    here: Grouped,
}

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

    /// Waiting for you first, then working, then done.
    fn rank(self) -> u8 {
        match self {
            TrayState::NeedsYou => 0,
            TrayState::Working => 1,
            TrayState::Done => 2,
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
/// a question, an approval or any attention that is not a finish waits for you; a finish is done,
/// also one whose last message needs you, which only the banner's `status` calls waiting; idle sessions are
/// left out.
fn tray_state_of(
    activity: &str,
    attention_kind: &str,
    awaiting_approval: bool,
    awaiting_answer: bool,
    pending_question_count: f64,
) -> Option<TrayState> {
    let waits_on_user = awaiting_approval || awaiting_answer || pending_question_count >= 1.0;
    if waits_on_user || (activity == "attention" && attention_kind != "finished") {
        return Some(TrayState::NeedsYou);
    }
    match activity {
        "working" => Some(TrayState::Working),
        "attention" => Some(TrayState::Done),
        _ => None,
    }
}

/// Borrowed input row for [`group_rows`], shared between local summary rows and remote
/// presentation snapshots so both paths apply identical state, ordering, and capping rules.
pub(super) struct TrayRow<'a> {
    pub(super) project_id: &'a str,
    pub(super) project_name: &'a str,
    pub(super) session_id: &'a str,
    pub(super) title: &'a str,
    pub(super) activity: &'a str,
    pub(super) attention_kind: &'a str,
    pub(super) awaiting_approval: bool,
    pub(super) awaiting_answer: bool,
    pub(super) pending_question_count: f64,
}

/// Sessions counted and grouped for the menu.
#[derive(Clone, PartialEq)]
pub(super) struct Grouped {
    pub(super) working: u32,
    pub(super) needs_you: u32,
    pub(super) projects: Vec<Value>,
    /// Projects with open sessions that `projects` leaves out.
    pub(super) more_projects: usize,
}

/// Counts and groups tray rows into menu projects: projects in first-seen order, and within each
/// the sessions waiting first, then working, then done. With more than `MAX_PROJECTS`, projects that
/// wait for you are kept first, then ones with a working agent. Masks titles and project names when
/// `broadcast` is true (`tray/broadcast.rs`).
pub(super) fn group_rows<'a>(
    rows: impl IntoIterator<Item = TrayRow<'a>>,
    broadcast: bool,
) -> Grouped {
    let mut working = 0_u32;
    let mut needs_you = 0_u32;
    let mut projects: Vec<(String, String, Vec<(TrayState, Value)>)> = Vec::new();
    // Broadcast mode masks the menu's words (tray/broadcast.rs).
    let shown = |text: &str| {
        if broadcast {
            super::broadcast::masked(text)
        } else {
            text.to_string()
        }
    };
    for row in rows {
        let Some(row_state) = tray_state_of(
            row.activity,
            row.attention_kind,
            row.awaiting_approval,
            row.awaiting_answer,
            row.pending_question_count,
        ) else {
            continue;
        };
        match row_state {
            TrayState::Working => working += 1,
            TrayState::NeedsYou => needs_you += 1,
            TrayState::Done => {}
        }
        let project_id = row.project_id.trim();
        let session_id = row.session_id.trim();
        if project_id.is_empty() || session_id.is_empty() {
            continue;
        }
        let title = row.title.trim();
        let title = shown(if title.is_empty() {
            "Untitled session"
        } else {
            title
        });
        let session = json!({
            "projectId": project_id,
            "sessionId": session_id,
            "title": title,
            "state": row_state.word(),
        });
        match projects.iter_mut().find(|(id, _, _)| id == project_id) {
            Some((_, _, sessions)) => sessions.push((row_state, session)),
            None => {
                let name = row.project_name.trim();
                let name = shown(if name.is_empty() { "Project" } else { name });
                projects.push((project_id.to_string(), name, vec![(row_state, session)]));
            }
        }
    }
    let more_projects = projects.len().saturating_sub(MAX_PROJECTS);
    if more_projects > 0 {
        let mut ranked: Vec<(u8, usize)> = projects
            .iter()
            .enumerate()
            .map(|(index, (_, _, sessions))| {
                let best = sessions.iter().map(|(row_state, _)| row_state.rank()).min();
                (best.unwrap_or(u8::MAX), index)
            })
            .collect();
        ranked.sort_unstable();
        let kept: std::collections::HashSet<usize> = ranked
            .into_iter()
            .take(MAX_PROJECTS)
            .map(|(_, index)| index)
            .collect();
        let mut index = 0;
        projects.retain(|_| {
            index += 1;
            kept.contains(&(index - 1))
        });
    }
    let projects = projects
        .into_iter()
        .map(|(id, name, mut sessions)| {
            sessions.sort_by_key(|(row_state, _)| row_state.rank());
            let more_sessions = sessions.len().saturating_sub(MAX_SESSIONS_PER_PROJECT);
            let sessions: Vec<Value> = sessions
                .into_iter()
                .take(MAX_SESSIONS_PER_PROJECT)
                .map(|(_, session)| session)
                .collect();
            json!({
                "id": id,
                "name": name,
                "sessions": sessions,
                "moreSessions": more_sessions,
            })
        })
        .collect();
    Grouped {
        working,
        needs_you,
        projects,
        more_projects,
    }
}

/// Phone summary rows (`live_activity::runtime::rows_only_of`) as counts and the menu's projects:
/// projects in the order their first session appears in the summary, which is the sidebar's,
/// and within each the sessions waiting first, then working, then done.
pub(super) fn grouped_with_broadcast(rows: &[Value], broadcast: bool) -> Grouped {
    group_rows(
        rows.iter().map(|row| {
            let attention_kind = row
                .get("attention")
                .filter(|value| value.is_object())
                .map(|attention| text(attention, "kind"))
                .unwrap_or("");
            let flag = |key: &str| row.get(key).and_then(Value::as_bool).unwrap_or(false);
            let title = [text(row, "displayTitle"), text(row, "title")]
                .into_iter()
                .find(|title| !title.is_empty())
                .unwrap_or("");
            let project_name = [text(row, "projectName"), text(row, "groupTitle")]
                .into_iter()
                .find(|name| !name.is_empty())
                .unwrap_or("");
            TrayRow {
                project_id: text(row, "projectId"),
                project_name,
                session_id: text(row, "sessionId"),
                title,
                activity: text(row, "activity"),
                attention_kind,
                awaiting_approval: flag("awaitingApproval"),
                awaiting_answer: flag("awaitingAnswer"),
                pending_question_count: row
                    .get("pendingQuestionCount")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
            }
        }),
        broadcast,
    )
}

/// The connected computers' sessions, each grouped like this computer's, and their counts.
///
/// CDXC:Tray 2026-12-06 DECISION: the coordinator, for the user, kept the connected computers in
/// the tray menu ("The old macOS menu bar list showed them, and dropping them would take something
/// away. List them under this computer's sessions, the way the old menu did.").
///
/// Their working agents count in the icon's number too, as they did in the old menu bar item.
fn connected_computers(broadcast: bool) -> (Vec<Value>, u32, u32) {
    let mut working = 0;
    let mut needs_you = 0;
    let computers = super::computers::connected(broadcast)
        .into_iter()
        .map(|(computer, read)| match read {
            super::computers::Read::Grouped(grouped) => {
                working += grouped.working;
                needs_you += grouped.needs_you;
                json!({
                    "serverId": computer.server_id,
                    "name": computer.name,
                    "working": grouped.working,
                    "needsYou": grouped.needs_you,
                    "projects": grouped.projects,
                    "moreProjects": grouped.more_projects,
                })
            }
            super::computers::Read::Unavailable(reason) => json!({
                "serverId": computer.server_id,
                "name": computer.name,
                "unavailable": reason,
            }),
        })
        .collect();
    (computers, working, needs_you)
}

/// The status as JSON, from this computer's sessions and settings and the connected computers'
/// sessions.
pub(crate) async fn tray_status(state: &AppState) -> Result<Value, String> {
    let now = chrono::Utc::now().timestamp_millis();
    // Every project and live session row, read every 2.5 s while the tray is up: off the async
    // workers (`blocking_section`), which it held for about 175 ms each time.
    let tray_state = state.clone();
    let (
        (mut here, mut here_masked),
        (mut computers, mut working_elsewhere, mut needs_you_elsewhere, mut computers_masked),
        start_at_login,
    ) = crate::server::blocking_section(move || -> Result<_, String> {
        let (here, here_masked) = here_grouped(&tray_state, now, false)?;
        let broadcast_for_computers = here_masked || super::broadcast::broadcast_on();
        let (computers, working_elsewhere, needs_you_elsewhere) =
            connected_computers(broadcast_for_computers);
        Ok((
            (here, here_masked),
            (
                computers,
                working_elsewhere,
                needs_you_elsewhere,
                broadcast_for_computers,
            ),
            crate::computer_startup::ComputerStartupSettings::read(&tray_state.paths).start_server,
        ))
    })
    .await?;
    let update = available_update(state).await;
    // Recheck Broadcast mode right before building the response so enabling it during the DB read
    // or update check can never return unmasked local or remote titles alongside `broadcastMode: true`.
    let broadcast_mode = super::broadcast::broadcast_on();
    if broadcast_mode && (!here_masked || !computers_masked) {
        let refresh_state = state.clone();
        let (refreshed_here, (refreshed_computers, w, n)) =
            crate::server::blocking_section(move || -> Result<_, String> {
                let refreshed_here = if here_masked {
                    None
                } else {
                    Some(here_grouped(&refresh_state, now, true)?)
                };
                let refreshed_computers = connected_computers(true);
                Ok((refreshed_here, refreshed_computers))
            })
            .await?;
        if let Some((masked_here, masked)) = refreshed_here {
            here = masked_here;
            here_masked = masked;
        }
        computers = refreshed_computers;
        working_elsewhere = w;
        needs_you_elsewhere = n;
        computers_masked = true;
    }
    if broadcast_mode && !here_masked {
        here.projects.clear();
    }
    if broadcast_mode && !computers_masked {
        for computer in &mut computers {
            if let Some(obj) = computer.as_object_mut() {
                if obj.contains_key("projects") {
                    obj.insert("projects".to_string(), json!([]));
                }
            }
        }
    }
    Ok(json!({
        "version": GXSERVER_VERSION,
        "working": here.working + working_elsewhere,
        "needsYou": here.needs_you + needs_you_elsewhere,
        "projects": here.projects,
        "moreProjects": here.more_projects,
        "computers": computers,
        "moreComputers": super::computers::left_out(),
        "startServerAtLogin": start_at_login,
        // The tray's Broadcast mode row and icon (tray/broadcast.rs).
        "broadcastMode": broadcast_mode,
        "update": update,
    }))
}

/// Leaves the subworkers out; one waiting for an approval shows as the coordinator above it (or the
/// session that opened it) needing you.
///
/// CDXC:SubworkerSessions 2026-12-24 SEE-ALSO: the user's decision in agents/subworker_links/mod.rs.
fn fold_subworker_rows(db: &rusqlite::Connection, sessions: &[Value], rows: &mut Vec<Value>) {
    use crate::agents::subworker_links::{
        coordinator_above, list_subworker_links, remote_opener_of,
    };
    let key_of = |row: &Value| {
        (
            text(row, "projectId").to_string(),
            text(row, "sessionId").to_string(),
        )
    };
    let links = list_subworker_links(db);
    let elsewhere: Vec<_> = sessions
        .iter()
        .filter(|session| remote_opener_of(session).is_some())
        .map(key_of)
        .collect();
    if links.is_empty() && elsewhere.is_empty() {
        return;
    }
    let mut waiting = Vec::new();
    for link in &links {
        let waits = if link.is_remote() {
            crate::coordinators::remote_subworker_waits(&(
                link.server_id.clone(),
                link.project_id.clone(),
                link.session_id.clone(),
            )) && link.state == "waiting"
        } else {
            rows.iter()
                .any(|row| row["awaitingApproval"] == true && key_of(row) == link.key())
        };
        if waits {
            let opener = link.opener_key();
            waiting.push(coordinator_above(db, &opener).unwrap_or(opener));
        }
    }
    rows.retain(|row| {
        let key = key_of(row);
        !elsewhere.contains(&key)
            && !links
                .iter()
                .any(|link| !link.is_remote() && link.key() == key)
    });
    for row in rows {
        if waiting.contains(&key_of(row)) {
            row["awaitingApproval"] = json!(true);
        }
    }
}

/// This computer's sessions grouped for the menu, from `HERE_CACHE` while no tray-relevant event
/// was broadcast. Returns `(grouped, masked)` indicating whether Broadcast masking was applied.
fn here_grouped(
    state: &AppState,
    now: i64,
    force_broadcast: bool,
) -> Result<(Grouped, bool), String> {
    // Read before the sessions are, so a change during the read is grouped again next time.
    let changes = state.event_hub.tray_change_count();
    let broadcast = force_broadcast || super::broadcast::broadcast_on();
    if let Ok(cache) = HERE_CACHE.lock() {
        if let Some(kept) = cache.as_ref().filter(|kept| {
            kept.changes == changes
                && kept.broadcast == broadcast
                && kept.read_at.elapsed() < HERE_KEPT_FOR
                && kept.state_dir == state.paths.app_state_dir
        }) {
            if broadcast || !super::broadcast::broadcast_on() {
                return Ok((kept.here.clone(), broadcast));
            }
        }
    }
    let (rows, broadcast_after) = {
        let db = open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let sessions = repository
            .list_sessions_excluding_stopped(None)
            .map_err(|error| error.message)?;
        let rows = repository
            .with_project_metadata(|projects| {
                let mut rows =
                    crate::live_activity::runtime::rows_only_of(projects, &sessions, now);
                fold_subworker_rows(&db, &sessions, &mut rows);
                rows
            })
            .map_err(|error| error.message)?;
        // Recheck Broadcast mode after the database read so enabling it mid-read still registers
        // known values and masks every returned title.
        let broadcast_after = broadcast || super::broadcast::broadcast_on();
        if broadcast_after {
            super::broadcast::register_known_values(&state.paths, &db);
        }
        (rows, broadcast_after)
    };
    let here = grouped_with_broadcast(&rows, broadcast_after);
    if let Ok(mut cache) = HERE_CACHE.lock() {
        *cache = Some(HereCache {
            state_dir: state.paths.app_state_dir.clone(),
            changes,
            broadcast: broadcast_after,
            read_at: Instant::now(),
            here: here.clone(),
        });
    }
    Ok((here, broadcast_after))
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
