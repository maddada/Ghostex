//! Whether a close asks first, and what the question says.
//!
//! CDXC:Sessions 2026-11-02 DECISION:
//! User: closing a coordinator, or any agent session that is running (mid-turn or with a live
//! agent), shows a confirmation first, on every way to close it; idle sessions close as today, and
//! the dialog names what will close ("Close Main Coordinator and its 3 open threads?"). No "don't
//! ask again": no other confirmation here has one. A Main Coordinator closed by a stray tab close
//! on 2026-11-02 is what asked for it. Since 2026-12-06 a Close row in a right-click or ⋯ menu asks
//! "Are you sure?" in its own row instead, busy or not, and this dialog then stays away
//! (CDXC:ContextMenus 2026-12-07 in confirm_in_place.rs); every other way to close still asks it.
//!
//! CDXC:Sessions 2026-12-07 DECISION:
//! #1352, the coordinator for the user: a power-user setting "Confirm before closing a session"
//! (`confirmSessionClose`): Smart (the rule above, the default), Always (every session asks, idle
//! ones too, so a stray click on a row's hover Close never closes one) or Never (no dialog). It
//! covers the dialog's doors (a row's hover Close and middle click, a selection's Close, Close
//! Inactive, Cmd+W and a tab's x). User (Q746, "Yes, Never skips it too"): with Never, a menu's
//! Close rows skip their "Are you sure?" as well (`menu_row_asks_first`, asked by the sidebar's
//! menus in apps/desktop/src/app/native_sidebar/menus.rs); Smart and Always keep it.
//! SEE-ALSO: apps/desktop/src/app/gx_store/sidebar_close_confirm.rs (the desktop and web doors that
//! ask), apps/mobile/app/src/screens/sessions-screen/close-confirm.ts (the phone's words), server/src/server/coordinator_close.rs
//! (closing a coordinator closes its open threads).

use std::collections::HashSet;

use serde_json::Value;

use crate::core::Core;
use crate::keys::SessionKey;
use ghostex_gx_protocol::{LifecycleState, PresentationSession, SessionActivity, SessionKind};

use super::bulk::plan_bulk_request;
use super::resolve::text_field;

/// The question a close asks before it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseConfirmation {
    pub title: String,
    pub message: String,
    pub confirm_label: String,
}

/// The settings key of Settings > Sessions > Confirm before closing a session.
pub const CONFIRM_SESSION_CLOSE_SETTING_KEY: &str = "confirmSessionClose";

/// When a close asks first (`confirmSessionClose`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloseConfirmMode {
    /// Only a coordinator or a busy agent asks.
    #[default]
    Smart,
    /// Every session asks, idle ones too.
    Always,
    /// Nothing asks.
    Never,
}

impl CloseConfirmMode {
    /// The saved value; anything unknown is Smart.
    pub fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("always") => Self::Always,
            Some("never") => Self::Never,
            _ => Self::Smart,
        }
    }
}

/// Whether a menu row that asks "Are you sure?" in its own place (crate::confirm_in_place) still
/// asks before `command` (the row's `command`): with Never, a row that only closes sessions (Close,
/// Close Below, Close Inactive, Close Selected) runs on its first press. Every other row asks.
pub fn menu_row_asks_first(command: &Value, mode: CloseConfirmMode) -> bool {
    mode != CloseConfirmMode::Never || !closes_sessions_only(command)
}

fn closes_sessions_only(command: &Value) -> bool {
    let closes = |message: &Value| {
        matches!(
            message["type"].as_str(),
            Some("closeSession" | "closeSessions" | "closeInactiveProjectSessions")
        )
    };
    match command["type"].as_str() {
        Some("command") => closes(&command["message"]),
        Some("batch") => command["messages"]
            .as_array()
            .is_some_and(|messages| !messages.is_empty() && messages.iter().all(closes)),
        _ => false,
    }
}

/// Why one session asks before it closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Busy {
    /// A coordinator always asks: its open threads close with it. `done_threads` of them are
    /// Done, which its restore leaves closed.
    Coordinator {
        open_threads: usize,
        done_threads: usize,
    },
    Working,
    Waiting,
    Background,
    /// Nothing is running; it asks only under Always.
    Idle,
}

/// A coordinator's threads that are open in the sidebar: the ones closing it closes.
const OPEN_THREAD_STATES: [&str; 4] = ["waiting", "working", "finished", "sleeping"];

/// How many of a coordinator's threads are open in the sidebar, and how many of those are Done.
/// Closing it closes Done ones too (CDXC:Coordinators 2026-12-05 DECISION in
/// server/src/server/coordinator_close.rs); its restore brings back only the others.
fn open_thread_counts(core: &Core, coordinator: &SessionKey) -> (usize, usize) {
    let open = super::bulk::coordinator_thread_keys(core, coordinator, is_open_thread).len();
    let done = super::bulk::coordinator_thread_keys(core, coordinator, is_open_done_thread).len();
    (open, done)
}

/// How many workers a coordinator has open on its own computer, without the Done ones.
pub fn coordinator_open_workers(core: &Core, coordinator: &SessionKey) -> usize {
    let (open, done) = open_thread_counts(core, coordinator);
    open - done
}

/// Whether a coordinator has open threads on its own computer, Done ones included. Deleting it
/// leaves them open.
pub(crate) fn coordinator_has_open_threads(core: &Core, coordinator: &SessionKey) -> bool {
    open_thread_counts(core, coordinator).0 > 0
}

fn is_open_done_thread(row: &PresentationSession) -> bool {
    row.coordinator_thread_state.as_deref() == Some("done")
        && row.lifecycle_state != LifecycleState::Stopped
}

fn is_open_thread(row: &PresentationSession) -> bool {
    row.coordinator_thread_state
        .as_deref()
        .is_some_and(|state| OPEN_THREAD_STATES.contains(&state))
        || is_open_done_thread(row)
}

fn busy(core: &Core, session: &SessionKey, row: &PresentationSession) -> Option<Busy> {
    if row.lifecycle_state == LifecycleState::Stopped {
        return None;
    }
    if row.coordinator_role.as_deref() == Some("coordinator") {
        let (open_threads, done_threads) = open_thread_counts(core, session);
        return Some(Busy::Coordinator {
            open_threads,
            done_threads,
        });
    }
    if row.lifecycle_state != LifecycleState::Running
        || (row.kind != SessionKind::Agent && row.agent_id.is_none())
    {
        return None;
    }
    if row.has_question() || row.awaiting_approval {
        return Some(Busy::Waiting);
    }
    if row.activity == SessionActivity::Working {
        return Some(Busy::Working);
    }
    row.background_work_detected_at
        .is_some()
        .then_some(Busy::Background)
}

fn name(row: &PresentationSession) -> String {
    let title = [&row.display_title, &row.primary_title]
        .into_iter()
        .flatten()
        .map(|title| title.trim())
        .find(|title| !title.is_empty())
        .unwrap_or_else(|| row.title.trim());
    let title = if title.is_empty() {
        "this session"
    } else {
        title
    };
    match title.chars().count() > 60 {
        true => format!("{}…", title.chars().take(59).collect::<String>()),
        false => title.to_string(),
    }
}

fn threads(count: usize) -> String {
    match count {
        1 => "1 open thread".to_string(),
        count => format!("{count} open threads"),
    }
}

/// One line saying what closing this session stops.
fn reason(name: &str, busy: Busy) -> String {
    match busy {
        Busy::Coordinator {
            open_threads: 0, ..
        } => format!("{name} is a coordinator."),
        Busy::Coordinator {
            open_threads,
            done_threads: 0,
        } => format!(
            "{name} and its {} close together. Restoring {name} from Search > Chats > Closed brings them back.",
            threads(open_threads)
        ),
        Busy::Coordinator { open_threads, .. } => format!(
            "{name} and its {} close together. Restoring {name} from Search > Chats > Closed brings back the ones that aren't Done.",
            threads(open_threads)
        ),
        Busy::Working => format!("{name} is in the middle of a turn, which stops."),
        Busy::Waiting => format!("{name} is waiting for your answer to a question or approval."),
        Busy::Background => format!("{name} still has background work running, which stops."),
        Busy::Idle => String::new(),
    }
}

/// What closing `sessions` closes, in true numbers: "1 coordinator and its 2 workers", "3 sessions",
/// "4 sessions, 2 coordinators and their 5 workers". A coordinator takes its open threads along, so
/// they count whether or not they are among `sessions`, each once.
///
/// CDXC:Sidebar 2026-12-27 WHY: The number beside Parked counts a coordinator with its workers as one (sidebar_view/own_rows.rs), so its Close All has to say where the rest of a larger number comes from.
fn what_closes(core: &Core, sessions: &[SessionKey]) -> String {
    let mut closing: Vec<SessionKey> = Vec::new();
    let mut coordinators: HashSet<SessionKey> = HashSet::new();
    let mut workers: HashSet<SessionKey> = HashSet::new();
    let mut next = sessions.to_vec();
    while let Some(key) = next.pop() {
        if closing.contains(&key) {
            continue;
        }
        let row = core.presentation().session(&key);
        if row.is_some_and(|row| row.coordinator_role.as_deref() == Some("coordinator")) {
            let threads = super::bulk::coordinator_thread_keys(core, &key, is_open_thread);
            if !threads.is_empty() {
                coordinators.insert(key.clone());
                workers.extend(threads.iter().cloned());
                next.extend(threads);
            }
        }
        closing.push(key);
    }
    // A coordinator under another one that closes is one of its workers.
    coordinators.retain(|key| !workers.contains(key));
    let others = closing.len() - coordinators.len() - workers.len();
    let plural = ghostex_gx_protocol::plural;
    if coordinators.is_empty() {
        return plural(others, "session", "sessions");
    }
    let crew = plural(coordinators.len(), "coordinator", "coordinators");
    let its = if coordinators.len() == 1 {
        "its"
    } else {
        "their"
    };
    let workers = plural(workers.len(), "worker", "workers");
    match others {
        0 => format!("{crew} and {its} {workers}"),
        others => format!(
            "{}, {crew} and {its} {workers}",
            plural(others, "session", "sessions")
        ),
    }
}

/// The question for closing `sessions` (every session the close takes, in order), or `None` when
/// none of them is busy and the close runs as it always has.
pub fn close_confirmation(core: &Core, sessions: &[SessionKey]) -> Option<CloseConfirmation> {
    close_confirmation_for(core, sessions, CloseConfirmMode::Smart)
}

/// [`close_confirmation`] under the user's `confirmSessionClose` choice: Always asks for any
/// session the close takes, Never for none.
pub fn close_confirmation_for(
    core: &Core,
    sessions: &[SessionKey],
    mode: CloseConfirmMode,
) -> Option<CloseConfirmation> {
    if mode == CloseConfirmMode::Never {
        return None;
    }
    let mut asking: Vec<(String, Busy)> = sessions
        .iter()
        .filter_map(|session| {
            let row = core.presentation().session(session)?;
            let busy = match (busy(core, session, &row), mode) {
                (Some(busy), _) => busy,
                (None, CloseConfirmMode::Always) => Busy::Idle,
                (None, _) => return None,
            };
            Some((name(&row), busy))
        })
        .collect();
    // The busy ones lead, so the question names what stops first.
    asking.sort_by_key(|(_, busy)| *busy == Busy::Idle);
    let (first_name, first_busy) = asking.first()?.clone();
    const KEEP: &str = "You can restore them from Search > Chats > Closed.";
    if sessions.len() == 1 {
        let title = match first_busy {
            Busy::Coordinator { open_threads, .. } if open_threads > 0 => {
                format!("Close {first_name} and its {}?", threads(open_threads))
            }
            _ => format!("Close {first_name}?"),
        };
        let message = match first_busy {
            Busy::Coordinator { open_threads, .. } if open_threads > 0 => {
                reason(&first_name, first_busy)
            }
            Busy::Idle => "You can restore it from Search > Chats > Closed.".to_string(),
            _ => format!(
                "{} You can restore it from Search > Chats > Closed.",
                reason(&first_name, first_busy)
            ),
        };
        return Some(CloseConfirmation {
            title,
            message,
            confirm_label: "Close".to_string(),
        });
    }
    let busy_count = asking
        .iter()
        .filter(|(_, busy)| *busy != Busy::Idle)
        .count();
    let mut lines: Vec<String> = asking
        .iter()
        .take(busy_count.min(3))
        .map(|(name, busy)| reason(name, *busy))
        .collect();
    if busy_count > 3 {
        lines.push(format!(
            "{} busy too.",
            ghostex_gx_protocol::plural(busy_count - 3, "more is", "more are")
        ));
    }
    lines.push(KEEP.to_string());
    Some(CloseConfirmation {
        title: format!("Close {}?", what_closes(core, sessions)),
        message: lines.join("\n"),
        confirm_label: "Close all".to_string(),
    })
}

/// Every session a sidebar close command closes, in order: a row's Close (`closeSession`), a
/// multi-selection's (`closeSessions`), a project's Close Inactive, and a menu `batch` of them.
/// Empty for any other command, and for a browser tab, which is not a session.
pub fn sidebar_close_targets(core: &Core, command: &Value) -> Vec<SessionKey> {
    let message = match text_field(command, "type") {
        Some("command") => command.get("message").unwrap_or(command),
        _ => command,
    };
    match text_field(message, "type") {
        Some("batch") => message
            .get("messages")
            .and_then(Value::as_array)
            .map(|messages| {
                messages
                    .iter()
                    .flat_map(|message| sidebar_close_targets(core, message))
                    .collect()
            })
            .unwrap_or_default(),
        Some("closeSession") => text_field(message, "sessionId")
            .filter(|id| !id.starts_with("gpui-browser:"))
            .and_then(SessionKey::parse_sidebar_session_id)
            .into_iter()
            .collect(),
        Some("closeSessions" | "closeInactiveProjectSessions") => plan_bulk_request(core, message)
            .map(|request| {
                request
                    .messages
                    .iter()
                    .flat_map(|message| sidebar_close_targets(core, message))
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::MachineId;

    fn session(session_id: &str, extra: Value) -> Value {
        let mut session = json!({
            "sessionId": session_id,
            "projectId": "P1",
            "groupId": "P1:active",
            "kind": "agent",
            "surface": "workspace",
            "zmxName": format!("S90-P1-{session_id}"),
            "sortKey": format!("000000000000:0:1:{session_id}"),
            "visibleInSidebarByDefault": true,
            "alias": session_id,
            "activity": "idle",
            "lifecycleState": "running",
            "title": session_id,
            "displayTitle": session_id,
            "createdAt": "2026-11-02T01:00:00.000Z",
            "updatedAt": "2026-11-02T01:00:00.000Z",
        });
        for (key, value) in extra.as_object().expect("object") {
            session[key] = value.clone();
        }
        session
    }

    fn thread(session_id: &str, state: &str) -> Value {
        session(
            session_id,
            json!({
                "coordinatorRole": "thread",
                "coordinatorProjectId": "P1",
                "coordinatorSessionId": "Main Coordinator",
                "coordinatorThreadState": state,
            }),
        )
    }

    fn core() -> Core {
        let sessions = vec![
            session(
                "Main Coordinator",
                json!({ "coordinatorRole": "coordinator" }),
            ),
            thread("t-working", "working"),
            thread("t-finished", "finished"),
            thread("t-sleeping", "sleeping"),
            thread("t-done", "done"),
            session("Busy", json!({ "activity": "working" })),
            session("Asking", json!({ "pendingQuestionCount": 1 })),
            session("Idle", json!({})),
            session(
                "Shell",
                json!({ "kind": "terminal", "activity": "working" }),
            ),
        ];
        let ids: Vec<Value> = sessions
            .iter()
            .map(|row| row["sessionId"].clone())
            .collect();
        let snapshot = json!({
            "type": "presentationSnapshot",
            "protocolVersion": crate::protocol::GXSERVER_PROTOCOL_VERSION,
            "serverId": "local",
            "revision": 1,
            "snapshot": {
                "revision": 1,
                "generatedAt": "2026-11-02T01:00:00.000Z",
                "projects": [{
                    "projectId": "P1",
                    "title": "P1",
                    "path": "/tmp/P1",
                    "pathState": "available",
                    "groupIds": ["P1:active"],
                    "sortKey": "1:P1",
                    "createdAt": "2026-11-02T01:00:00.000Z",
                    "updatedAt": "2026-11-02T01:00:00.000Z",
                }],
                "groups": [{
                    "groupId": "P1:active",
                    "projectId": "P1",
                    "title": "Active",
                    "sessionIds": ids,
                    "sortKey": "1:P1:active",
                }],
                "sessions": sessions,
            }
        });
        let mut core = Core::new();
        core.handle_raw_frame(MachineId::Local, &snapshot.to_string(), 0)
            .expect("the frame parses");
        core
    }

    fn key(session_id: &str) -> SessionKey {
        SessionKey::local("P1", session_id)
    }

    #[test]
    fn a_coordinator_names_its_open_threads() {
        let asked = close_confirmation(&core(), &[key("Main Coordinator")]).expect("asks");
        assert_eq!(
            asked.title,
            "Close Main Coordinator and its 4 open threads?"
        );
        // The open Done thread closes too, and its restore leaves it closed.
        assert!(asked
            .message
            .ends_with("brings back the ones that aren't Done."));
        assert_eq!(asked.confirm_label, "Close");
    }

    #[test]
    fn a_busy_agent_asks_and_an_idle_one_or_a_terminal_does_not() {
        let core = core();
        assert_eq!(
            close_confirmation(&core, &[key("Busy")])
                .expect("asks")
                .title,
            "Close Busy?"
        );
        assert!(close_confirmation(&core, &[key("Asking")]).is_some());
        assert_eq!(close_confirmation(&core, &[key("Idle")]), None);
        assert_eq!(close_confirmation(&core, &[key("Shell")]), None);
    }

    #[test]
    fn several_sessions_ask_once_for_all() {
        let asked = close_confirmation(
            &core(),
            &[key("Idle"), key("Busy"), key("Main Coordinator")],
        )
        .expect("asks");
        assert_eq!(
            asked.title,
            "Close 2 sessions, 1 coordinator and its 4 workers?"
        );
        assert_eq!(asked.confirm_label, "Close all");
        // Its threads picked with it (Close All on Parked) count once.
        let parked = [key("Main Coordinator"), key("t-working"), key("t-done")];
        assert_eq!(
            close_confirmation(&core(), &parked).expect("asks").title,
            "Close 1 coordinator and its 4 workers?"
        );
    }

    #[test]
    fn the_sidebar_close_doors_name_their_sessions() {
        let core = core();
        let row = key("Busy").to_sidebar_session_id();
        assert_eq!(
            sidebar_close_targets(
                &core,
                &json!({ "type": "command", "message": { "type": "closeSession", "sessionId": row } })
            ),
            vec![key("Busy")]
        );
        assert_eq!(
            sidebar_close_targets(
                &core,
                &json!({ "type": "command", "message": { "type": "setSessionPinned", "sessionId": row } })
            ),
            Vec::<SessionKey>::new()
        );
    }

    #[test]
    fn a_close_names_its_door_for_the_close_log() {
        let core = core();
        let row = key("Busy").to_sidebar_session_id();
        let plan = |message: Value| {
            super::super::close::plan_close_request(&core, &message)
                .expect("a close")
                .rpc_params["closeSource"]
                .clone()
        };
        assert_eq!(
            plan(
                json!({ "type": "closeSession", "sessionId": row, "closeSource": "sidebarRowButton" })
            ),
            json!("desktop.sidebarRowButton")
        );
        assert_eq!(
            plan(json!({ "type": "closeSession", "sessionId": row })),
            json!("desktop.sidebar")
        );
        let below = super::super::bulk::plan_bulk_request(
            &core,
            &json!({ "type": "closeSessions", "sessionIds": [row], "closeSource": "closeBelow" }),
        )
        .expect("a bulk close");
        assert_eq!(below.messages[0]["closeSource"], json!("closeBelow"));
    }
}
