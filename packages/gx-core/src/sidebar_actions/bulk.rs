//! The bulk, project and collection actions: which rows they act on, and in what order.
//!
//! CDXC:Sessions 2026-09-20 WHY:
//! Almost nothing here is new behaviour. Every one of these payloads ends in the per-session
//! actions the store already owns (sleep, wake, close), so a port that reimplemented them would
//! have written a second copy of the declined leg, the replacement focus and the echo guard. What
//! these payloads really are is a SET and an ORDER, and that is what this file answers: which rows
//! the action touches, in which order, and whether the fan-out is paced.
//!
//! Two shapes reach it.
//!
//! - A `batch` is the renderer's own envelope. The bulk menu and every collection menu build one
//!   ("Sleep Selected", a collection's Pin, Tag or Full Reload) as a list of ordinary per-session
//!   messages, optionally clearing the multi-selection first, and the controller posts each one.
//!   So the batch needs no set of its own and no pacing: it is exactly the messages the menu built.
//! - The plural payloads (`setSessionsSleeping`, `closeSessions`, `setGroupSleeping`,
//!   `sleepInactiveProjectSessions`, `closeInactiveProjectSessions`,
//!   `wakeProjectSleepingSessions`, `sleepInactiveCoordinatorThreads`) resolve a set here and then
//!   fan out into the same per-session messages.
//!
//! **The pacing is a decision, not an implementation detail.** A bulk SLEEP through
//! `setSessionsSleeping` runs one request at a time with 350 ms between them, and wake and close do
//! not (`CDXC:SessionSleep 2026-06-27-02:05`: restoring a session needs no terminal teardown
//! throttling). A batch of per-session sleeps from the bulk MENU is not paced either, because it
//! never goes through the plural payload. Getting that backwards is invisible in any list
//! comparison and would either hammer the daemon or make Sleep Selected feel broken, so the plan
//! carries the interval (the parity gate compared it while the TypeScript still ran).
//!
//! Ported from `setSessionsSleeping`, `setGroupSleeping`, `collectInactiveProjectSessionIds` and
//! `wakeProjectSleepingSessions` in the deleted `gxserver-runtime/auto-sleep.ts` (frozen for the
//! gates in the since-deleted `tooling/gx-core/bulk-sleep-pacing-frozen.ts`) and the deleted
//! sidebar page's `controller.ts` (the `batch` arm).
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/sidebar_bulk.rs.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::core::Core;
use crate::keys::{MachineId, ProjectKey, SessionKey};

use super::resolve::text_field;

use ghostex_gx_protocol::{LifecycleState, SessionActivity};

/// `GPUI_SIDEBAR_BULK_SLEEP_INTERVAL_MS`.
pub const BULK_SLEEP_INTERVAL_MS: u64 = 350;

/// What the renderer's `batch` envelope asks for: clear the multi-selection, then post each
/// message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatchPlan {
    pub clear_selection: bool,
    pub messages: Vec<Value>,
}

impl BatchPlan {
    pub fn to_json(&self) -> Value {
        json!({ "clearSelection": self.clear_selection, "messages": self.messages })
    }
}

/// The `batch` command, or `None` when this is not one.
///
/// The messages are passed on exactly as the menu built them, in order. Nothing is resolved,
/// filtered or reordered here: the menu already decided which rows it offers the action for, which
/// is what `createNativeBulkMenu` and `createNativeCollectionMenu` do, and re-deciding it would be
/// a second place for the two to differ.
pub fn plan_batch(command: &Value) -> Option<BatchPlan> {
    if text_field(command, "type")? != "batch" {
        return None;
    }
    let messages = command.get("messages")?.as_array()?.clone();
    Some(BatchPlan {
        clear_selection: command
            .get("clearSelection")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        messages,
    })
}

/// Which per-session action a plural payload fans out into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkAction {
    Sleep,
    Wake,
    Close,
}

impl BulkAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sleep => "sleep",
            Self::Wake => "wake",
            Self::Close => "close",
        }
    }

    /// The per-session message the fan-out posts, which is the payload the single-session path
    /// already answers.
    fn message(self, sidebar_session_id: &str) -> Value {
        match self {
            Self::Sleep => json!({
                "type": "setSessionSleeping",
                "sessionId": sidebar_session_id,
                "sleeping": true,
            }),
            Self::Wake => json!({
                "type": "setSessionSleeping",
                "sessionId": sidebar_session_id,
                "sleeping": false,
            }),
            Self::Close => json!({ "type": "closeSession", "sessionId": sidebar_session_id }),
        }
    }
}

/// A plural payload, resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkRequest {
    pub action: BulkAction,
    /// The per-session messages, in the order the TypeScript issues them.
    pub messages: Vec<Value>,
    /// Milliseconds between requests, or zero for the concurrent fan-out.
    pub interval_ms: u64,
    /// `focusProjectId` runs BEFORE the fan-out for a project wake, and for nothing else. A REMOTE
    /// project wake leaves it `None`: the remote branch of `wakeProjectSleepingSessions` never
    /// moves the active project.
    pub focus_project: Option<ProjectKey>,
    /// The project a project-scoped payload resolved, or `None` for the two explicit id lists,
    /// whose ids can name any machine. Kept so a host can report which machine acted without
    /// reading an id back out of a message.
    pub project: Option<ProjectKey>,
}

impl BulkRequest {
    /// Whether each request must come HOME before the interval starts and the next one goes out.
    ///
    /// CDXC:SessionSleep 2026-09-21 WHY:
    /// `runGpuiSidebarBulkSleepPaced` awaits `sleepTarget` and only then waits the interval, so a
    /// paced sleep is one request at a time in the strict sense: the second is not sent while the
    /// first is still in flight. The host used to post one message every 350 ms without waiting,
    /// which overlaps teardowns whenever a sleep takes longer than the interval, and a remote sleep
    /// always does (the tunnel, then the machine's own snapshot re-read). Wake and close go through
    /// `Promise.all` and wait for nothing.
    pub fn waits_for_each(&self) -> bool {
        self.interval_ms > 0
    }

    /// Whether the resolved project is on a remote machine. `false` for the two explicit id lists,
    /// which carry no project of their own.
    pub fn is_remote_project(&self) -> bool {
        self.project
            .as_ref()
            .is_some_and(|project| !project.machine.is_local())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "action": self.action.as_str(),
            "intervalMs": self.interval_ms,
            "waitsForEach": self.waits_for_each(),
            "remoteProject": self.is_remote_project(),
            "focusProject": self
                .focus_project
                .as_ref()
                .map(ProjectKey::to_workspace_project_id),
            "messages": self.messages,
        })
    }
}

/// Every plural payload this file answers.
pub const BULK_MESSAGE_TYPES: [&str; 7] = [
    "setSessionsSleeping",
    "closeSessions",
    "setGroupSleeping",
    "sleepInactiveProjectSessions",
    "closeInactiveProjectSessions",
    "wakeProjectSleepingSessions",
    "sleepInactiveCoordinatorThreads",
];

/// Whether this payload is one this file answers, without resolving anything.
pub fn owns_bulk_message(message: &Value) -> bool {
    text_field(message, "type").is_some_and(|kind| BULK_MESSAGE_TYPES.contains(&kind))
}

/// Whether this command is the renderer's batch envelope.
pub fn owns_batch_command(command: &Value) -> bool {
    text_field(command, "type") == Some("batch")
}

/// The plural payloads, or `None` when this file does not own one.
///
/// CDXC:SessionSleep 2026-09-21 DECISION:
/// Asked whether Sleep, Wake, Sleep Inactive and Close Inactive on a whole project should also
/// affect that project's browser tabs, the user chose SESSIONS ONLY: "Project actions touch only
/// the project's sessions; browser tabs are managed from the view tab strip, where they live now."
/// So these four sets are the project's daemon rows and nothing else, on this computer and on a
/// remote machine, in the store and in the old runtime alike. This supersedes the browser hand-off
/// refusal of 2026-09-20 and its `BrowserTabsInput` "not supplied refuses" guard, both removed: the
/// payloads no longer read an app-tab list, so there is nothing for a missing one to be mistaken
/// for. Wake used to open each sleeping tab in the Browser view one after another, which is what
/// "waking" a tab meant there.
///
/// A REMOTE group is answered here too, since the per-row legs were ported: each row becomes the
/// same `setSessionSleeping` or `closeSession` message a local row does, carrying that machine's
/// scoped session id, and the host sends it down that machine's tunnel. The one thing the remote
/// branch does NOT do is move the active project: `wakeProjectSleepingSessions` calls
/// `focusProjectId` only on its local branch, so a remote project wake wakes the rows and leaves
/// the user where they are.
///
/// Refused, with the reason at each refusal:
///
/// - **A machine whose rows this store has not loaded.** For this computer that is
///   `!this.presentation`, an early return that happens BEFORE a project wake moves the active
///   project. For a remote machine the reason is different and stronger: the old runtime keeps the
///   LAST SEEN presentation of a machine that is not connected, so it can still resolve a set the
///   store has no rows for, and answering with zero rows would silently do nothing where the old
///   runtime acts.
/// - **A user-made session group** (`gpui-wsg:`), whose membership is the workspace session groups
///   document, the fourth client-storage key with its own writer and its own pending-push guard.
/// - **A group id that does not parse**, which is the TypeScript's own early return.
/// - **An explicit id list naming a row this store cannot resolve** is NOT refused: the plural
///   payloads parse each id independently and the single-session path answers each one, exactly as
///   the fan-out does there.
///
/// Ported from `setGroupSleeping`, `collectInactiveProjectSessionIds` and
/// `wakeProjectSleepingSessions` in `gxserver-runtime/auto-sleep.ts` (deleted with QuickJS on
/// 2026-09-25).
///
/// SEE-ALSO: apps/desktop/src/app/gx_store/sidebar_bulk.rs.
pub fn plan_bulk_request(core: &Core, message: &Value) -> Option<BulkRequest> {
    match text_field(message, "type")? {
        // An explicit list from a multi-selection. The ids are the menu's own and are fanned out
        // untouched; only the direction decides the pacing.
        "setSessionsSleeping" => {
            let sleeping = message.get("sleeping")?.as_bool()?;
            let ids = explicit_session_ids(message)?;
            let action = match sleeping {
                true => BulkAction::Sleep,
                false => BulkAction::Wake,
            };
            Some(bulk(action, ids, None, None))
        }
        "closeSessions" => {
            let ids = explicit_session_ids(message)?;
            let door = text_field(message, "closeSource").unwrap_or("multipleSessions");
            Some(with_close_source(
                bulk(BulkAction::Close, ids, None, None),
                door,
            ))
        }
        // An orchestrator's own threads, wherever their projects are. Resolved when the item is
        // clicked, not when the menu opened, so a thread that started working in between stays
        // awake. Refused, like a project action, on a machine whose rows are not live.
        "sleepInactiveCoordinatorThreads" => {
            let coordinator =
                SessionKey::parse_sidebar_session_id(text_field(message, "sessionId")?)?;
            core.presentation().loaded_live(&coordinator.machine)?;
            let ids = coordinator_thread_keys(core, &coordinator, |row| {
                is_inactive(row) && !has_busy_threads(core, &coordinator.machine, row)
            })
            .iter()
            .map(SessionKey::to_sidebar_session_id)
            .collect();
            Some(bulk(
                BulkAction::Sleep,
                ids,
                None,
                Some(coordinator.project_key()),
            ))
        }
        // The project-scoped ones resolve their own set.
        kind => {
            let project = project_of_group(message)?;
            // `if (!projectId || !this.presentation) return`. Three of the four payloads would
            // answer a machine with no presentation with an empty set, which is what the early
            // return does anyway, but `wakeProjectSleepingSessions` moves the active project FIRST
            // and the early return happens before it: answering here would jump the user to a
            // project whose rows nobody has yet. This is the store's not-loaded state, not an empty
            // one, and it is the refusal PLAN.md asks for rather than a guess at zero rows.
            //
            // CORRECTED 2026-09-21: the reason written here for the REMOTE side was wrong, and it
            // mattered the moment the store started holding last-seen rows. It said the old runtime
            // can resolve the set from its last-seen copy, so a refusal hands it work. It cannot:
            // all four payloads read `this.remotePresentations`, which a machine that has not
            // streamed in this run is absent from, while the copy it DRAWS is the separate
            // `remoteLastSeenPresentations`. So a project action on an offline remote machine does
            // nothing over there, and `loaded_live` keeps it doing nothing here rather than firing
            // one doomed request per row down a tunnel that does not exist.
            core.presentation().loaded_live(&project.machine)?;
            let (action, rows) = match kind {
                "setGroupSleeping" => {
                    let sleeping = message.get("sleeping")?.as_bool()?;
                    let action = match sleeping {
                        true => BulkAction::Sleep,
                        false => BulkAction::Wake,
                    };
                    // `lifecycleState === (sleeping ? 'running' : 'sleeping')`: only the rows the
                    // action can move, so a group of sleeping sessions asked to sleep calls
                    // nothing at all.
                    let wanted = match sleeping {
                        true => LifecycleState::Running,
                        false => LifecycleState::Sleeping,
                    };
                    (
                        action,
                        // Native chats are not slept or woken in bulk (CDXC:SessionSleep 2026-11-27 in sidebar_menu/capabilities.rs).
                        project_rows(core, &project, |row| {
                            row.lifecycle_state == wanted && !row.non_cli_mode
                        }),
                    )
                }
                "wakeProjectSleepingSessions" => (
                    BulkAction::Wake,
                    project_rows(core, &project, |row| {
                        row.lifecycle_state == LifecycleState::Sleeping && !row.non_cli_mode
                    }),
                ),
                "sleepInactiveProjectSessions" => (
                    BulkAction::Sleep,
                    project_rows(core, &project, |row| {
                        is_inactive(row)
                            && !row.non_cli_mode
                            && !has_busy_threads(core, &project.machine, row)
                    }),
                ),
                "closeInactiveProjectSessions" => (
                    BulkAction::Close,
                    project_rows(core, &project, |row| {
                        is_inactive(row) && !has_busy_threads(core, &project.machine, row)
                    }),
                ),
                _ => return None,
            };
            let ids = rows
                .into_iter()
                .map(|session_id| {
                    SessionKey {
                        machine: project.machine.clone(),
                        project_id: project.project_id.clone(),
                        session_id,
                    }
                    .to_sidebar_session_id()
                })
                .collect();
            // Only the project wake moves the active project, and it does so BEFORE the fan-out,
            // which is why it is part of the request rather than a follow-up. `focusProjectId` is
            // on the LOCAL branch of `wakeProjectSleepingSessions` only; the remote branch resolves
            // its set and calls nothing else, so a remote wake must not move the user.
            let focus = match kind {
                "wakeProjectSleepingSessions" if project.machine.is_local() => {
                    Some(project.clone())
                }
                _ => None,
            };
            let request = bulk(action, ids, focus, Some(project));
            Some(match kind {
                "closeInactiveProjectSessions" => with_close_source(request, "closeInactive"),
                _ => request,
            })
        }
    }
}

/// Names the door on each per-session close a plural close fans out into, for gxserver's one line
/// per close (`close_source` in close.rs).
fn with_close_source(mut request: BulkRequest, door: &str) -> BulkRequest {
    for message in &mut request.messages {
        message["closeSource"] = json!(door);
    }
    request
}

/// The plan for one resolved set. The pacing rule lives here so the four project payloads and the
/// two explicit ones cannot answer it differently.
fn bulk(
    action: BulkAction,
    ids: Vec<String>,
    focus_project: Option<ProjectKey>,
    project: Option<ProjectKey>,
) -> BulkRequest {
    BulkRequest {
        messages: ids.iter().map(|id| action.message(id)).collect(),
        // `runGpuiSidebarBulkSleepPaced` is reached only by the SLEEP direction of
        // `setSessionsSleeping`; wake and close go through `Promise.all`.
        interval_ms: match action {
            BulkAction::Sleep => BULK_SLEEP_INTERVAL_MS,
            _ => 0,
        },
        action,
        focus_project,
        project,
    }
}

fn explicit_session_ids(message: &Value) -> Option<Vec<String>> {
    Some(
        message
            .get("sessionIds")?
            .as_array()?
            .iter()
            .filter_map(|id| id.as_str().map(str::to_string))
            .collect(),
    )
}

/// `parseGpuiRemotePresentationGroupId` then `parseGxserverPresentationProjectGroupId`, which are
/// string parses and ask the store nothing. A user-made session group (`gpui-wsg:`) and anything
/// else that is not a project group fail the parse and are refused here.
fn project_of_group(message: &Value) -> Option<ProjectKey> {
    let group_id = text_field(message, "groupId")?;
    ProjectKey::parse_sidebar_group_id(group_id)
}

/// `isGpuiInactiveProjectPresentationSession`: awake, and neither working nor waiting on the user.
/// Stopped history that is pinned, tagged or starred stays in the presentation and is deliberately
/// NOT included, because sleeping it would promote it back into the active shelf.
/// CDXC:SessionSleep 2026-09-24 DECISION:
/// User: a session with a background shell or monitor still running (the grey dot) is not inactive; Sleep Inactive and Close Inactive leave it alone.
/// CDXC:SessionSleep 2026-10-01 DECISION:
/// User: "please don't sleep terminal sessions that have shell running or a question status", so a session with an unanswered question card (the pink question dot) is not inactive either.
pub(super) fn is_inactive(row: &ghostex_gx_protocol::PresentationSession) -> bool {
    row.lifecycle_state == LifecycleState::Running
        && row.activity != SessionActivity::Working
        && row.activity != SessionActivity::Attention
        && !row.has_question()
        && !row.awaiting_approval
        && row.background_work_detected_at.is_none()
        // A coordinator's thread gxserver reads as working by its transcript, though its hooks
        // say it stopped (server/src/coordinators/live.rs).
        && row.coordinator_thread_state.as_deref() != Some("working")
}

/// Whether work is left under `row`: a thread of its or a subworker it opened, or one under those,
/// works, waits on the user, runs a background process or stands still with a red dot
/// (`blockedSince`). True as well for any chat that stands still itself.
///
/// CDXC:SessionSleep 2026-12-27 DECISION:
/// User, asked whether Close Inactive and Sleep Inactive leave a coordinator alone while something runs under it (and chats that stopped with a red dot): "yea it should leave coordinator that has working workers or sub workers alone for sure. working or has bg process then let's please leave it".
/// The thread state alone does not tell: it calls a thread quiet while only a background process runs or its question is a form in the chat, and done once it was marked done, even mid-turn. Of a thread on another computer only `coordinator_remote_threads` is known here. Closing a stopped chat would drop the card that continues it. Close and Sleep on the row itself still go through.
/// SEE-ALSO: server/src/server/coordinator_close.rs (what a close takes along), server/src/coordinators/auto_sleep.rs (the automatic sleep's own rule), server/src/coordinators/sleep_threads.rs (this test's twin in gxserver), apps/mobile/app/src/screens/sessions-screen/inactive-sessions.ts (the phone's).
pub(crate) fn has_busy_threads(
    core: &Core,
    machine: &MachineId,
    row: &ghostex_gx_protocol::PresentationSession,
) -> bool {
    let active = |state: Option<&str>| matches!(state, Some("working" | "waiting"));
    let Some(loaded) = core.presentation().loaded_live(machine) else {
        return false;
    };
    let mut openers = vec![row];
    let mut next = 0;
    while let Some(row) = openers.get(next).copied() {
        next += 1;
        if row.blocked_since.is_some() && row.lifecycle_state != LifecycleState::Stopped {
            return true;
        }
        let mut remote = row.coordinator_remote_threads.iter().flatten();
        if remote.any(|thread| thread.background_work || active(thread.thread_state.as_deref())) {
            return true;
        }
        // Only these have rows under them, so the others never walk the list.
        if row.coordinator_role.as_deref() != Some("coordinator") && !row.is_lead {
            continue;
        }
        let opener = SessionKey {
            machine: machine.clone(),
            project_id: row.project_id.clone(),
            session_id: row.session_id.clone(),
        };
        for thread in loaded
            .server_sessions()
            .filter(|thread| is_thread_of(thread, &opener) || is_subworker_of(thread, &opener))
        {
            // Of the sleeping rows only a coordinator's still counts what waits on the user, and any
            // still shows what only the user may allow.
            if thread.has_question() || thread.awaiting_approval {
                return true;
            }
            if thread.lifecycle_state == LifecycleState::Running
                && (thread.activity == SessionActivity::Working
                    || thread.background_work_detected_at.is_some()
                    || active(thread.coordinator_thread_state.as_deref()))
            {
                return true;
            }
            if !openers.iter().any(|seen| std::ptr::eq(*seen, thread)) {
                openers.push(thread);
            }
        }
    }
    false
}

/// The message that puts to sleep (or closes) the ones of `sessions` that a project's Sleep Inactive
/// (or Close Inactive) would, for a set of chats that is no project, as a lane of Ghostex Flow.
/// `None` when there is none.
pub fn inactive_sessions_message(
    core: &Core,
    sessions: impl Iterator<Item = SessionKey>,
    action: BulkAction,
) -> Option<Value> {
    let inactive = |key: &SessionKey| {
        // Refused on a computer that is out of reach, like a project's.
        let live = core.presentation().loaded_live(&key.machine).is_some();
        let row = core.presentation().session(key).filter(|_| live);
        row.is_some_and(|row| {
            is_inactive(&row)
                && !has_busy_threads(core, &key.machine, &row)
                && (action == BulkAction::Close || !row.non_cli_mode)
        })
    };
    let ids: Vec<String> = sessions
        .filter(inactive)
        .map(|key| key.to_sidebar_session_id())
        .collect();
    if ids.is_empty() {
        return None;
    }
    Some(match action {
        BulkAction::Close => json!({
            "type": "closeSessions",
            "sessionIds": ids,
            "closeSource": "closeInactive",
        }),
        _ => json!({
            "type": "setSessionsSleeping",
            "sessionIds": ids,
            "sleeping": action == BulkAction::Sleep,
        }),
    })
}

/// The project's rows that pass a test, in the daemon's own array order.
///
/// The order is rebuilt from `sortKey` rather than read off a list, for the reason
/// `localProjectTransitionSessionIds` gives: the store keeps rows by id, the daemon orders its
/// array by the byte order of that key, and a store built from deltas has no array order to read.
/// It matters here because the order is the order the requests go out in, and a paced sleep makes
/// that visible: the rows go to sleep one at a time, in this order, 350 ms apart.
pub(super) fn project_rows(
    core: &Core,
    project: &ProjectKey,
    keep: impl Fn(&ghostex_gx_protocol::PresentationSession) -> bool,
) -> Vec<String> {
    // `loaded_live`: every caller is behind the same refusal, and a second reader of the same
    // rule that used the looser test is how the two drift.
    let Some(loaded) = core.presentation().loaded_live(&project.machine) else {
        return Vec::new();
    };
    let mut rows: Vec<(&str, &str)> = loaded
        .server_sessions()
        .filter(|row| row.project_id == project.project_id && keep(row))
        .map(|row| (row.sort_key.as_str(), row.session_id.as_str()))
        .collect();
    rows.sort_unstable();
    rows.into_iter()
        .map(|(_, session_id)| session_id.to_string())
        .collect()
}

/// Whether a row is one of this orchestrator's own threads (not a thread of one of its threads, nor
/// one it only stands in for while the thread's own coordinator is closed: closing it or Sleep
/// Inactive Threads leaves that one alone, CDXC:Coordinators 2026-12-30 DECISION in
/// server/src/coordinators/left_workers.rs).
fn is_thread_of(row: &ghostex_gx_protocol::PresentationSession, coordinator: &SessionKey) -> bool {
    !row.coordinator_stands_in
        && row.coordinator_session_id.as_deref() == Some(coordinator.session_id.as_str())
        && row.coordinator_project_id.as_deref() == Some(coordinator.project_id.as_str())
        && !(row.session_id == coordinator.session_id && row.project_id == coordinator.project_id)
}

/// Whether an agent in the session `opener` opened `row` (server/src/agents/subworker_links/).
fn is_subworker_of(row: &ghostex_gx_protocol::PresentationSession, opener: &SessionKey) -> bool {
    row.is_subworker
        && row.lead_session_id.as_deref() == Some(opener.session_id.as_str())
        && row.lead_project_id.as_deref() == Some(opener.project_id.as_str())
        && !(row.session_id == opener.session_id && row.project_id == opener.project_id)
}

/// An orchestrator's threads that pass a test, in the daemon's own array order (see
/// `project_rows`). Threads live on the orchestrator's machine but may be in any of its projects.
///
/// CDXC:Coordinators 2026-10-13 DECISION:
/// User: "right click on orchestrator and sleep", "Should just be sleep inactive not park". An orchestrator row's menu offers Sleep Inactive Threads, which sleeps the orchestrator's own threads that the project menu's Sleep Inactive would sleep (`is_inactive`: awake, not working, not waiting on a question or approval, no background work). The orchestrator itself, its threads' own threads and every other session are left alone, and nothing is parked.
/// User, 2026-12-27: "leave coordinator that has working workers or sub workers alone for sure" (`has_busy_threads`), so a thread with work left under it, or stopped with a red dot, is left alone here too.
/// SEE-ALSO: sidebar_menu/session.rs (the row), sidebar_menu/menus.rs (`coordinators_with_inactive_threads` decides whether it is enabled).
pub(crate) fn coordinator_thread_keys(
    core: &Core,
    coordinator: &SessionKey,
    keep: impl Fn(&ghostex_gx_protocol::PresentationSession) -> bool,
) -> Vec<SessionKey> {
    let Some(loaded) = core.presentation().loaded_live(&coordinator.machine) else {
        return Vec::new();
    };
    let mut rows: Vec<&ghostex_gx_protocol::PresentationSession> = loaded
        .server_sessions()
        .filter(|row| is_thread_of(row, coordinator) && keep(row))
        .collect();
    rows.sort_unstable_by(|a, b| a.sort_key.cmp(&b.sort_key));
    rows.into_iter()
        .map(|row| SessionKey {
            machine: coordinator.machine.clone(),
            project_id: row.project_id.clone(),
            session_id: row.session_id.clone(),
        })
        .collect()
}

/// Single-pass `O(S)` index over a live machine's sessions for sidebar menu predicates
/// (`takes_nothing` and `coordinators_with_inactive_threads`), replacing per-project `O(P * S)`
/// and per-coordinator `O(P * C * S)` scans with exact `has_busy_threads` semantics.
///
/// CDXC:Sidebar 2026-12-28 WHY: `SidebarMenus::new` previously called `plan_bulk_request` twice per project that looked inactive, scanning every session on the machine per project and re-scanning every session per coordinator/lead in `has_busy_threads`. On a 600-project / 2,500-session store that did millions of session checks on every sidebar install. Indexing parent -> child edges once per live machine computes the exact same project and coordinator sets in a single pass.
pub(crate) struct MachineBulkSummary {
    projects_with_sleep_inactive: HashSet<String>,
    projects_with_close_inactive: HashSet<String>,
    coordinators_with_inactive: HashSet<SessionKey>,
}

impl MachineBulkSummary {
    /// Builds the summary for `machine` when its rows are live (`loaded_live`), or `None` when
    /// the machine is not live (offline or `last_seen`), matching `plan_bulk_request`'s refusal.
    pub(crate) fn build(core: &Core, machine: &MachineId) -> Option<Self> {
        let loaded = core.presentation().loaded_live(machine)?;
        let sessions: Vec<&ghostex_gx_protocol::PresentationSession> =
            loaded.server_sessions().collect();
        let count = sessions.len();
        let mut key_to_idx: HashMap<(&str, &str), usize> = HashMap::with_capacity(count);
        for (idx, row) in sessions.iter().enumerate() {
            key_to_idx.insert((row.project_id.as_str(), row.session_id.as_str()), idx);
        }

        // Only coordinators and leads can have rows nested under them (same guard as
        // `has_busy_threads`).
        let is_opener = |row: &ghostex_gx_protocol::PresentationSession| {
            row.coordinator_role.as_deref() == Some("coordinator") || row.is_lead
        };
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); count];
        for (child_idx, row) in sessions.iter().enumerate() {
            let mut thread_parent = None;
            if let (Some(cp), Some(cs)) = (
                row.coordinator_project_id.as_deref(),
                row.coordinator_session_id.as_deref(),
            ) {
                let own = !row.coordinator_stands_in; // `is_thread_of`
                if own && (cp != row.project_id.as_str() || cs != row.session_id.as_str()) {
                    if let Some(&parent_idx) = key_to_idx.get(&(cp, cs)) {
                        if is_opener(sessions[parent_idx]) {
                            children[parent_idx].push(child_idx);
                            thread_parent = Some(parent_idx);
                        }
                    }
                }
            }
            if row.is_subworker {
                if let (Some(lp), Some(ls)) = (
                    row.lead_project_id.as_deref(),
                    row.lead_session_id.as_deref(),
                ) {
                    if lp != row.project_id.as_str() || ls != row.session_id.as_str() {
                        if let Some(&parent_idx) = key_to_idx.get(&(lp, ls)) {
                            if is_opener(sessions[parent_idx]) && thread_parent != Some(parent_idx)
                            {
                                children[parent_idx].push(child_idx);
                            }
                        }
                    }
                }
            }
        }

        let active = |state: Option<&str>| matches!(state, Some("working" | "waiting"));
        let mut seen_stamp: Vec<u32> = vec![0; count];
        let mut current_stamp: u32 = 0;
        let mut queue: Vec<usize> = Vec::new();
        let mut has_busy = |root_idx: usize| -> bool {
            let root = sessions[root_idx];
            if (root.blocked_since.is_some() && root.lifecycle_state != LifecycleState::Stopped)
                || root
                    .coordinator_remote_threads
                    .iter()
                    .flatten()
                    .any(|thread| thread.background_work || active(thread.thread_state.as_deref()))
            {
                return true;
            }
            if !is_opener(root) || children[root_idx].is_empty() {
                return false;
            }
            current_stamp = current_stamp.wrapping_add(1);
            if current_stamp == 0 {
                seen_stamp.fill(0);
                current_stamp = 1;
            }
            queue.clear();
            queue.push(root_idx);
            seen_stamp[root_idx] = current_stamp;
            let mut head = 0;
            while let Some(&node_idx) = queue.get(head) {
                head += 1;
                let node = sessions[node_idx];
                if head > 1
                    && ((node.blocked_since.is_some()
                        && node.lifecycle_state != LifecycleState::Stopped)
                        || node
                            .coordinator_remote_threads
                            .iter()
                            .flatten()
                            .any(|thread| {
                                thread.background_work || active(thread.thread_state.as_deref())
                            }))
                {
                    return true;
                }
                if !is_opener(node) {
                    continue;
                }
                for &child_idx in &children[node_idx] {
                    let thread = sessions[child_idx];
                    if thread.has_question() || thread.awaiting_approval {
                        return true;
                    }
                    if thread.lifecycle_state == LifecycleState::Running
                        && (thread.activity == SessionActivity::Working
                            || thread.background_work_detected_at.is_some()
                            || active(thread.coordinator_thread_state.as_deref()))
                    {
                        return true;
                    }
                    if seen_stamp[child_idx] != current_stamp {
                        seen_stamp[child_idx] = current_stamp;
                        queue.push(child_idx);
                    }
                }
            }
            false
        };

        let mut projects_with_sleep_inactive = HashSet::new();
        let mut projects_with_close_inactive = HashSet::new();
        let mut coordinators_with_inactive = HashSet::new();

        for (idx, row) in sessions.iter().enumerate() {
            if !is_inactive(row) || has_busy(idx) {
                continue;
            }
            if !projects_with_close_inactive.contains(row.project_id.as_str()) {
                projects_with_close_inactive.insert(row.project_id.clone());
            }
            if !row.non_cli_mode && !projects_with_sleep_inactive.contains(row.project_id.as_str())
            {
                projects_with_sleep_inactive.insert(row.project_id.clone());
            }
            if let (Some(cp), Some(cs)) = (
                row.coordinator_project_id.as_deref(),
                row.coordinator_session_id.as_deref(),
            ) {
                let own = !row.coordinator_stands_in; // `is_thread_of`
                if own && (cp != row.project_id.as_str() || cs != row.session_id.as_str()) {
                    coordinators_with_inactive.insert(SessionKey {
                        machine: machine.clone(),
                        project_id: cp.to_string(),
                        session_id: cs.to_string(),
                    });
                }
            }
        }

        Some(Self {
            projects_with_sleep_inactive,
            projects_with_close_inactive,
            coordinators_with_inactive,
        })
    }

    pub(crate) fn has_sleep_inactive(&self, project_id: &str) -> bool {
        self.projects_with_sleep_inactive.contains(project_id)
    }

    pub(crate) fn has_close_inactive(&self, project_id: &str) -> bool {
        self.projects_with_close_inactive.contains(project_id)
    }

    pub(crate) fn take_coordinators_with_inactive(&mut self) -> HashSet<SessionKey> {
        std::mem::take(&mut self.coordinators_with_inactive)
    }
}

/// The orchestrators on a machine that have at least one thread Sleep Inactive Threads would
/// sleep, so their menu row is enabled. The same test the click resolves with.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn coordinators_with_inactive_threads(
    core: &Core,
    machine: &crate::keys::MachineId,
) -> std::collections::HashSet<SessionKey> {
    let Some(loaded) = core.presentation().loaded_live(machine) else {
        return std::collections::HashSet::new();
    };
    loaded
        .server_sessions()
        .filter(|row| {
            row.coordinator_session_id.is_some()
                && is_inactive(row)
                && !has_busy_threads(core, machine, row)
        })
        .filter_map(|row| {
            let coordinator = SessionKey {
                machine: machine.clone(),
                project_id: row.coordinator_project_id.clone()?,
                session_id: row.coordinator_session_id.clone()?,
            };
            is_thread_of(row, &coordinator).then_some(coordinator)
        })
        .collect()
}

/// The counters a host reports, named here so the record and the gate agree on what they mean.
pub fn bulk_request_summary(request: &BulkRequest) -> Value {
    let mut summary = Map::new();
    summary.insert(
        "action".to_string(),
        Value::String(request.action.as_str().to_string()),
    );
    summary.insert(
        "rows".to_string(),
        Value::Number((request.messages.len() as u64).into()),
    );
    summary.insert(
        "intervalMs".to_string(),
        Value::Number(request.interval_ms.into()),
    );
    summary.insert(
        "focusProject".to_string(),
        Value::Bool(request.focus_project.is_some()),
    );
    summary.insert(
        "remoteProject".to_string(),
        Value::Bool(request.is_remote_project()),
    );
    Value::Object(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghostex_gx_protocol::GXSERVER_PROTOCOL_VERSION;

    #[test]
    fn open_question_card_is_not_inactive_without_async_questions() {
        let row: ghostex_gx_protocol::PresentationSession = serde_json::from_value(json!({
            "projectId": "project",
            "sessionId": "asking",
            "groupId": "project:active",
            "kind": "agent",
            "surface": "workspace",
            "title": "Asking",
            "lifecycleState": "running",
            "activity": "idle",
            "awaitingAnswer": true,
            "pendingQuestionCount": 0,
        }))
        .expect("presentation session");
        assert!(!is_inactive(&row));
    }

    #[test]
    fn machine_bulk_summary_matches_plan_bulk_request_and_coordinators() {
        let mut core = Core::new();
        let projects: Vec<Value> = (1..=9)
            .map(|i| {
                let p = format!("p{i}");
                json!({
                    "projectId": p, "title": p, "path": format!("/s/{p}"),
                    "pathState": "available", "groupIds": [format!("{p}:active")], "sortKey": p,
                    "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
                })
            })
            .collect();
        let sess = |p: &str, s: &str, mut extra: Map<String, Value>| {
            let mut obj = json!({
                "projectId": p, "sessionId": s, "groupId": format!("{p}:active"),
                "kind": "agent", "surface": "workspace", "title": s,
                "lifecycleState": "running", "activity": "idle", "sortKey": s,
                "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
            })
            .as_object()
            .unwrap()
            .clone();
            obj.append(&mut extra);
            Value::Object(obj)
        };
        let mut sessions = vec![
            // p1: plain idle terminal
            sess("p1", "s1", Map::new()),
            // p2: working terminal
            sess("p2", "s2", json!({"activity": "working"}).as_object().unwrap().clone()),
            // p3: native chat (non_cli_mode: closeable, not sleepable)
            sess("p3", "s3", json!({"nonCliMode": true}).as_object().unwrap().clone()),
            // p4: running blocked chat (neither sleep nor close)
            sess("p4", "s4", json!({"blockedSince": "2026-12-27T01:30:00.000Z"}).as_object().unwrap().clone()),
            // p5: coordinator with working subworker -> busy
            sess("p5", "coord-busy", json!({"coordinatorRole": "coordinator"}).as_object().unwrap().clone()),
            sess("p5", "sub-work", json!({"isSubworker": true, "leadProjectId": "p5", "leadSessionId": "coord-busy", "activity": "working"}).as_object().unwrap().clone()),
            // p6: coordinator whose inactive thread lives in p7
            sess("p6", "coord-ok", json!({"coordinatorRole": "coordinator"}).as_object().unwrap().clone()),
            sess("p7", "thread-idle", json!({"coordinatorProjectId": "p6", "coordinatorSessionId": "coord-ok"}).as_object().unwrap().clone()),
            // p8: coordinator with active remote thread -> busy
            sess("p8", "coord-rem", json!({
                "coordinatorRole": "coordinator",
                "coordinatorRemoteThreads": [{"machineId": "rem1", "threadState": "working", "backgroundWork": false}]
            }).as_object().unwrap().clone()),
            // p9: 2-node lead/subworker cycle with neither busy
            sess("p9", "cyc-a", json!({"isLead": true, "isSubworker": true, "leadProjectId": "p9", "leadSessionId": "cyc-b"}).as_object().unwrap().clone()),
            sess("p9", "cyc-b", json!({"isLead": true, "isSubworker": true, "leadProjectId": "p9", "leadSessionId": "cyc-a"}).as_object().unwrap().clone()),
        ];
        // Also test a lastSeen-only remote machine returns None.
        let snapshot = json!({
            "revision": 1, "generatedAt": "2026-12-27T02:00:00.000Z",
            "projects": projects, "groups": [], "sessions": sessions.drain(..).collect::<Vec<_>>(),
        });
        let raw_snap: ghostex_gx_protocol::PresentationSnapshot =
            serde_json::from_value(snapshot.clone()).unwrap();
        let remote = MachineId::Remote("rem-offline".into());
        core.seed_last_seen_presentation(&remote, raw_snap);
        assert!(MachineBulkSummary::build(&core, &remote).is_none());

        let frame = json!({
            "type": "presentationSnapshot",
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "serverId": "Sloc",
            "revision": 1,
            "snapshot": snapshot,
        })
        .to_string();
        core.handle_raw_frame(MachineId::Local, &frame, 1_766_800_000_000)
            .expect("live frame");

        let mut summary =
            MachineBulkSummary::build(&core, &MachineId::Local).expect("live summary");
        for i in 1..=9 {
            let pid = format!("p{i}");
            let gid = ProjectKey {
                machine: MachineId::Local,
                project_id: pid.clone(),
            }
            .to_sidebar_group_id();
            let exp_sleep = !plan_bulk_request(
                &core,
                &json!({"type": "sleepInactiveProjectSessions", "groupId": gid}),
            )
            .unwrap()
            .messages
            .is_empty();
            let exp_close = !plan_bulk_request(
                &core,
                &json!({"type": "closeInactiveProjectSessions", "groupId": gid}),
            )
            .unwrap()
            .messages
            .is_empty();
            assert_eq!(
                summary.has_sleep_inactive(&pid),
                exp_sleep,
                "sleep mismatch on {pid}"
            );
            assert_eq!(
                summary.has_close_inactive(&pid),
                exp_close,
                "close mismatch on {pid}"
            );
        }
        assert_eq!(
            summary.take_coordinators_with_inactive(),
            coordinators_with_inactive_threads(&core, &MachineId::Local),
        );
    }
}
