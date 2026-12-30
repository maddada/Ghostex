//! Atomic cascade-close for coordinators, sub-coordinators, subworkers, and batch closes.
//!
//! CDXC:Coordinators 2026-12-30 WHY:
//! Closing a coordinator (or a batch of parent + child sessions) previously broadcast the parent's
//! `sessionRemoved` delta BEFORE closing its threads one by one in separate SQLite transactions.
//! Clients saw the parent vanish first, every nested worker pop out as a top-level sidebar row,
//! and then vanish one by one. All closing sessions now commit in a single `presentation_write`
//! transaction and broadcast their deltas bottom-up (leaves first, parent last) before background
//! zmx teardowns run, while open subworkers of a closing worker under an open coordinator move up
//! to that coordinator in the same transaction.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::left_workers_refresh::ClosingCoordinator;
use super::*;
use crate::agents::subworker_links::{
    coordinator_above, move_subworker, read_subworker_link, read_subworkers_of,
    set_subworker_state, subworker_state, SubworkerLink,
};
use crate::coordinators::{SessionKey, ThreadState};
use crate::presentation::effective_lifecycle_state;
use crate::zmx::{
    prepare_and_write_lifecycle_kill_in_tx, LifecycleParams, PendingBackgroundKill, ProviderKill,
    ZmxEndpointError,
};

/// Why a session is part of an atomic close batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CloseOrigin {
    /// Explicitly named by the caller (the single close target or one item of `/api/closeSessions`).
    Explicit,
    /// A thread open under a closing coordinator (marked with `closedWithCoordinatorAt`).
    CoordinatorThread { coordinator: SessionKey },
    /// A subworker closed alongside a closing coordinator tree or its standalone opener.
    Subworker {
        opener: SessionKey,
        link: SubworkerLink,
        reason: &'static str,
    },
}

#[derive(Clone, Debug)]
struct PlannedCloseItem {
    key: SessionKey,
    origin: CloseOrigin,
    /// Whether an awake Claude cloud session should stay asleep instead of stopping.
    respect_claude_cloud_sleep: bool,
}

#[derive(Clone, Debug)]
struct PlannedReparent {
    link: SubworkerLink,
    new_opener: SessionKey,
}

pub(crate) struct AtomicClosePlan {
    /// Ordered bottom-up: deepest children/leaves FIRST, parents LAST.
    items: Vec<PlannedCloseItem>,
    /// Open subworkers whose worker is closing while its coordinator stays open.
    reparent_subworkers: Vec<PlannedReparent>,
    /// Closing coordinators (root and any nested sub-coordinators) that need successor updates
    /// and remote thread cleanup.
    closing_coordinators: Vec<SessionKey>,
    /// Open remote subworkers whose opener is inside a closing coordinator tree.
    closing_remote_subworkers: Vec<(String, String, String, SessionKey)>,
    /// Descendants intentionally kept open (e.g., working/unmerged subworkers of a standalone
    /// worker) so clients that optimistically hid them can unhide immediately without leaking IDs.
    kept_open: Vec<SessionKey>,
    /// Whether what is open under the roots closes with them, also on other computers.
    takes_along: bool,
}

pub(crate) struct AtomicCloseOutcome {
    /// The primary session's result when closing a single root.
    pub(crate) primary_session: Option<Value>,
    pub(crate) primary_kill: Option<ProviderKill>,
    pub(crate) primary_kept_asleep: bool,
    /// Number of cascaded coordinator threads closed (excludes explicit roots).
    pub(crate) closed_threads: usize,
    /// Every session transitioned to `stopped` (in post-order: children first, parents last).
    pub(crate) closed_sessions: Vec<SessionKey>,
    /// Sessions intentionally kept open (Claude cloud kept asleep or guarded subworkers).
    pub(crate) kept_open_sessions: Vec<SessionKey>,
    /// Sessions whose close attempt errored (explicit or cascaded), with the error message.
    pub(crate) failed_sessions: Vec<(SessionKey, String)>,
}

/// Closes every thread open under the session that was just closed, when that session is a
/// coordinator, Done ones included, the same close a session's own Close is (its conversation stays
/// resumable), and marks each one so restoring the coordinator restores the ones that were not
/// done. Its threads on other computers are closed by their own computers, in the background.
/// Answers how many it closed here.
///
/// CDXC:Coordinators 2026-12-05 DECISION: User (Q575): "close them too." Closing a coordinator closes every thread under it that is open in the sidebar, Done ones included, on this computer and on the other computers it started threads on, without losing their work; restoring the coordinator brings back only the threads that were not done when it was closed, on the same conversations, under it again, and the Done ones stay closed. This supersedes the 2026-11-02 DECISION, which left Done threads open: once their coordinator closed they stayed in the sidebar with nothing to sit under (120 of them after Mac PM closed on 2026-12-05). Done here, after any close of the coordinator's session, so the desktop, the phone and `ghostex kill` all close the threads with it; an agent that exits on its own closes nothing else.
/// SEE-ALSO: server/src/coordinators/close.rs (which threads, and the marks), server/src/previous_session_restore.rs (the restore that brings them back), server/src/server/previous_session_restore_http.rs (the wake of the ones on other computers), server/src/server/coordinator_runtime/ (the supervisor leaves marked threads alone), packages/gx-core/src/sidebar_actions/close_confirm.rs (the count the close asks with).
pub(crate) fn execute_atomic_close(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    endpoint_path: &str,
    params: &Map<String, Value>,
    roots: &[SessionKey],
    primary_root: Option<&SessionKey>,
    respect_root_claude_cloud_sleep: bool,
) -> Result<AtomicCloseOutcome, ZmxEndpointError> {
    // The removal of a chat the user deleted takes nothing along (session_delete_http.rs).
    let takes_along = params.get("closeSource").and_then(Value::as_str)
        != Some(super::session_delete_http::CLOSE_SOURCE);
    let plan = plan_atomic_close(
        db,
        repository,
        roots,
        respect_root_claude_cloud_sleep,
        takes_along,
    )?;
    // Until its workers are closed with it, a closing coordinator's workers go nowhere else.
    let projects: BTreeSet<&String> = plan.closing_coordinators.iter().map(|c| &c.0).collect();
    let mut closing: Vec<ClosingCoordinator> = projects
        .into_iter()
        .filter_map(|project_id| ClosingCoordinator::start(state, project_id))
        .collect();
    let outcome = commit_atomic_close(
        state,
        db,
        repository,
        endpoint_path,
        params,
        plan,
        primary_root,
        &mut closing,
    );
    finish_closing(state, repository, &mut closing);
    outcome
}

/// Sends the workers that stay open to where they are shown now.
fn finish_closing(
    state: &AppState,
    repository: &DomainRepository<'_>,
    closing: &mut Vec<ClosingCoordinator>,
) {
    for closing in closing.drain(..) {
        closing.finish(state, repository);
    }
}

fn commit_atomic_close(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    endpoint_path: &str,
    params: &Map<String, Value>,
    plan: AtomicClosePlan,
    primary_root: Option<&SessionKey>,
    closing: &mut Vec<ClosingCoordinator>,
) -> Result<AtomicCloseOutcome, ZmxEndpointError> {
    let close_actor = crate::session_chat_queue_undelivered::CloseActor::from_params(params);
    let server_id = state.metadata.server_id.clone();

    struct CommittedClose {
        key: SessionKey,
        origin: CloseOrigin,
        session: Value,
        kill: ProviderKill,
        kept_asleep: bool,
        stopped: bool,
    }

    let mut pending_kills: Vec<PendingBackgroundKill> = Vec::new();
    let mut committed: Vec<CommittedClose> = Vec::new();
    let mut kept_open: Vec<SessionKey> = plan.kept_open.clone();
    let mut failed_sessions: Vec<(SessionKey, String)> = Vec::new();
    let mut failed_explicit: Vec<SessionKey> = Vec::new();
    let mut first_explicit_error: Option<ZmxEndpointError> = None;
    let mut closed_coordinators: Vec<SessionKey> = Vec::new();
    let mut moved_subworkers: Vec<SessionKey> = Vec::new();
    let mut primary_error: Option<ZmxEndpointError> = None;

    let write_result = presentation_write(state, db, |events| {
        let tx_repo = DomainRepository::new(db, server_id.as_str());

        // 1. Reparent open subworkers of closing workers up to their open coordinator BEFORE
        //    the worker disappears, so they never flash to top-level.
        let mut reparent_targets: Vec<SessionKey> = Vec::new();
        for reparent in &plan.reparent_subworkers {
            if move_subworker(db, &reparent.link, &reparent.new_opener).is_ok() {
                let sw_key = reparent.link.key();
                if !reparent.link.is_remote() {
                    queue_session_change(events, &tx_repo, &sw_key.0, &sw_key.1)?;
                    moved_subworkers.push(sw_key);
                }
                if !reparent_targets.contains(&reparent.new_opener) {
                    reparent_targets.push(reparent.new_opener.clone());
                }
            }
        }
        for target in &reparent_targets {
            queue_session_change(events, &tx_repo, &target.0, &target.1)?;
        }

        // 2. Close every session in bottom-up post-order (leaves first, parents last).
        for item in &plan.items {
            let is_primary = primary_root == Some(&item.key);
            let existing = match tx_repo.get_session(&item.key.0, &item.key.1) {
                Ok(Some(session)) => session,
                Ok(None) => {
                    if is_primary {
                        primary_error = Some(
                            DomainStateError::not_found(format!(
                                "Session {}/{} does not exist.",
                                item.key.0, item.key.1
                            ))
                            .into(),
                        );
                        return Err(DomainStateError::not_found(format!(
                            "Session {}/{} does not exist.",
                            item.key.0, item.key.1
                        )));
                    }
                    continue;
                }
                Err(error) => {
                    if is_primary {
                        primary_error = Some(error.clone().into());
                        return Err(error);
                    }
                    continue;
                }
            };

            let kept_asleep = item.respect_claude_cloud_sleep
                && crate::claude_cloud::close_keeps_session_asleep(&existing);
            let target_lifecycle = if kept_asleep { "sleeping" } else { "stopped" };
            let lifecycle = LifecycleParams {
                project_id: item.key.0.clone(),
                session_id: item.key.1.clone(),
            };
            match prepare_and_write_lifecycle_kill_in_tx(&tx_repo, &lifecycle, target_lifecycle) {
                Ok((kill, session, pending)) => {
                    crate::accounts::quota_wait::clear_on_lifecycle_change(&tx_repo, &session);
                    crate::accounts::carry_on::clear_when_closed(&tx_repo, &session);
                    crate::accounts::asleep::note_sleep(&tx_repo, &session, false);
                    let stopped =
                        session.get("lifecycleState").and_then(Value::as_str) == Some("stopped");
                    if let CloseOrigin::CoordinatorThread { .. } = &item.origin {
                        if stopped {
                            let _ = crate::coordinators::mark_thread_closed_with_coordinator(
                                db, &item.key,
                            );
                        }
                    }
                    if let CloseOrigin::Subworker { link, .. } = &item.origin {
                        if stopped {
                            let _ = set_subworker_state(db, link, "closed", "");
                        }
                    }
                    if kept_asleep && !kept_open.contains(&item.key) {
                        kept_open.push(item.key.clone());
                    }
                    if stopped && plan.closing_coordinators.contains(&item.key) {
                        closed_coordinators.push(item.key.clone());
                    }
                    queue_session_change(events, &tx_repo, &item.key.0, &item.key.1)?;
                    if let Some(pending) = pending {
                        pending_kills.push(pending);
                    }
                    committed.push(CommittedClose {
                        key: item.key.clone(),
                        origin: item.origin.clone(),
                        session,
                        kill,
                        kept_asleep,
                        stopped,
                    });
                }
                Err(error) => {
                    if is_primary {
                        let domain_err = match &error {
                            ZmxEndpointError::Domain(err) => err.clone(),
                            ZmxEndpointError::DependencyUnavailable(message) => DomainStateError {
                                code: "dependencyUnavailable",
                                message: message.clone(),
                            },
                        };
                        primary_error = Some(error);
                        return Err(domain_err);
                    }
                    let message = match &error {
                        ZmxEndpointError::Domain(err) => err.message.clone(),
                        ZmxEndpointError::DependencyUnavailable(message) => message.clone(),
                    };
                    if matches!(item.origin, CloseOrigin::Explicit) {
                        if !failed_explicit.contains(&item.key) {
                            failed_explicit.push(item.key.clone());
                        }
                        if first_explicit_error.is_none() {
                            first_explicit_error = Some(error);
                        }
                    }
                    if !failed_sessions.iter().any(|(key, _)| key == &item.key) {
                        failed_sessions.push((item.key.clone(), message));
                    }
                }
            }
        }

        // 3. Hand a closed main coordinator's label to the oldest coordinator left in its project
        //    (coordinators/main_coordinator.rs), inside the same atomic write.
        let closing_keys: HashSet<&SessionKey> = committed
            .iter()
            .filter(|c| c.stopped)
            .map(|c| &c.key)
            .collect();
        let mut successor_queued: HashSet<SessionKey> = HashSet::new();
        for coord in &closed_coordinators {
            if let Some(successor) = crate::coordinators::successor_after_close(db, &tx_repo, coord)
            {
                if !closing_keys.contains(&successor) && successor_queued.insert(successor.clone())
                {
                    queue_session_change(events, &tx_repo, &successor.0, &successor.1)?;
                }
            }
        }

        Ok(())
    });

    if let Err(error) = write_result {
        // `pending_kills` drops here without spawning, releasing all teardown barriers cleanly.
        return Err(primary_error.unwrap_or(ZmxEndpointError::Domain(error)));
    }

    // Log failed explicit closes (for `/api/closeSessions`) so failures are always audited.
    for key in &failed_explicit {
        crate::session_close_log::log_session_close(
            &state.logger,
            state.metadata.server_id.as_str(),
            &key.0,
            &key.1,
            params,
            endpoint_path,
            "failed",
        );
    }

    // For a batch close (`/api/closeSessions`), if nothing committed and an explicit root errored,
    // return that error instead of a silent `200 OK` so clients show the failure and restore rows.
    if primary_root.is_none() && committed.is_empty() {
        if let Some(error) = first_explicit_error {
            return Err(error);
        }
    }

    // Spawn all background zmx teardowns and agentbox stops AFTER SQLite commit + broadcast.
    for entry in &committed {
        if entry.stopped {
            crate::agentbox::stop_session_box_in_background(repository, &entry.session);
        }
    }
    for pending in pending_kills {
        pending.spawn();
    }

    // Sync observers for moved subworkers and every committed session.
    for moved in &moved_subworkers {
        session_change_committed(state, repository, &moved.0, &moved.1);
    }

    // Log explicit roots first, then cascaded children (preserving close log ordering).
    let mut primary_session = None;
    let mut primary_kill = None;
    let mut primary_kept_asleep = false;
    let mut closed_threads = 0usize;
    let mut closed_sessions = Vec::new();
    let mut settled_senders_all: Vec<SessionKey> = Vec::new();
    let mut remote_notices_all = Vec::new();

    for entry in &committed {
        if primary_root == Some(&entry.key) {
            primary_session = Some(entry.session.clone());
            primary_kill = Some(entry.kill.clone());
            primary_kept_asleep = entry.kept_asleep;
        }
        if entry.stopped {
            closed_sessions.push(entry.key.clone());
            if matches!(entry.origin, CloseOrigin::CoordinatorThread { .. }) {
                closed_threads += 1;
            }
        }
    }

    // Log close lines: primary/explicit first, then cascaded children.
    for pass_explicit in [true, false] {
        for entry in &committed {
            let is_explicit = matches!(entry.origin, CloseOrigin::Explicit);
            if is_explicit != pass_explicit {
                continue;
            }
            let outcome_state = entry
                .session
                .get("lifecycleState")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            match &entry.origin {
                CloseOrigin::Explicit => {
                    crate::session_close_log::log_session_close(
                        &state.logger,
                        state.metadata.server_id.as_str(),
                        &entry.key.0,
                        &entry.key.1,
                        params,
                        endpoint_path,
                        outcome_state,
                    );
                }
                CloseOrigin::CoordinatorThread { coordinator } => {
                    let mut child_params = Map::new();
                    child_params.insert("reason".to_string(), json!("coordinatorClosed"));
                    child_params
                        .insert("closeSource".to_string(), json!("server.coordinatorClosed"));
                    child_params.insert(
                        "closedByRef".to_string(),
                        json!(format!(
                            "{}:{}:{}",
                            state.metadata.server_id, coordinator.0, coordinator.1
                        )),
                    );
                    crate::session_close_log::log_session_close(
                        &state.logger,
                        state.metadata.server_id.as_str(),
                        &entry.key.0,
                        &entry.key.1,
                        &child_params,
                        "/api/transitionSession",
                        outcome_state,
                    );
                }
                CloseOrigin::Subworker { opener, reason, .. } => {
                    let mut child_params = Map::new();
                    child_params.insert("reason".to_string(), json!(reason));
                    child_params
                        .insert("closeSource".to_string(), json!(format!("server.{reason}")));
                    child_params.insert(
                        "closedByRef".to_string(),
                        json!(format!(
                            "{}:{}:{}",
                            state.metadata.server_id, opener.0, opener.1
                        )),
                    );
                    crate::session_close_log::log_session_close(
                        &state.logger,
                        state.metadata.server_id.as_str(),
                        &entry.key.0,
                        &entry.key.1,
                        &child_params,
                        "/api/transitionSession",
                        outcome_state,
                    );
                }
            }
        }
    }

    // Post-close per-session cleanup (observers, pi channel, startup error, held messages).
    for entry in &committed {
        session_change_committed(state, repository, &entry.key.0, &entry.key.1);
        crate::pi_chat_channel::close_and_ban_for_session(&entry.key.0, &entry.key.1);
        crate::acp::startup_error::clear(&entry.key.0, &entry.key.1);
        if entry.stopped {
            let actor = match &entry.origin {
                CloseOrigin::Explicit => close_actor.clone(),
                CloseOrigin::CoordinatorThread { coordinator } => {
                    let mut child_params = Map::new();
                    child_params
                        .insert("closeSource".to_string(), json!("server.coordinatorClosed"));
                    child_params.insert(
                        "closedByRef".to_string(),
                        json!(format!(
                            "{}:{}:{}",
                            state.metadata.server_id, coordinator.0, coordinator.1
                        )),
                    );
                    crate::session_chat_queue_undelivered::CloseActor::from_params(&child_params)
                }
                CloseOrigin::Subworker { opener, reason, .. } => {
                    let mut child_params = Map::new();
                    child_params
                        .insert("closeSource".to_string(), json!(format!("server.{reason}")));
                    child_params.insert(
                        "closedByRef".to_string(),
                        json!(format!(
                            "{}:{}:{}",
                            state.metadata.server_id, opener.0, opener.1
                        )),
                    );
                    crate::session_chat_queue_undelivered::CloseActor::from_params(&child_params)
                }
            };
            crate::session_chat_send_wake::retire_held_messages_of_closed_session_with_actor(
                state,
                &entry.key.0,
                &entry.key.1,
                Some(&actor),
            );
            let (settled_senders, remote_notices) =
                crate::session_chat_send::settle_held_for_closed_session_with_actor(
                    db,
                    state.metadata.server_id.as_str(),
                    &entry.key.0,
                    &entry.key.1,
                    &actor,
                );
            for sender in settled_senders {
                if !settled_senders_all.contains(&sender) {
                    settled_senders_all.push(sender);
                }
            }
            remote_notices_all.extend(remote_notices);
        }
    }

    // Every close is sent and noted. Before what may wait for another computer, so the workers of
    // other coordinators don't stand loose meanwhile.
    finish_closing(state, repository, closing);

    for (sender_project, sender_session) in settled_senders_all {
        super::coordinator_runtime::republish_session_chat(state, &sender_project, &sender_session);
    }
    for notice in remote_notices_all {
        if let Some(computer) = crate::connected_computers::find(&notice.server_id) {
            let _ = super::coordinator_remote_runtime::remote_rpc(
                &computer,
                "/api/sendSessionChatMessage",
                json!({
                    "projectId": notice.sender.0,
                    "sessionId": notice.sender.1,
                    "text": notice.notice,
                    "withNext": true,
                }),
            );
        }
    }

    // Close remote threads and remote subworkers of every closing coordinator in the background.
    if plan.takes_along
        && (!closed_coordinators.is_empty() || !plan.closing_remote_subworkers.is_empty())
    {
        close_remote_children_for_coordinators(
            state,
            closed_coordinators,
            plan.closing_remote_subworkers,
        );
    }

    Ok(AtomicCloseOutcome {
        primary_session,
        primary_kill,
        primary_kept_asleep,
        closed_threads,
        closed_sessions,
        kept_open_sessions: kept_open,
        failed_sessions,
    })
}

/// Plans all local sessions to close (bottom-up: leaves first, parents last) and any subworkers
/// to reparent up to an open coordinator, BEFORE entering the SQLite write transaction. Without
/// `takes_along` only the roots close; a deleted chat below them is never closed along, because an
/// Undo gives it back as it was.
fn plan_atomic_close(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    roots: &[SessionKey],
    respect_root_claude_cloud_sleep: bool,
    takes_along: bool,
) -> Result<AtomicClosePlan, ZmxEndpointError> {
    let mut origin_by_key: HashMap<SessionKey, (CloseOrigin, bool)> = HashMap::new();
    let mut closing_coordinators: Vec<SessionKey> = Vec::new();
    let mut in_closing_coordinator_tree: HashSet<SessionKey> = HashSet::new();
    let mut queue: Vec<SessionKey> = Vec::new();

    for root in roots {
        if origin_by_key.contains_key(root) {
            continue;
        }
        // If this root is an awake Claude cloud session and `respect_root_claude_cloud_sleep` is
        // true, closing it puts it to sleep instead of stopping it, so do not cascade its children.
        let keeps_asleep = respect_root_claude_cloud_sleep
            && repository
                .get_session(&root.0, &root.1)?
                .is_some_and(|session| crate::claude_cloud::close_keeps_session_asleep(&session));
        origin_by_key.insert(
            root.clone(),
            (CloseOrigin::Explicit, respect_root_claude_cloud_sleep),
        );
        if !keeps_asleep {
            queue.push(root.clone());
        }
    }

    // Step 1: Transitively expand closing coordinators -> open threads -> sub-coordinators.
    let mut cursor = 0;
    while let Some(current) = queue.get(cursor).cloned() {
        cursor += 1;
        let is_coordinator = crate::coordinators::read_coordinator(db, &current.0, &current.1)
            .ok()
            .flatten()
            .is_some();
        if !is_coordinator {
            continue;
        }
        if !closing_coordinators.contains(&current) {
            closing_coordinators.push(current.clone());
        }
        if !takes_along {
            continue;
        }
        in_closing_coordinator_tree.insert(current.clone());
        let Ok(threads) = crate::coordinators::threads_open_under(db, repository, &current) else {
            continue;
        };
        for thread in threads {
            let key = thread.key();
            if crate::session_delete::is_deleted(&key.0, &key.1) {
                continue;
            }
            let respect_sleep = origin_by_key.get(&key).map(|(_, r)| *r).unwrap_or(true);
            let thread_keeps_asleep = respect_sleep
                && repository
                    .get_session(&key.0, &key.1)
                    .ok()
                    .flatten()
                    .is_some_and(|session| {
                        crate::claude_cloud::close_keeps_session_asleep(&session)
                    });
            if !origin_by_key.contains_key(&key) {
                origin_by_key.insert(
                    key.clone(),
                    (
                        CloseOrigin::CoordinatorThread {
                            coordinator: current.clone(),
                        },
                        true,
                    ),
                );
                if !thread_keeps_asleep {
                    in_closing_coordinator_tree.insert(key.clone());
                    queue.push(key);
                }
            } else if !thread_keeps_asleep {
                in_closing_coordinator_tree.insert(key);
            }
        }
    }

    // Step 2: Handle open subworkers of every closing session.
    let mut reparent_subworkers: Vec<PlannedReparent> = Vec::new();
    let mut closing_remote_subworkers: Vec<(String, String, String, SessionKey)> = Vec::new();
    let mut kept_open: Vec<SessionKey> = Vec::new();
    let now_iso = crate::presentation::now_iso();

    let mut sw_queue: Vec<SessionKey> = queue.clone();
    let mut sw_cursor = 0;
    while let Some(opener) = sw_queue.get(sw_cursor).cloned() {
        sw_cursor += 1;
        let Ok(subworkers) = read_subworkers_of(db, &opener) else {
            continue;
        };
        if subworkers.is_empty() {
            continue;
        }
        let inside_closing_coord = in_closing_coordinator_tree.contains(&opener);
        // Check if an open coordinator above `opener` is NOT closing right now.
        let open_coordinator_above = if inside_closing_coord {
            None
        } else {
            coordinator_above(db, &opener)
                .filter(|coord| *coord != opener && !origin_by_key.contains_key(coord))
                .filter(|coord| {
                    repository
                        .get_session(&coord.0, &coord.1)
                        .ok()
                        .flatten()
                        .is_some_and(|session| {
                            matches!(
                                effective_lifecycle_state(&session).as_str(),
                                "running" | "sleeping"
                            )
                        })
                })
        };
        let opener_cwd = repository
            .get_session(&opener.0, &opener.1)
            .ok()
            .flatten()
            .and_then(|session| session["cwd"].as_str().map(str::to_string));

        for link in subworkers {
            if link.state == "closed" {
                continue;
            }
            if link.is_remote() {
                if let Some(ref coord) = open_coordinator_above {
                    reparent_subworkers.push(PlannedReparent {
                        link,
                        new_opener: coord.clone(),
                    });
                } else if inside_closing_coord {
                    closing_remote_subworkers.push((
                        link.server_id.clone(),
                        link.project_id.clone(),
                        link.session_id.clone(),
                        opener.clone(),
                    ));
                }
                continue;
            }
            let sw_key = link.key();
            if origin_by_key.contains_key(&sw_key)
                || crate::session_delete::is_deleted(&sw_key.0, &sw_key.1)
            {
                continue;
            }
            // Skip stale `subworker_links` rows whose session has since been adopted into a
            // coordinator, coordinator thread, or lead link (matches `subworker_runtime.rs`).
            let adopted = crate::coordinators::read_thread(db, &sw_key.0, &sw_key.1)
                .ok()
                .flatten()
                .is_some()
                || crate::coordinators::read_coordinator(db, &sw_key.0, &sw_key.1)
                    .ok()
                    .flatten()
                    .is_some()
                || crate::agents::lead_links::read_lead_link(db, &sw_key.0, &sw_key.1)
                    .ok()
                    .flatten()
                    .is_some();
            if adopted {
                continue;
            }
            let Some(sw_session) = repository
                .get_session(&sw_key.0, &sw_key.1)
                .ok()
                .flatten()
                .filter(|session| {
                    matches!(
                        effective_lifecycle_state(session).as_str(),
                        "running" | "sleeping"
                    )
                })
            else {
                continue;
            };
            if let Some(ref coord) = open_coordinator_above {
                // Worker closing while its coordinator stays open: move subworkers up atomically.
                reparent_subworkers.push(PlannedReparent {
                    link,
                    new_opener: coord.clone(),
                });
            } else if inside_closing_coord {
                // Closing coordinator tree: close open local subworkers atomically with the tree.
                in_closing_coordinator_tree.insert(sw_key.clone());
                origin_by_key.insert(
                    sw_key.clone(),
                    (
                        CloseOrigin::Subworker {
                            opener: opener.clone(),
                            link,
                            reason: "coordinatorClosed",
                        },
                        true,
                    ),
                );
                sw_queue.push(sw_key);
            } else {
                // Standalone chat closing on its own: close safe finished subworkers immediately
                // and keep working/waiting/unmerged ones open (CDXC:SubworkerSessions 2026-12-24).
                let is_finished = matches!(
                    subworker_state(&sw_session, &now_iso),
                    ThreadState::Finished | ThreadState::Sleeping
                );
                let safe = takes_along
                    && is_finished
                    && link.closed_at.is_none()
                    && super::session_keep_open::subworker_keep_open_reason(
                        db,
                        repository,
                        &sw_key,
                        opener_cwd.as_deref(),
                    )
                    .is_none();
                if safe {
                    origin_by_key.insert(
                        sw_key.clone(),
                        (
                            CloseOrigin::Subworker {
                                opener: opener.clone(),
                                link,
                                reason: "subworkerFinished",
                            },
                            true,
                        ),
                    );
                    sw_queue.push(sw_key);
                } else if !kept_open.contains(&sw_key) {
                    kept_open.push(sw_key);
                }
            }
        }
    }

    // Step 3: Order all closing sessions bottom-up (children BEFORE parents across
    // coordinator_threads, lead_links, and subworker_links) so deltas never orphan a child.
    let closing_set: HashSet<SessionKey> = origin_by_key.keys().cloned().collect();
    let mut children_of: HashMap<SessionKey, Vec<SessionKey>> = HashMap::new();
    let mut has_closing_parent: HashSet<SessionKey> = HashSet::new();
    let mut all_keys: Vec<SessionKey> = roots
        .iter()
        .filter(|key| closing_set.contains(*key))
        .cloned()
        .collect();
    for key in &closing_set {
        if !all_keys.contains(key) {
            all_keys.push(key.clone());
        }
    }

    for key in &all_keys {
        let mut parent: Option<SessionKey> = None;
        if let Ok(Some(thread)) = crate::coordinators::read_thread(db, &key.0, &key.1) {
            let coord = thread.coordinator_key();
            if coord != *key && closing_set.contains(&coord) {
                parent = Some(coord);
            }
        }
        if parent.is_none() {
            if let Ok(Some(lead_link)) =
                crate::agents::lead_links::read_lead_link(db, &key.0, &key.1)
            {
                let lead = lead_link.lead_key();
                if lead != *key && closing_set.contains(&lead) {
                    parent = Some(lead);
                }
            }
        }
        if parent.is_none() {
            if let Some(sw_link) = read_subworker_link(db, "", &key.0, &key.1) {
                let opener = sw_link.opener_key();
                if opener != *key && closing_set.contains(&opener) {
                    parent = Some(opener);
                }
            }
        }
        if let Some(parent) = parent {
            children_of.entry(parent).or_default().push(key.clone());
            has_closing_parent.insert(key.clone());
        }
    }

    fn post_order(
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
                post_order(child, children_of, visiting, visited, out);
            }
        }
        visiting.remove(key);
        visited.insert(key.clone());
        out.push(key.clone());
    }

    let mut ordered_keys: Vec<SessionKey> = Vec::with_capacity(all_keys.len());
    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    // Visit top-level closing nodes first so each subtree emits leaves -> parent cleanly.
    for key in &all_keys {
        if !has_closing_parent.contains(key) {
            post_order(
                key,
                &children_of,
                &mut visiting,
                &mut visited,
                &mut ordered_keys,
            );
        }
    }
    // Catch any cycle members so nothing is dropped.
    for key in &all_keys {
        post_order(
            key,
            &children_of,
            &mut visiting,
            &mut visited,
            &mut ordered_keys,
        );
    }

    let items = ordered_keys
        .into_iter()
        .filter_map(|key| {
            let (origin, respect_claude_cloud_sleep) = origin_by_key.remove(&key)?;
            Some(PlannedCloseItem {
                key,
                origin,
                respect_claude_cloud_sleep,
            })
        })
        .collect();

    Ok(AtomicClosePlan {
        items,
        reparent_subworkers,
        closing_coordinators,
        closing_remote_subworkers,
        kept_open,
        takes_along,
    })
}

/// Legacy single-coordinator entry point kept for callers/tests; closes every remote thread of
/// `coordinator` in the background. Local threads are closed atomically by [`execute_atomic_close`].
#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn close_threads_with_coordinator(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
) -> usize {
    let is_coordinator = crate::coordinators::read_coordinator(db, &coordinator.0, &coordinator.1)
        .ok()
        .flatten()
        .is_some();
    if !is_coordinator {
        return 0;
    }
    let Ok(threads) = crate::coordinators::threads_open_under(db, repository, coordinator) else {
        return 0;
    };
    if threads.is_empty() {
        close_remote_children_for_coordinators(state, vec![coordinator.clone()], Vec::new());
        return 0;
    }
    let thread_keys: Vec<SessionKey> = threads.iter().map(|t| t.key()).collect();
    let mut params = Map::new();
    params.insert("reason".to_string(), json!("coordinatorClosed"));
    params.insert("closeSource".to_string(), json!("server.coordinatorClosed"));
    params.insert(
        "closedByRef".to_string(),
        json!(format!(
            "{}:{}:{}",
            state.metadata.server_id, coordinator.0, coordinator.1
        )),
    );
    let outcome = execute_atomic_close(
        state,
        db,
        repository,
        "/api/closeSessions",
        &params,
        &thread_keys,
        None,
        true,
    );
    close_remote_children_for_coordinators(state, vec![coordinator.clone()], Vec::new());
    match outcome {
        Ok(outcome) => {
            for key in &outcome.closed_sessions {
                let _ = crate::coordinators::mark_thread_closed_with_coordinator(db, key);
            }
            outcome.closed_sessions.len()
        }
        Err(_) => 0,
    }
}

/// Asks remote computers to close the open threads and subworkers of all closing coordinators in
/// one atomic `/api/closeSessions` call per computer (falling back to `/api/killSession` for older
/// gxservers), and marks each closed remote thread so restoring the coordinator wakes the ones that
/// were not done.
fn close_remote_children_for_coordinators(
    state: &AppState,
    coordinators: Vec<SessionKey>,
    remote_subworkers: Vec<(String, String, String, SessionKey)>,
) {
    let state = state.clone();
    std::thread::spawn(move || {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return;
        };
        // (server_id -> Vec<(project_id, session_id, is_coordinator_thread, parent_key)>)
        let mut by_computer: BTreeMap<String, Vec<(String, String, bool, SessionKey)>> =
            BTreeMap::new();
        let mut seen: HashSet<(String, String, String)> = HashSet::new();
        for coordinator in &coordinators {
            if let Ok(threads) = crate::coordinators::remote_threads_under(&db, coordinator) {
                for (server_id, project_id, session_id) in threads {
                    if seen.insert((server_id.clone(), project_id.clone(), session_id.clone())) {
                        by_computer.entry(server_id).or_default().push((
                            project_id,
                            session_id,
                            true,
                            coordinator.clone(),
                        ));
                    }
                }
            }
        }
        for (server_id, project_id, session_id, opener) in remote_subworkers {
            if seen.insert((server_id.clone(), project_id.clone(), session_id.clone())) {
                by_computer
                    .entry(server_id)
                    .or_default()
                    .push((project_id, session_id, false, opener));
            }
        }
        if by_computer.is_empty() {
            return;
        }
        let default_closed_by = coordinators
            .first()
            .map(|coord| format!("{}:{}:{}", state.metadata.server_id, coord.0, coord.1));
        drop(db);

        let close_computer =
            |server_id: String, entries: Vec<(String, String, bool, SessionKey)>| {
                let Some(computer) = crate::connected_computers::find(&server_id)
                    .filter(|computer| computer.agent_access)
                else {
                    return;
                };
                let only_sessions: Vec<Value> = entries
                    .iter()
                    .map(|(project_id, session_id, _, _)| {
                        json!({ "projectId": project_id, "sessionId": session_id })
                    })
                    .collect();
                let Some(snapshot) = super::coordinator_remote_runtime::remote_rpc(
                    &computer,
                    "/api/readPresentationSnapshot",
                    json!({ "onlySessions": only_sessions, "sessionsOnly": true }),
                ) else {
                    return;
                };
                let open = snapshot
                    .pointer("/snapshot/sessions")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let open_entries: Vec<(String, String, bool, SessionKey)> = entries
                    .into_iter()
                    .filter(|(project_id, session_id, _, _)| {
                        open.iter().any(|session| {
                            session.get("projectId").and_then(Value::as_str)
                                == Some(project_id.as_str())
                                && session.get("sessionId").and_then(Value::as_str)
                                    == Some(session_id.as_str())
                                && matches!(
                                    session.get("lifecycleState").and_then(Value::as_str),
                                    Some("running" | "sleeping")
                                )
                        })
                    })
                    .collect();
                if open_entries.is_empty() {
                    return;
                }
                let db = open_gxserver_database(&state.paths).ok();
                let batch_sessions: Vec<Value> = open_entries
                    .iter()
                    .map(|(project_id, session_id, _, _)| {
                        json!({ "projectId": project_id, "sessionId": session_id })
                    })
                    .collect();
                let mut batch_params = json!({
                    "sessions": batch_sessions,
                    "reason": "coordinatorClosed",
                    "closeSource": "server.coordinatorClosed",
                    "respectClaudeCloudSleep": false,
                });
                if let Some(ref closed_by) = default_closed_by {
                    batch_params["closedByRef"] = json!(closed_by);
                }
                // Try one atomic batch close first; fall back to per-session `/api/killSession`
                // for older remote gxservers that predate `/api/closeSessions`.
                if let Some(batch_res) = super::coordinator_remote_runtime::remote_rpc(
                    &computer,
                    "/api/closeSessions",
                    batch_params,
                ) {
                    let mut not_closed: HashSet<(String, String)> = batch_res
                        .get("keptOpenSessions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|item| {
                            Some((
                                item.get("projectId")?.as_str()?.to_string(),
                                item.get("sessionId")?.as_str()?.to_string(),
                            ))
                        })
                        .collect();
                    for item in batch_res
                        .get("failedSessions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if let (Some(pid), Some(sid)) = (
                            item.get("projectId").and_then(Value::as_str),
                            item.get("sessionId").and_then(Value::as_str),
                        ) {
                            not_closed.insert((pid.to_string(), sid.to_string()));
                        }
                    }
                    if let Some(ref db) = db {
                        for (project_id, session_id, is_thread, _) in open_entries {
                            if is_thread
                                && !not_closed.contains(&(project_id.clone(), session_id.clone()))
                            {
                                let _ =
                                    crate::coordinators::mark_remote_thread_closed_with_coordinator(
                                        db,
                                        &(server_id.clone(), project_id, session_id),
                                    );
                            }
                        }
                    }
                    return;
                }
                for (project_id, session_id, is_thread, parent) in open_entries {
                    let closed_by =
                        format!("{}:{}:{}", state.metadata.server_id, parent.0, parent.1);
                    let closed = super::coordinator_remote_runtime::remote_rpc(
                        &computer,
                        "/api/killSession",
                        json!({
                            "projectId": project_id,
                            "sessionId": session_id,
                            "closeSource": "server.coordinatorClosed",
                            "closedByRef": closed_by,
                        }),
                    );
                    if closed.is_some() && is_thread {
                        if let Some(ref db) = db {
                            let _ = crate::coordinators::mark_remote_thread_closed_with_coordinator(
                                db,
                                &(server_id.clone(), project_id, session_id),
                            );
                        }
                    }
                }
            };

        if by_computer.len() <= 1 {
            for (server_id, entries) in by_computer {
                close_computer(server_id, entries);
            }
        } else {
            std::thread::scope(|scope| {
                for (server_id, entries) in by_computer {
                    let close_ref = &close_computer;
                    scope.spawn(move || close_ref(server_id, entries));
                }
            });
        }
    });
}

/// Wakes the coordinator's threads on other computers that its last close took with it and that
/// were not done, once it has been restored (`coordinator` is the restored session), in the
/// background. Waking a closed session there resumes its conversation, as `coordinator reopen`
/// does for a thread there.
pub(crate) fn wake_remote_threads_closed_with_coordinator(
    state: &AppState,
    coordinator: crate::coordinators::SessionKey,
) {
    let state = state.clone();
    std::thread::spawn(move || {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return;
        };
        let Ok(threads) =
            crate::coordinators::take_remote_threads_closed_with_coordinator(&db, &coordinator)
        else {
            return;
        };
        drop(db);
        let mut by_computer: std::collections::BTreeMap<String, Vec<(String, String)>> =
            std::collections::BTreeMap::new();
        for (server_id, project_id, session_id) in threads {
            by_computer
                .entry(server_id)
                .or_default()
                .push((project_id, session_id));
        }
        let wake_computer = |server_id: String, threads: Vec<(String, String)>| {
            let Some(computer) = crate::connected_computers::find(&server_id)
                .filter(|computer| computer.agent_access)
            else {
                return;
            };
            for (project_id, session_id) in threads {
                let _ = super::coordinator_remote_runtime::remote_rpc(
                    &computer,
                    "/api/wakeSession",
                    json!({ "projectId": project_id, "sessionId": session_id }),
                );
            }
        };
        if by_computer.len() <= 1 {
            for (server_id, threads) in by_computer {
                wake_computer(server_id, threads);
            }
        } else {
            std::thread::scope(|scope| {
                for (server_id, threads) in by_computer {
                    let wake_ref = &wake_computer;
                    scope.spawn(move || wake_ref(server_id, threads));
                }
            });
        }
    });
}
