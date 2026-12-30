//! Close: the one action whose optimistic update takes a row AWAY.
//!
//! CDXC:Sessions 2026-09-20 DECISION:
//! User (through the port's coordinator): a row the user cannot get back by retrying is the
//! failure the user would report as data loss even when nothing was lost, so the two choices must
//! be made deliberately rather than inherited. This port RESTORES the row when the daemon does not
//! confirm the close, which the TypeScript does not.
//!
//! What the TypeScript does: it removes the row, calls `/api/transitionSession`, and swallows
//! every failure with `.catch(() => undefined)`. The removal is also written into
//! `localFirstHiddenPresentationSessionKeys`, which nothing clears for the life of the page, and
//! its `rpc` is a bare `fetch` with no timeout and no abort. So a daemon that accepts the
//! connection and never answers leaves the row gone until the app is restarted, while the session
//! is still alive and still listed by the daemon. Retrying cannot help, because there is no row
//! left to retry on.
//!
//! Why the restore is the right difference rather than parity: the session is not gone, only the
//! client forgot it, so showing it again shows the truth. The cost is a row that flickers away and
//! comes back, which reads as "that did not work, try again" and is recoverable. The cost of
//! matching is a row that is silently missing, which is not. The boundary is exactly the one the
//! TypeScript's `.catch` draws, so nothing else moves: an answer that arrives keeps the removal,
//! and only what that `catch` would have swallowed (transport, HTTP status, a bad envelope, and
//! now also a timeout this client has and that one does not) brings the row back.
//!
//! Ported from `transitionSession` (`gxserver-runtime/sessions-and-focus.ts`) and
//! `removePresentationSession` / `hideLocalPresentationSession`
//! (`gxserver-runtime/presentation-stream.ts`), deleted with QuickJS on 2026-09-25.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/sidebar_lifecycle.rs.

use std::collections::{HashMap, HashSet};

use ghostex_gx_protocol::{LifecycleState, PresentationSession, SessionActivity};
use serde_json::{json, Value};

use crate::core::Core;
use crate::keys::{MachineId, SessionKey};
use crate::selectors::QUICK_AUTOMATIONS_PROJECT_ID;

use super::lifecycle::replacement_focus_excluding;
use super::resolve::text_field;

/// What the host must call, and the row that takes the focus when the closing row holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseRequest {
    pub session: SessionKey,
    /// Descendant sessions that cascade-close atomically with `session` (coordinator threads,
    /// sub-coordinators' threads, subworkers under a closing coordinator tree, and safe finished
    /// subworkers of a standalone worker) and are hidden optimistically in the same frame.
    pub cascade_sessions: Vec<SessionKey>,
    pub rpc_path: &'static str,
    pub rpc_params: Value,
    pub replacement_focus: Option<SessionKey>,
}

impl CloseRequest {
    pub fn to_json(&self) -> Value {
        json!({
            "rpc": { "path": self.rpc_path, "params": self.rpc_params },
            "replacementFocus": self
                .replacement_focus
                .as_ref()
                .map(SessionKey::to_sidebar_session_id),
        })
    }
}

/// What the daemon said about a close.
///
/// `NeverAnswered` is its own case and not a kind of failure, because it is the one the two
/// clients answer differently: this one is bounded by its own timeout and takes the removal back,
/// the TypeScript's `fetch` has no timeout at all and the row stays gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAnswer {
    /// A success envelope came back. Whatever it says about the provider, the daemon handled the
    /// request, and its own removal delta follows.
    Accepted,
    /// Transport, HTTP status, or an envelope that is not a success: everything the TypeScript's
    /// `.catch(() => undefined)` swallows.
    Failed,
    /// The call never returned. In this client that is the timeout firing.
    NeverAnswered,
}

impl CloseAnswer {
    pub fn read(result: Result<&Value, &str>) -> Self {
        match result {
            Ok(_) => Self::Accepted,
            Err(_) => Self::Failed,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Failed => "failed",
            Self::NeverAnswered => "neverAnswered",
        }
    }
}

/// What the host does, in the order it does it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloseFollowUp {
    /// Take the row off the list now (`Intent::HideSession`).
    Hide {
        session: SessionKey,
    },
    /// Put it back (`Intent::UnhideSession`): the daemon never confirmed the close.
    Unhide {
        session: SessionKey,
    },
    Focus {
        session: SessionKey,
    },
}

impl CloseFollowUp {
    pub fn to_json(&self) -> Value {
        let (follow, session) = match self {
            Self::Hide { session } => ("hide", session),
            Self::Unhide { session } => ("unhide", session),
            Self::Focus { session } => ("focus", session),
        };
        json!({ "follow": follow, "session": session.to_sidebar_session_id() })
    }
}

/// Where a close came from, as gxserver's one line per close names it (server/src/session_close_log.rs,
/// CDXC:Sessions 2026-11-02 DECISION there): `desktop.<door>` or `web.<door>`, the door being the
/// payload's own `closeSource` (`sidebarRowButton`, `tabShortcut`, …) or `default`.
pub fn close_source(message: &Value, default: &str) -> String {
    let client = if cfg!(target_arch = "wasm32") {
        "web"
    } else {
        "desktop"
    };
    format!(
        "{client}.{}",
        text_field(message, "closeSource").unwrap_or(default)
    )
}

/// The `closeSession` payload, or `None` when this file does not own it.
///
/// Refused, each one a subsystem rather than a branch: a browser row closes an app tab through the
/// browser bridge; a REMOTE row is `remote.rs`'s, where a close is `/api/killSession` down that
/// machine's tunnel with no hide and no replacement focus; the Quick Automations row is not a
/// close at all but a teardown of four pieces of the old runtime's own state (its overview flag,
/// its visible set, its focus and its active project), none of which the store holds; and
/// `closeSessions` is the bulk payload.
pub fn plan_close_request(core: &Core, message: &Value) -> Option<CloseRequest> {
    if text_field(message, "type")? != "closeSession" {
        return None;
    }
    let sidebar_session_id = text_field(message, "sessionId")?;
    if sidebar_session_id.starts_with("gpui-browser:") {
        return None;
    }
    let session = SessionKey::parse_sidebar_session_id(sidebar_session_id)?;
    if !session.machine.is_local() || session.project_id == QUICK_AUTOMATIONS_PROJECT_ID {
        return None;
    }
    let cascade_sessions = cascade_close_sessions(core, &session);
    let focused = core.focus().focused_session.clone();
    Some(CloseRequest {
        rpc_path: "/api/transitionSession",
        rpc_params: json!({
            "action": "close",
            "closeSource": close_source(message, "sidebar"),
            "projectId": session.project_id,
            "reason": "gpui-sidebar",
            "sessionId": session.session_id,
        }),
        // Resolved before the row goes, skipping cascade-closing descendants so focus never jumps
        // onto a worker that is closing with its coordinator.
        replacement_focus: replacement_focus_excluding(
            core,
            &session,
            focused.as_ref(),
            &cascade_sessions,
        ),
        cascade_sessions,
        session,
    })
}

/// Every descendant session that will close atomically with `root` on gxserver and should be
/// optimistically hidden in the same frame so children never flash out as top-level sidebar rows.
///
/// Covers:
/// - Coordinator threads (transitively across nested sub-coordinators), excluding `Stopped` rows
///   and awake Claude cloud rows that stay asleep on Close.
/// - Open local subworkers under any session in a closing coordinator tree.
/// - Connected remote threads/subworkers listed in `coordinator_remote_threads` of a closing
///   coordinator whose machine is currently live in `core`.
/// - Finished, quiet, unpinned local subworkers of a standalone session closing without an open
///   coordinator above it (any child gxserver keeps open for unmerged work is returned in
///   `keptOpenSessions` and immediately unhidden).
pub fn cascade_close_sessions(core: &Core, root: &SessionKey) -> Vec<SessionKey> {
    let Some(root_row) = core.presentation().session(root) else {
        return Vec::new();
    };
    if root_row.lifecycle_state == LifecycleState::Stopped {
        return Vec::new();
    }
    let Some(loaded) = core.presentation().loaded(&root.machine) else {
        return Vec::new();
    };

    let mut cascade: Vec<SessionKey> = Vec::new();
    let mut seen: HashSet<SessionKey> = HashSet::new();
    seen.insert(root.clone());

    let can_cascade_hide = |key: &SessionKey, row: &PresentationSession| -> bool {
        row.lifecycle_state != LifecycleState::Stopped
            && !crate::claude_cloud::close_keeps_claude_cloud_row(core, key)
    };

    if root_row.coordinator_role.as_deref() == Some("coordinator") {
        // BFS across coordinator -> open threads -> nested sub-coordinators -> local subworkers,
        // and any connected remote threads/subworkers listed on every node in the closing tree.
        let mut closing_tree: Vec<(SessionKey, PresentationSession)> =
            vec![(root.clone(), root_row.into_owned())];
        let mut cursor = 0;
        while let Some((parent_key, parent_row)) = closing_tree.get(cursor).cloned() {
            cursor += 1;
            if parent_row.coordinator_role.as_deref() == Some("coordinator") {
                for row in loaded.server_sessions() {
                    if !super::bulk::is_thread_of(row, &parent_key) {
                        continue;
                    }
                    let child_key = SessionKey {
                        machine: root.machine.clone(),
                        project_id: row.project_id.clone(),
                        session_id: row.session_id.clone(),
                    };
                    if seen.contains(&child_key) || !can_cascade_hide(&child_key, row) {
                        continue;
                    }
                    seen.insert(child_key.clone());
                    cascade.push(child_key.clone());
                    closing_tree.push((child_key, row.clone()));
                }
            }
            // Open local subworkers of any session inside this closing coordinator tree.
            for row in loaded.server_sessions() {
                if !row.is_subworker
                    || row.lead_project_id.as_deref() != Some(parent_key.project_id.as_str())
                    || row.lead_session_id.as_deref() != Some(parent_key.session_id.as_str())
                {
                    continue;
                }
                let sw_key = SessionKey {
                    machine: root.machine.clone(),
                    project_id: row.project_id.clone(),
                    session_id: row.session_id.clone(),
                };
                if seen.contains(&sw_key) || !can_cascade_hide(&sw_key, row) {
                    continue;
                }
                seen.insert(sw_key.clone());
                cascade.push(sw_key.clone());
                closing_tree.push((sw_key, row.clone()));
            }
            // Connected remote threads/subworkers listed on this closing node.
            if let Some(remote_threads) = parent_row.coordinator_remote_threads.as_ref() {
                // The ones it only stands in for stay open, as `is_thread_of` says of those here.
                for remote in remote_threads.iter().filter(|r| !r.coordinator_stands_in) {
                    let Some(remote_machine) = core
                        .presentation()
                        .machine_for_server_session(
                            &remote.server_id,
                            &remote.project_id,
                            &remote.session_id,
                        )
                        .filter(|machine| {
                            *machine != root.machine
                                && core.presentation().loaded_live(machine).is_some()
                        })
                    else {
                        continue;
                    };
                    let remote_key = SessionKey {
                        machine: remote_machine,
                        project_id: remote.project_id.clone(),
                        session_id: remote.session_id.clone(),
                    };
                    if seen.contains(&remote_key) {
                        continue;
                    }
                    if let Some(remote_row) = core.presentation().session(&remote_key) {
                        if can_cascade_hide(&remote_key, &remote_row) {
                            seen.insert(remote_key.clone());
                            cascade.push(remote_key);
                        }
                    }
                }
            }
        }
        return cascade;
    }

    // Standalone session (not a coordinator and not under an open coordinator): hide finished,
    // quiet local subworkers that gxserver closes immediately alongside it. Working, waiting, or
    // user-kept subworkers stay visible; any finished one kept open for unmerged git changes is
    // unhidden immediately from `keptOpenSessions`.
    let under_open_coordinator = root_row
        .coordinator_project_id
        .as_deref()
        .zip(root_row.coordinator_session_id.as_deref())
        // gxserver goes by the worker's own coordinator, which is closed when another stands in.
        .filter(|_| !root_row.coordinator_stands_in)
        .is_some_and(|(cp, cs)| {
            let coord_key = SessionKey {
                machine: root.machine.clone(),
                project_id: cp.to_string(),
                session_id: cs.to_string(),
            };
            coord_key != *root
                && core
                    .presentation()
                    .session(&coord_key)
                    .is_some_and(|coord| coord.lifecycle_state != LifecycleState::Stopped)
        });
    if under_open_coordinator {
        return cascade;
    }

    for row in loaded.server_sessions() {
        if !row.is_subworker
            || row.lead_project_id.as_deref() != Some(root.project_id.as_str())
            || row.lead_session_id.as_deref() != Some(root.session_id.as_str())
        {
            continue;
        }
        let sw_key = SessionKey {
            machine: root.machine.clone(),
            project_id: row.project_id.clone(),
            session_id: row.session_id.clone(),
        };
        if seen.contains(&sw_key) || !can_cascade_hide(&sw_key, row) {
            continue;
        }
        let quiet_finished = matches!(
            row.coordinator_thread_state.as_deref(),
            Some("finished" | "sleeping")
        ) && row.activity != SessionActivity::Working
            && !row.is_pinned
            && !row.is_favorite
            && !row.is_parked
            && !row.has_question()
            && !row.awaiting_approval
            && row.background_work_detected_at.is_none()
            && row.blocked_since.is_none()
            && !row.has_composer_draft
            && row.queued_prompt_count.unwrap_or(0) == 0;
        if quiet_finished {
            seen.insert(sw_key.clone());
            cascade.push(sw_key);
        }
    }

    cascade
}

/// Parses `closedSessions` returned by newer gxserver close endpoints. Returns `None` when the
/// field is absent (e.g., an older remote daemon that does not report closed sessions so callers
/// know to schedule a bounded safety unhide for any optimistically hidden same-machine children).
pub fn closed_sessions_from_response(
    machine: &MachineId,
    response: &Value,
) -> Option<Vec<SessionKey>> {
    let items = response
        .get("closedSessions")
        .or_else(|| response.pointer("/result/closedSessions"))
        .and_then(Value::as_array)?;
    Some(
        items
            .iter()
            .filter_map(|item| {
                let project_id = item.get("projectId")?.as_str()?.trim();
                let session_id = item.get("sessionId")?.as_str()?.trim();
                if project_id.is_empty() || session_id.is_empty() {
                    return None;
                }
                Some(SessionKey {
                    machine: machine.clone(),
                    project_id: project_id.to_string(),
                    session_id: session_id.to_string(),
                })
            })
            .collect(),
    )
}

/// Parses `keptOpenSessions` returned by gxserver's close endpoints so the client can immediately
/// unhide any optimistically hidden child that gxserver intentionally kept open.
pub fn kept_open_sessions_from_response(machine: &MachineId, response: &Value) -> Vec<SessionKey> {
    let items = response
        .get("keptOpenSessions")
        .or_else(|| response.pointer("/result/keptOpenSessions"))
        .and_then(Value::as_array);
    let Some(items) = items else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let project_id = item.get("projectId")?.as_str()?.trim();
            let session_id = item.get("sessionId")?.as_str()?.trim();
            if project_id.is_empty() || session_id.is_empty() {
                return None;
            }
            Some(SessionKey {
                machine: machine.clone(),
                project_id: project_id.to_string(),
                session_id: session_id.to_string(),
            })
        })
        .collect()
}

/// Parses `failedSessions` returned by gxserver's close endpoints so callers can unhide failed
/// rows and report the error rather than treating partial failures as silent successes.
pub fn failed_sessions_from_response(
    machine: &MachineId,
    response: &Value,
) -> Vec<(SessionKey, String)> {
    let items = response
        .get("failedSessions")
        .or_else(|| response.pointer("/result/failedSessions"))
        .and_then(Value::as_array);
    let Some(items) = items else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let project_id = item.get("projectId")?.as_str()?.trim();
            let session_id = item.get("sessionId")?.as_str()?.trim();
            if project_id.is_empty() || session_id.is_empty() {
                return None;
            }
            let error = item
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            Some((
                SessionKey {
                    machine: machine.clone(),
                    project_id: project_id.to_string(),
                    session_id: session_id.to_string(),
                },
                error,
            ))
        })
        .collect()
}

/// Orders a slice of sessions bottom-up (children BEFORE their parent coordinator, lead, or
/// subworker opener) so even a sequential fallback against an older gxserver never orphans a child
/// into the top-level sidebar.
pub fn sort_sessions_children_first(core: &Core, sessions: &[SessionKey]) -> Vec<SessionKey> {
    if sessions.len() <= 1 {
        return sessions.to_vec();
    }
    let set: HashSet<SessionKey> = sessions.iter().cloned().collect();
    let mut children_of: HashMap<SessionKey, Vec<SessionKey>> = HashMap::new();
    let mut has_parent: HashSet<SessionKey> = HashSet::new();
    for key in sessions {
        let Some(row) = core.presentation().session(key) else {
            continue;
        };
        let parent = row
            .coordinator_project_id
            .as_deref()
            .zip(row.coordinator_session_id.as_deref())
            .or_else(|| {
                row.lead_project_id
                    .as_deref()
                    .zip(row.lead_session_id.as_deref())
            })
            .map(|(pid, sid)| SessionKey {
                machine: key.machine.clone(),
                project_id: pid.to_string(),
                session_id: sid.to_string(),
            })
            .filter(|parent| parent != key && set.contains(parent));
        if let Some(parent) = parent {
            children_of.entry(parent).or_default().push(key.clone());
            has_parent.insert(key.clone());
        }
    }
    fn visit(
        key: &SessionKey,
        children_of: &HashMap<SessionKey, Vec<SessionKey>>,
        visiting: &mut HashSet<SessionKey>,
        visited: &mut HashSet<SessionKey>,
        out: &mut Vec<SessionKey>,
    ) {
        if visited.contains(key) || !visiting.insert(key.clone()) {
            return;
        }
        if let Some(children) = children_of.get(key) {
            for child in children {
                visit(child, children_of, visiting, visited, out);
            }
        }
        visiting.remove(key);
        visited.insert(key.clone());
        out.push(key.clone());
    }
    let mut ordered = Vec::with_capacity(sessions.len());
    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    for key in sessions {
        if !has_parent.contains(key) {
            visit(key, &children_of, &mut visiting, &mut visited, &mut ordered);
        }
    }
    for key in sessions {
        visit(key, &children_of, &mut visiting, &mut visited, &mut ordered);
    }
    ordered
}

/// The Sleep a `closeSession` becomes for an awake Claude cloud row, or `None` for every other
/// row. Planned as the row's own Sleep rather than a close that gxserver turns into one, because
/// a close hides the row until the daemon reports it stopped, and this one never stops.
/// CDXC:ClaudeCloud 2026-10-23: "Keep it listed, asleep" (the DECISION is in
/// server/src/claude_cloud/record.rs `close_keeps_session_asleep`).
pub fn close_as_claude_cloud_sleep(core: &Core, message: &Value) -> Option<Value> {
    if text_field(message, "type")? != "closeSession" {
        return None;
    }
    let sidebar_session_id = text_field(message, "sessionId")?;
    let session = SessionKey::parse_sidebar_session_id(sidebar_session_id)?;
    (session.machine.is_local()
        && crate::claude_cloud::close_keeps_claude_cloud_row(core, &session))
    .then(|| {
        json!({
            "type": "setSessionSleeping",
            "sessionId": sidebar_session_id,
            "sleeping": true,
        })
    })
}

/// What happens the moment the user clicks, before anything is called. Hides the parent and every
/// cascade-closing child atomically so nested workers never pop out as top-level sidebar rows.
pub fn close_optimistic_follow_ups(request: &CloseRequest) -> Vec<CloseFollowUp> {
    let mut follow_ups = Vec::with_capacity(2 + request.cascade_sessions.len());
    for child in &request.cascade_sessions {
        follow_ups.push(CloseFollowUp::Hide {
            session: child.clone(),
        });
    }
    follow_ups.push(CloseFollowUp::Hide {
        session: request.session.clone(),
    });
    if let Some(replacement) = &request.replacement_focus {
        follow_ups.push(CloseFollowUp::Focus {
            session: replacement.clone(),
        });
    }
    follow_ups
}

/// What happens when the answer arrives, or does not. An empty list is the ordinary case: the
/// daemon took the close and its own removal delta retires the hide.
pub fn apply_close_answer(request: &CloseRequest, answer: CloseAnswer) -> Vec<CloseFollowUp> {
    match answer {
        CloseAnswer::Accepted => Vec::new(),
        CloseAnswer::Failed | CloseAnswer::NeverAnswered => {
            let mut follow_ups = Vec::with_capacity(1 + request.cascade_sessions.len());
            follow_ups.push(CloseFollowUp::Unhide {
                session: request.session.clone(),
            });
            for child in &request.cascade_sessions {
                follow_ups.push(CloseFollowUp::Unhide {
                    session: child.clone(),
                });
            }
            follow_ups
        }
    }
}

/// Whether this payload is one this file answers.
pub fn owns_close_message(message: &Value) -> bool {
    text_field(message, "type") == Some("closeSession")
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::core::{Core, Event, Intent};
    use crate::sidebar_view::SidebarViewModel;
    use crate::unified_sidebar::{
        build_unified_sidebar, UnifiedFilter, UnifiedMachineInput, UnifiedSettings,
    };

    fn session(session_id: &str, extra: Value) -> Value {
        let mut row = json!({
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
            "createdAt": "2026-12-30T01:00:00.000Z",
            "updatedAt": "2026-12-30T01:00:00.000Z",
        });
        for (key, value) in extra.as_object().expect("object") {
            row[key] = value.clone();
        }
        row
    }

    fn snapshot(server_id: &str, sessions: Vec<Value>) -> Value {
        let ids: Vec<Value> = sessions.iter().map(|s| s["sessionId"].clone()).collect();
        json!({
            "type": "presentationSnapshot",
            "protocolVersion": crate::protocol::GXSERVER_PROTOCOL_VERSION,
            "serverId": server_id,
            "revision": 1,
            "snapshot": {
                "revision": 1,
                "generatedAt": "2026-12-30T01:00:00.000Z",
                "projects": [{
                    "projectId": "P1",
                    "title": "P1",
                    "path": "/tmp/P1",
                    "pathState": "available",
                    "groupIds": ["P1:active"],
                    "sortKey": "1:P1",
                    "createdAt": "2026-12-30T01:00:00.000Z",
                    "updatedAt": "2026-12-30T01:00:00.000Z",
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
        })
    }

    fn seed(sessions: Vec<Value>) -> Core {
        let mut core = Core::new();
        core.handle_raw_frame(
            MachineId::Local,
            &snapshot("local", sessions).to_string(),
            0,
        )
        .expect("snapshot parses");
        core
    }

    fn top_level_ids(core: &Core) -> Vec<String> {
        let inputs = crate::SidebarInputs::default();
        let sidebar = SidebarViewModel::build_from_scratch(core, &inputs, 10_000);
        let view = build_unified_sidebar(
            &[UnifiedMachineInput {
                machine: MachineId::Local,
                label: "Local".to_string(),
                view: &sidebar,
                spaces: None,
            }],
            UnifiedSettings::default(),
            &UnifiedFilter::default(),
            10_000,
        );
        view.drafts
            .iter()
            .chain(&view.pinned)
            .chain(&view.active)
            .chain(&view.working)
            .chain(&view.snoozed)
            .chain(&view.parked)
            .filter_map(|row| row.session.row.key.as_ref().map(|k| k.session_id.clone()))
            .collect()
    }

    #[test]
    fn closing_coordinator_hides_nested_threads_sub_coordinator_and_subworkers_atomically() {
        let mut core = seed(vec![
            session("coord", json!({ "coordinatorRole": "coordinator" })),
            session(
                "worker-1",
                json!({
                    "coordinatorRole": "thread",
                    "coordinatorProjectId": "P1",
                    "coordinatorSessionId": "coord",
                    "coordinatorThreadState": "working",
                    "isLead": true,
                }),
            ),
            session(
                "subworker-1",
                json!({
                    "isSubworker": true,
                    "leadProjectId": "P1",
                    "leadSessionId": "worker-1",
                    "coordinatorThreadState": "working",
                    "startedByCoordinator": true,
                }),
            ),
            session(
                "subcoord",
                json!({
                    "coordinatorRole": "coordinator",
                    "coordinatorProjectId": "P1",
                    "coordinatorSessionId": "coord",
                    "coordinatorThreadState": "finished",
                }),
            ),
            session(
                "grandchild",
                json!({
                    "coordinatorRole": "thread",
                    "coordinatorProjectId": "P1",
                    "coordinatorSessionId": "subcoord",
                    "coordinatorThreadState": "done",
                }),
            ),
            session("unrelated", json!({})),
        ]);
        let coord = SessionKey::local("P1", "coord");
        let req = plan_close_request(
            &core,
            &json!({ "type": "closeSession", "sessionId": coord.to_sidebar_session_id() }),
        )
        .expect("close request");
        let cascade_ids: Vec<&str> = req
            .cascade_sessions
            .iter()
            .map(|k| k.session_id.as_str())
            .collect();
        assert!(cascade_ids.contains(&"worker-1"));
        assert!(cascade_ids.contains(&"subcoord"));
        assert!(cascade_ids.contains(&"grandchild"));
        assert!(cascade_ids.contains(&"subworker-1"));
        assert!(!cascade_ids.contains(&"unrelated"));

        for follow in close_optimistic_follow_ups(&req) {
            if let CloseFollowUp::Hide { session } = follow {
                core.handle(Event::Intent(Intent::HideSession { session }), 1_000);
            }
        }
        // None of the nested children pop out as top-level cards!
        assert_eq!(top_level_ids(&core), vec!["unrelated".to_string()]);

        // Failure restores both parent and every cascade-hidden child cleanly.
        for follow in apply_close_answer(&req, CloseAnswer::Failed) {
            if let CloseFollowUp::Unhide { session } = follow {
                core.handle(Event::Intent(Intent::UnhideSession { session }), 2_000);
            }
        }
        let restored = top_level_ids(&core);
        assert!(restored.contains(&"coord".to_string()));
        assert!(restored.contains(&"unrelated".to_string()));
        assert!(!restored.contains(&"worker-1".to_string()));
        assert!(!restored.contains(&"grandchild".to_string()));
    }

    /// `worker` belongs to a closed coordinator; `coord` only stands in for that one.
    fn stand_in(extra: Value) -> Value {
        let mut row = json!({
            "coordinatorRole": "thread",
            "coordinatorProjectId": "P1",
            "coordinatorSessionId": "coord",
            "coordinatorStandsIn": true,
            "coordinatorThreadState": "finished",
        });
        for (key, value) in extra.as_object().expect("object") {
            row[key] = value.clone();
        }
        session("worker", row)
    }

    #[test]
    fn closing_a_coordinator_leaves_the_workers_it_only_stands_in_for() {
        let core = seed(vec![
            session("coord", json!({ "coordinatorRole": "coordinator" })),
            session(
                "own",
                json!({
                    "coordinatorRole": "thread",
                    "coordinatorProjectId": "P1",
                    "coordinatorSessionId": "coord",
                }),
            ),
            stand_in(json!({ "isLead": true })),
            session(
                "subworker",
                json!({ "isSubworker": true, "leadProjectId": "P1", "leadSessionId": "worker" }),
            ),
        ]);
        assert_eq!(
            cascade_close_sessions(&core, &SessionKey::local("P1", "coord")),
            vec![SessionKey::local("P1", "own")]
        );
    }

    #[test]
    fn a_worker_under_a_stand_in_closes_like_one_that_stands_alone() {
        let mut core = seed(vec![
            session("coord", json!({ "coordinatorRole": "coordinator" })),
            stand_in(json!({ "isLead": true })),
            session(
                "subworker",
                json!({
                    "isSubworker": true,
                    "leadProjectId": "P1",
                    "leadSessionId": "worker",
                    "coordinatorThreadState": "finished",
                }),
            ),
        ]);
        let worker = SessionKey::local("P1", "worker");
        assert_eq!(
            cascade_close_sessions(&core, &worker),
            vec![SessionKey::local("P1", "subworker")]
        );
        // Its subworker is not shown under the coordinator that only stood in.
        core.handle(
            Event::Intent(Intent::HideSession { session: worker }),
            1_000,
        );
        assert_eq!(
            top_level_ids(&core),
            vec!["coord".to_string(), "subworker".to_string()]
        );
    }

    #[test]
    fn closing_a_coordinator_leaves_the_marked_workers_on_other_computers() {
        let mut core = seed(vec![session(
            "coord",
            json!({
                "coordinatorRole": "coordinator",
                "coordinatorRemoteThreads": [
                    { "serverId": "S2", "projectId": "P1", "sessionId": "own-away" },
                    { "serverId": "S2", "projectId": "P1", "sessionId": "left-away",
                      "coordinatorStandsIn": true },
                ],
            }),
        )]);
        let away = MachineId::Remote("rem1".into());
        let snapshot = snapshot(
            "S2",
            vec![
                session("own-away", json!({})),
                session("left-away", json!({})),
            ],
        );
        core.handle_raw_frame(away.clone(), &snapshot.to_string(), 0)
            .expect("snapshot parses");
        assert_eq!(
            cascade_close_sessions(&core, &SessionKey::local("P1", "coord")),
            vec![SessionKey {
                machine: away,
                project_id: "P1".into(),
                session_id: "own-away".into(),
            }]
        );
    }

    /// Every row of the list, nested ones too, with the coordinator or opener it is under.
    fn listed(
        model: &mut SidebarViewModel,
        core: &Core,
        changes: &crate::ChangeSummary,
        now_ms: u64,
    ) -> Vec<(String, String)> {
        model.update(core, &crate::SidebarInputs::default(), changes, now_ms);
        let mut rows: Vec<(String, String)> = (model.view().groups.iter())
            .flat_map(|group| &group.core.sessions)
            .filter_map(|session| {
                let parent = (session.row.coordinator_parent.as_ref())
                    .map_or(String::new(), |parent| parent.session_id.clone());
                Some((session.row.key.as_ref()?.session_id.clone(), parent))
            })
            .collect();
        rows.sort();
        rows
    }

    fn pairs(rows: &[(&str, &str)]) -> Vec<(String, String)> {
        rows.iter()
            .map(|(row, parent)| (row.to_string(), parent.to_string()))
            .collect()
    }

    fn delta(revision: u64, upsert: Option<Value>, remove: Option<&str>) -> String {
        let mut delta = json!({ "projectId": "P1", "revision": revision });
        if let Some(session) = upsert {
            delta["type"] = json!("sessionUpdated");
            delta["session"] = session;
        }
        if let Some(session_id) = remove {
            delta["type"] = json!("sessionRemoved");
            delta["sessionId"] = json!(session_id);
        }
        json!({
            "type": "presentationDelta",
            "protocolVersion": crate::protocol::GXSERVER_PROTOCOL_VERSION,
            "serverId": "local",
            "revision": revision,
            "delta": delta,
        })
        .to_string()
    }

    #[test]
    fn a_worker_a_closing_coordinator_stood_in_for_waits_for_its_next_place() {
        let subworker = session(
            "subworker",
            json!({ "isSubworker": true, "leadProjectId": "P1", "leadSessionId": "worker" }),
        );
        let start = || {
            seed(vec![
                session("coord", json!({ "coordinatorRole": "coordinator" })),
                session("next", json!({ "coordinatorRole": "coordinator" })),
                stand_in(json!({ "isLead": true })),
                subworker.clone(),
            ])
        };
        let coord = SessionKey::local("P1", "coord");
        let worker = SessionKey::local("P1", "worker");
        let before = pairs(&[
            ("coord", ""),
            ("next", ""),
            ("subworker", "worker"),
            ("worker", "coord"),
        ]);

        let mut core = start();
        let mut model = SidebarViewModel::default();
        let all = crate::ChangeSummary::default();
        assert_eq!(listed(&mut model, &core, &all, 0), before);
        core.handle(
            Event::Intent(Intent::FocusSession {
                session: worker.clone(),
                visible: None,
            }),
            0,
        );
        let hide = Event::Intent(Intent::HideSession {
            session: coord.clone(),
        });
        let output = core.handle(hide.clone(), 1_000);
        assert_eq!(
            listed(&mut model, &core, &output.changes, 1_200),
            pairs(&[("next", "")])
        );
        // Only the list waits: the worker is still there and focused.
        assert!(core.presentation().session(&worker).is_some());
        assert_eq!(core.focus().focused_session.as_ref(), Some(&worker));

        // The removal comes first, its next place right after.
        let output = core
            .handle_raw_frame(MachineId::Local, &delta(2, None, Some("coord")), 1_100)
            .expect("delta parses");
        assert_eq!(
            listed(&mut model, &core, &output.changes, 1_200),
            pairs(&[("next", "")])
        );
        let moved = stand_in(json!({ "isLead": true, "coordinatorSessionId": "next" }));
        let output = core
            .handle_raw_frame(MachineId::Local, &delta(3, Some(moved), None), 1_100)
            .expect("delta parses");
        assert_eq!(
            listed(&mut model, &core, &output.changes, 1_200),
            pairs(&[("next", ""), ("subworker", "worker"), ("worker", "next")])
        );

        // A refused close brings everything back.
        let mut core = start();
        let mut model = SidebarViewModel::default();
        listed(&mut model, &core, &all, 0);
        let output = core.handle(hide, 1_000);
        listed(&mut model, &core, &output.changes, 1_200);
        let output = core.handle(
            Event::Intent(Intent::UnhideSession { session: coord }),
            2_000,
        );
        assert_eq!(listed(&mut model, &core, &output.changes, 1_200), before);
    }

    /// `worker`, in another project than the coordinator that stands in for its own one.
    fn stand_in_elsewhere() -> Core {
        let mut start = snapshot(
            "local",
            vec![
                session("coord", json!({ "coordinatorRole": "coordinator" })),
                session("other", json!({})),
            ],
        );
        let rows = &mut start["snapshot"];
        let mut project = rows["projects"][0].clone();
        project["projectId"] = json!("P2");
        project["title"] = json!("P2");
        project["groupIds"] = json!(["P2:active"]);
        rows["projects"].as_array_mut().unwrap().push(project);
        let mut group = rows["groups"][0].clone();
        group["projectId"] = json!("P2");
        group["groupId"] = json!("P2:active");
        group["sessionIds"] = json!(["worker", "subworker"]);
        rows["groups"].as_array_mut().unwrap().push(group);
        let subworker =
            json!({ "isSubworker": true, "leadProjectId": "P2", "leadSessionId": "worker" });
        for mut row in [
            stand_in(json!({ "isLead": true })),
            session("subworker", subworker),
        ] {
            row["projectId"] = json!("P2");
            row["groupId"] = json!("P2:active");
            rows["sessions"].as_array_mut().unwrap().push(row);
        }
        let mut core = Core::new();
        core.handle_raw_frame(MachineId::Local, &start.to_string(), 0)
            .expect("snapshot parses");
        core
    }

    #[test]
    fn a_worker_is_listed_when_only_the_project_of_its_stand_in_was_closed() {
        let mut core = stand_in_elsewhere();
        let mut model = SidebarViewModel::default();
        listed(&mut model, &core, &crate::ChangeSummary::default(), 0);
        let closed = json!({
            "type": "presentationDelta",
            "protocolVersion": crate::protocol::GXSERVER_PROTOCOL_VERSION,
            "serverId": "local",
            "revision": 2,
            "delta": { "type": "projectRemoved", "projectId": "P1", "revision": 2 },
        });
        let output = core
            .handle_raw_frame(MachineId::Local, &closed.to_string(), 1_000)
            .expect("delta parses");
        assert_eq!(
            listed(&mut model, &core, &output.changes, 1_000),
            pairs(&[("subworker", "worker"), ("worker", "coord")])
        );
    }

    #[test]
    fn a_worker_whose_next_place_never_comes_is_listed_again() {
        let mut core = stand_in_elsewhere();
        let mut model = SidebarViewModel::default();
        let none = crate::ChangeSummary::default();
        listed(&mut model, &core, &none, 0);
        let output = core
            .handle_raw_frame(MachineId::Local, &delta(2, None, Some("coord")), 1_000)
            .expect("delta parses");
        assert_eq!(
            listed(&mut model, &core, &output.changes, 1_000),
            pairs(&[("other", "")])
        );
        // The list draws itself again then, with nothing new from the server.
        let back_at = model.next_deadline_ms().expect("a time to draw again");
        assert!(back_at <= 4_000);
        assert_eq!(model.view().rows_wait_until_ms, Some(4_000));
        assert_eq!(
            listed(&mut model, &core, &none, 4_000),
            pairs(&[("other", ""), ("subworker", "worker"), ("worker", "coord")])
        );
    }

    #[test]
    fn closing_worker_under_open_coordinator_reparents_subworker_without_popout() {
        let mut core = seed(vec![
            session("coord", json!({ "coordinatorRole": "coordinator" })),
            session(
                "worker-1",
                json!({
                    "coordinatorRole": "thread",
                    "coordinatorProjectId": "P1",
                    "coordinatorSessionId": "coord",
                    "coordinatorThreadState": "finished",
                    "isLead": true,
                }),
            ),
            session(
                "subworker-1",
                json!({
                    "isSubworker": true,
                    "leadProjectId": "P1",
                    "leadSessionId": "worker-1",
                    "coordinatorThreadState": "working",
                    "startedByCoordinator": true,
                }),
            ),
        ]);
        let worker = SessionKey::local("P1", "worker-1");
        let req = plan_close_request(
            &core,
            &json!({ "type": "closeSession", "sessionId": worker.to_sidebar_session_id() }),
        )
        .expect("close request");
        assert!(
            req.cascade_sessions.is_empty(),
            "subworker under open coordinator moves up instead of closing"
        );
        core.handle(
            Event::Intent(Intent::HideSession { session: worker }),
            1_000,
        );
        // Subworker immediately nests under `coord`, never popping out as a top-level card!
        assert_eq!(top_level_ids(&core), vec!["coord".to_string()]);
    }

    #[test]
    fn closing_coordinator_skips_cascade_threads_for_replacement_focus() {
        let mut core = seed(vec![
            session("coord", json!({ "coordinatorRole": "coordinator" })),
            session(
                "worker-1",
                json!({
                    "coordinatorRole": "thread",
                    "coordinatorProjectId": "P1",
                    "coordinatorSessionId": "coord",
                    "coordinatorThreadState": "working",
                }),
            ),
            session("other", json!({})),
        ]);
        let coord = SessionKey::local("P1", "coord");
        core.handle(
            Event::Intent(Intent::FocusSession {
                session: coord.clone(),
                visible: None,
            }),
            0,
        );
        let req = plan_close_request(
            &core,
            &json!({ "type": "closeSession", "sessionId": coord.to_sidebar_session_id() }),
        )
        .expect("close request");
        assert_eq!(
            req.replacement_focus,
            Some(SessionKey::local("P1", "other"))
        );
    }

    #[test]
    fn sort_sessions_children_first_orders_lead_workers_before_lead() {
        let core = seed(vec![
            session("lead", json!({ "isLead": true })),
            session(
                "sublead",
                json!({ "isLead": true, "leadProjectId": "P1", "leadSessionId": "lead" }),
            ),
            session(
                "leaf",
                json!({ "leadProjectId": "P1", "leadSessionId": "sublead" }),
            ),
        ]);
        let ordered = sort_sessions_children_first(
            &core,
            &[
                SessionKey::local("P1", "lead"),
                SessionKey::local("P1", "sublead"),
                SessionKey::local("P1", "leaf"),
            ],
        );
        let ids: Vec<&str> = ordered.iter().map(|k| k.session_id.as_str()).collect();
        assert_eq!(ids, vec!["leaf", "sublead", "lead"]);
    }

    #[test]
    fn kept_open_sessions_parses_server_response() {
        let kept = kept_open_sessions_from_response(
            &MachineId::Local,
            &json!({
                "keptOpenSessions": [
                    { "projectId": "P1", "sessionId": "cloud-worker" }
                ]
            }),
        );
        assert_eq!(kept, vec![SessionKey::local("P1", "cloud-worker")]);
    }
}
