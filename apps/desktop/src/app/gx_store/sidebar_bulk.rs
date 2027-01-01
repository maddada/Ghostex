//! The bulk, project and collection actions, fanned out by the store.
//!
//! CDXC:Sessions 2026-09-20 WHY:
//! Nothing here calls the daemon. Every one of these payloads ends in the per-session actions the
//! store already owns, so the host's whole job is to post the messages gx-core resolved back
//! through the one dispatcher, at the interval it named. That is deliberate: a second copy of the
//! declined leg, the replacement focus or the echo guard is exactly what this port keeps failing to
//! afford, and a bulk sleep is a hundred chances to get one of them subtly different.
//!
//! The pacing is the one thing this file really performs. A bulk sleep goes out one request at a
//! time, 350 ms apart, on a spawned task; wake and close go out together. A message the store does
//! not own still reaches the old runtime through the same dispatcher, so a batch that is half ours
//! runs each half where it belongs.
//!
//! **The counters that prove this path fires in the app** are `batches`, `batchMessages`,
//! `bulkRequests` and `bulkMessages` on `gxStore.sidebarBulk`. A run where the user used Sleep
//! Selected, a collection menu or a project's Wake and any of them is zero means the command never
//! reached here, which is the failure the envelope bug of piece 3d was.
//!
//! SEE-ALSO: packages/gx-core/src/sidebar_actions/bulk.rs,
//! the deleted sidebar page's `controller.ts` (the `batch` arm).

use std::time::Duration;

#[cfg(not(ghostex_web))]
use ghostex_gx_core::closed_sessions_from_response;
use ghostex_gx_core::{
    Event, Intent, MachineId, SessionKey, SidebarUiIntent, cascade_close_sessions,
    failed_sessions_from_response, kept_open_sessions_from_response, owns_batch_command,
    owns_bulk_message, owns_remote_session_message, plan_batch, plan_bulk_request,
    replacement_focus_excluding, session_is_restorable_on_close, sort_sessions_children_first,
};
use serde_json::{Value, json};

use super::host::now_ms;
use super::sidebar_lifecycle::{close_local_sessions_batch, close_went_through};
use crate::GhostexGpuiApp;

/// What this app run did with the plural actions the store owns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SidebarBulkCounters {
    /// `batch` envelopes answered.
    pub(crate) batches: u64,
    /// Messages those batches posted.
    pub(crate) batch_messages: u64,
    /// Batches that cleared the multi-selection first.
    pub(crate) batches_clearing: u64,
    /// Plural payloads answered.
    pub(crate) bulk_requests: u64,
    /// Messages those payloads fanned out into.
    pub(crate) bulk_messages: u64,
    /// Of those, the ones that went out paced rather than together.
    pub(crate) paced_requests: u64,
    /// A resolved set with nothing in it, which is a real answer: every row of the project is
    /// already in the state the action asks for.
    pub(crate) empty_requests: u64,
    /// Of those, the ones whose project is on a REMOTE machine, so every leg goes down that
    /// machine's tunnel. A run in which the user used a remote project's Sleep, Wake, Sleep
    /// Inactive or Close Inactive and this is zero means the payload was handed back instead.
    pub(crate) remote_requests: u64,
    /// Payloads the store owns but did not answer because the renderer is not drawing its list.
    pub(crate) declined_source: u64,
    /// Paced legs whose answer the next one waited for (`BulkRequest::waits_for_each`).
    pub(crate) paced_legs_waited: u64,
}

impl GhostexGpuiApp {
    /// Answers the renderer's `batch` envelope: clear the multi-selection, then post each message.
    ///
    /// This is a RENDERER command at the top level, like `sessionAction`, and not a wrapped
    /// runtime message (controller.ts:165).
    pub(crate) fn gx_store_run_sidebar_batch(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !owns_batch_command(command) {
            return false;
        }
        if !self.gx_store_sidebar_list_ready() {
            self.gx_store.sidebar_bulk.declined_source += 1;
            return false;
        }
        let Some(plan) = plan_batch(command) else {
            return false;
        };
        self.gx_store.sidebar_bulk.batches += 1;
        self.gx_store.sidebar_bulk.batch_messages += plan.messages.len() as u64;
        if plan.clear_selection {
            self.gx_store.sidebar_bulk.batches_clearing += 1;
            // `ui.selectedSessionIds = []`, through the intent that owns the multi-selection.
            self.gx_store_apply_sidebar_ui_intent(
                SidebarUiIntent::SetSelectedSessions {
                    session_ids: Vec::new(),
                },
                cx,
            );
        }
        let count = plan.messages.len();
        self.gx_store_post_bulk_messages(command, plan.messages, cx);
        self.gx_store.diagnostics.sidebar_batch_ran(
            count,
            plan.clear_selection,
            self.gx_store.sidebar_bulk,
        );
        true
    }

    /// Posts the messages `command` stands for, together. One answer covers them all: a row that
    /// asked "Are you sure?" in its menu does not ask again for each busy chat, where every
    /// question would replace the one before it and only the last chat would close.
    fn gx_store_post_bulk_messages(
        &mut self,
        command: &Value,
        messages: Vec<Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let asked = command[ghostex_gx_core::confirm_in_place::CONFIRMED_IN_PLACE] == true;
        let before = self.gx_store.session_close_confirmed;
        self.gx_store.session_close_confirmed = before || asked;
        let all_closes = !messages.is_empty()
            && messages
                .iter()
                .all(|m| m.get("type").and_then(Value::as_str) == Some("closeSession"));
        if all_closes && messages.len() > 1 {
            self.gx_store_run_batch_close(messages, cx);
        } else {
            for message in messages {
                self.dispatch_native_sidebar_command(message, cx);
            }
        }
        self.gx_store.session_close_confirmed = before;
    }

    /// Answers the six plural payloads when the store owns them.
    pub(crate) fn gx_store_run_sidebar_bulk(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if command.get("type").and_then(Value::as_str) != Some("command") {
            return false;
        }
        let Some(message) = command.get("message") else {
            return false;
        };
        if !owns_bulk_message(message) {
            return false;
        }
        if !self.gx_store_sidebar_list_ready() {
            self.gx_store.sidebar_bulk.declined_source += 1;
            return false;
        }
        // A user-made session group and a machine whose rows the store has not loaded are refused
        // inside the planner, each for a reason written down there. A REMOTE project group is
        // answered: its legs are the same per-session messages, carrying that machine's scoped
        // ids, and the dispatcher below routes each one down that machine's tunnel. A project's app
        // tabs are not part of these payloads any more (`CDXC:SessionSleep 2026-09-21 DECISION` on
        // `plan_bulk_request`), so nothing here reads or needs the app-tab list.
        let planned = plan_bulk_request(&self.gx_store.core, message);
        let Some(request) = planned else {
            return false;
        };
        self.gx_store.sidebar_bulk.bulk_requests += 1;
        self.gx_store.sidebar_bulk.bulk_messages += request.messages.len() as u64;
        if request.is_remote_project() {
            self.gx_store.sidebar_bulk.remote_requests += 1;
        }
        if request.messages.is_empty() {
            self.gx_store.sidebar_bulk.empty_requests += 1;
        }
        // `focusProjectId` runs BEFORE the fan-out, and only a project wake asks for it.
        if let Some(project) = request.focus_project.clone() {
            let output = self
                .gx_store
                .core
                .handle(Event::Intent(Intent::FocusProject { project }), now_ms());
            if !output.changes.is_empty() {
                self.gx_store.sidebar_list.note_changes(&output.changes);
                self.gx_store_update_sidebar_list(cx);
            }
        }
        self.gx_store
            .diagnostics
            .sidebar_bulk_ran(&request, self.gx_store.sidebar_bulk);
        if request.interval_ms == 0 {
            self.gx_store_post_bulk_messages(command, request.messages, cx);
            return true;
        }
        self.gx_store.sidebar_bulk.paced_requests += 1;
        // One request at a time with the interval between them, which is what
        // `runGpuiSidebarBulkSleepPaced` does: it AWAITS each sleep and only then waits the
        // interval, so a request is never sent while the one before it is still in flight. The
        // wait is between requests and not before the first, so a single-row sleep is as fast as a
        // plain one.
        let interval = Duration::from_millis(request.interval_ms);
        let waits_for_each = request.waits_for_each();
        let messages = request.messages;
        self.gx_store_say_set_going_to_sleep(&messages, cx);
        cx.spawn(async move |this, cx| {
            for (index, message) in messages.into_iter().enumerate() {
                if index > 0 {
                    cx.background_executor().timer(interval).await;
                }
                let said = message.clone();
                let started = this.update(cx, |this, cx| {
                    let leg = this.gx_store_start_paced_message(message, waits_for_each, cx);
                    if leg.is_none() {
                        this.gx_store_said_sleep_or_wake(&said, cx);
                    }
                    leg
                });
                match started {
                    Err(_) => return,
                    Ok(Some(PacedLeg::Local(task))) => {
                        task.await;
                    }
                    Ok(Some(PacedLeg::Remote(task))) => {
                        task.await;
                    }
                    Ok(None) => {}
                }
            }
        })
        .detach();
        true
    }

    /// Sends one message of a paced fan-out and hands back what to wait for.
    ///
    /// The route is the dispatcher's: a remote row's sleep goes down its machine's tunnel, a local
    /// row's through the single-session path, and anything the store does not own to the old
    /// runtime, which is the one leg nothing here can wait for (that runtime runs it on its own).
    fn gx_store_start_paced_message(
        &mut self,
        message: Value,
        waits_for_each: bool,
        cx: &mut gpui::Context<Self>,
    ) -> Option<PacedLeg> {
        if waits_for_each && self.gx_store_sidebar_list_ready() {
            if owns_remote_session_message(&message) {
                if let Some(task) = self.gx_store_start_remote(&message, cx) {
                    self.gx_store.sidebar_bulk.paced_legs_waited += 1;
                    return Some(PacedLeg::Remote(task));
                }
            } else if let Some(task) = self.gx_store_start_lifecycle(&message, cx) {
                self.gx_store.sidebar_bulk.paced_legs_waited += 1;
                let task = self.gx_store_say_sleep_or_wake(&message, task, cx);
                return Some(PacedLeg::Local(task));
            }
        }
        self.dispatch_native_sidebar_command(message, cx);
        None
    }

    /// Closes a batch of `closeSession` messages atomically: hides every closing session and its
    /// cascade-closing children in one sidebar rebuild, then sends one `/api/closeSessions` RPC
    /// per machine so gxserver commits and broadcasts all removals together (leaves first).
    pub(crate) fn gx_store_run_batch_close(
        &mut self,
        messages: Vec<Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        if messages.is_empty() {
            return;
        }
        if messages.len() == 1 {
            self.dispatch_native_sidebar_command(messages.into_iter().next().unwrap(), cx);
            return;
        }

        let mut local_targets: Vec<(SessionKey, bool)> = Vec::new();
        #[cfg_attr(ghostex_web, allow(unused_mut))]
        let mut remote_targets: std::collections::BTreeMap<
            String,
            Vec<(SessionKey, bool)>,
        > = std::collections::BTreeMap::new();
        let mut passthrough: Vec<Value> = Vec::new();
        let mut close_door = "multipleSessions".to_string();

        for message in messages {
            if message.get("type").and_then(Value::as_str) != Some("closeSession") {
                passthrough.push(message);
                continue;
            }
            if let Some(source) = message
                .get("closeSource")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                close_door = source.to_string();
            }
            let Some(sidebar_id) = message.get("sessionId").and_then(Value::as_str) else {
                passthrough.push(message);
                continue;
            };
            if sidebar_id.starts_with("gpui-browser:") {
                passthrough.push(message);
                continue;
            }
            let Some(key) = SessionKey::parse_sidebar_session_id(sidebar_id) else {
                passthrough.push(message);
                continue;
            };
            if key.project_id == ghostex_gx_core::QUICK_AUTOMATIONS_PROJECT_ID
                || ghostex_gx_core::is_pending_session_id(&key.session_id)
                || ghostex_gx_core::close_keeps_claude_cloud_row(&self.gx_store.core, &key)
            {
                passthrough.push(message);
                continue;
            }
            let restorable = session_is_restorable_on_close(&self.gx_store.core, &key);
            match &key.machine {
                MachineId::Local => {
                    if !local_targets.iter().any(|(existing, _)| existing == &key) {
                        local_targets.push((key, restorable));
                    }
                }
                MachineId::Remote(machine_id) => {
                    #[cfg(not(ghostex_web))]
                    {
                        let list = remote_targets.entry(machine_id.clone()).or_default();
                        if !list.iter().any(|(existing, _)| existing == &key) {
                            list.push((key, restorable));
                        }
                    }
                    #[cfg(ghostex_web)]
                    {
                        let _ = machine_id;
                        passthrough.push(message);
                    }
                }
            }
        }

        // Collect all sessions to hide atomically, keeping per-machine cross-machine cascades
        // separate so one machine's failure never unhides another machine's closing children.
        let mut all_hide: Vec<SessionKey> = Vec::new();
        let mut local_hide: Vec<SessionKey> = Vec::new();
        let mut local_cross: Vec<SessionKey> = Vec::new();
        #[cfg_attr(ghostex_web, allow(unused_mut))]
        let mut remote_cascades_by_machine: std::collections::BTreeMap<
            String,
            Vec<(SessionKey, Vec<SessionKey>, Vec<SessionKey>)>,
        > = std::collections::BTreeMap::new();

        for (target, _) in &local_targets {
            self.gx_store_untrack_untouched_draft(target);
            for child in cascade_close_sessions(&self.gx_store.core, target) {
                if !all_hide.contains(&child) {
                    all_hide.push(child.clone());
                }
                if child.machine != MachineId::Local {
                    if !local_cross.contains(&child) {
                        local_cross.push(child);
                    }
                } else if !local_hide.contains(&child) {
                    local_hide.push(child);
                }
            }
            if !all_hide.contains(target) {
                all_hide.push(target.clone());
            }
            if !local_hide.contains(target) {
                local_hide.push(target.clone());
            }
        }
        for (machine_id, targets) in &remote_targets {
            let entry = remote_cascades_by_machine
                .entry(machine_id.clone())
                .or_default();
            for (target, _) in targets {
                self.gx_store_untrack_untouched_draft(target);
                let mut same_c = Vec::new();
                let mut cross_c = Vec::new();
                for child in cascade_close_sessions(&self.gx_store.core, target) {
                    if !all_hide.contains(&child) {
                        all_hide.push(child.clone());
                    }
                    if child.machine != target.machine {
                        if !cross_c.contains(&child) {
                            cross_c.push(child);
                        }
                    } else if !same_c.contains(&child) {
                        same_c.push(child);
                    }
                }
                if !all_hide.contains(target) {
                    all_hide.push(target.clone());
                }
                entry.push((target.clone(), same_c, cross_c));
            }
        }

        // Resolve replacement focus BEFORE hiding via `replacement_focus_excluding` so focus moves
        // in `transition_session_ids` order for both local and remote focused sessions.
        let replacement = self
            .gx_store
            .core
            .focus()
            .focused_session
            .clone()
            .filter(|focused| all_hide.contains(focused))
            .and_then(|focused| {
                replacement_focus_excluding(
                    &self.gx_store.core,
                    &focused,
                    Some(&focused),
                    &all_hide,
                )
            });

        // Hide everything in ONE pass before rebuilding the sidebar once.
        if !all_hide.is_empty() {
            self.gx_store_hide_sessions_atomically(&all_hide, cx);
        }
        if let Some(replacement) = replacement {
            if replacement.machine.is_local() {
                self.gx_store_focus_replacement_session(&replacement, cx);
            } else {
                #[cfg(not(ghostex_web))]
                self.gx_store_focus_remote_replacement(&replacement, cx);
            }
        }

        // Run any non-batchable items (Claude cloud sleep, browser tabs, pending rows) normally.
        for message in passthrough {
            self.dispatch_native_sidebar_command(message, cx);
        }

        const BATCH_CLOSE_CHUNK_SIZE: usize = 200;
        let client_prefix = if cfg!(ghostex_web) { "web" } else { "desktop" };
        let close_source_label = format!("{client_prefix}.{close_door}");

        // Local batch: chunked children-first `/api/closeSessions` (1 RPC for <= 200 sessions).
        if !local_targets.is_empty() {
            self.gx_store.sidebar_lifecycle.closes += local_targets.len() as u64;
            let ordered_local = sort_sessions_children_first(
                &self.gx_store.core,
                &local_targets
                    .iter()
                    .map(|(k, _)| k.clone())
                    .collect::<Vec<_>>(),
            );
            let local_chunks: Vec<Value> = ordered_local
                .chunks(BATCH_CLOSE_CHUNK_SIZE)
                .map(|chunk| {
                    let sessions_json: Vec<Value> = chunk
                        .iter()
                        .map(|key| json!({ "projectId": key.project_id, "sessionId": key.session_id }))
                        .collect();
                    json!({
                        "sessions": sessions_json,
                        "reason": "gpui-sidebar",
                        "closeSource": close_source_label,
                        "respectClaudeCloudSleep": true,
                    })
                })
                .collect();
            cx.spawn(async move |this, cx| {
                let mut any_ok = false;
                let mut kept_all: Vec<SessionKey> = Vec::new();
                let mut failed_all: Vec<(SessionKey, String)> = Vec::new();
                let mut chunk_err: Option<String> = None;
                for params in local_chunks {
                    match close_local_sessions_batch(params).await {
                        Ok(response) => {
                            any_ok = true;
                            for k in kept_open_sessions_from_response(&MachineId::Local, &response)
                            {
                                if !kept_all.contains(&k) {
                                    kept_all.push(k);
                                }
                            }
                            for f in failed_sessions_from_response(&MachineId::Local, &response) {
                                if !failed_all.iter().any(|(k, _)| k == &f.0) {
                                    failed_all.push(f);
                                }
                            }
                        }
                        Err(error) => {
                            chunk_err = Some(error);
                            break;
                        }
                    }
                }
                let _ = this.update(cx, |this, cx| {
                    if !any_ok {
                        let error = chunk_err.unwrap_or_default();
                        this.gx_store.sidebar_lifecycle.closes_restored +=
                            local_targets.len() as u64;
                        this.gx_store_unhide_sessions_atomically(&local_hide, cx);
                        if !local_cross.is_empty() {
                            this.gx_store_unhide_sessions_atomically(&local_cross, cx);
                        }
                        if let Some((first, _)) = local_targets.first() {
                            this.gx_store_say_close_failed(first, true, &error, cx);
                        }
                        return;
                    }
                    let failed_keys: Vec<SessionKey> =
                        failed_all.iter().map(|(k, _)| k.clone()).collect();
                    let mut to_unhide = kept_all.clone();
                    for k in &failed_keys {
                        if !to_unhide.contains(k) {
                            to_unhide.push(k.clone());
                        }
                    }
                    let mut accepted_count = 0u64;
                    let mut restored_count = 0u64;
                    for (key, restorable) in &local_targets {
                        if failed_keys.contains(key) {
                            restored_count += 1;
                        } else if !kept_all.contains(key) {
                            accepted_count += 1;
                            close_went_through(key);
                            if *restorable {
                                this.gx_store_record_closed_session(key.clone());
                            }
                        }
                    }
                    this.gx_store.sidebar_lifecycle.closes_accepted += accepted_count;
                    this.gx_store.sidebar_lifecycle.closes_restored += restored_count;
                    if let Some(error) = chunk_err {
                        this.gx_store_unhide_sessions_atomically(&local_hide, cx);
                        if let Some((first, _)) = local_targets.first() {
                            this.gx_store_say_close_failed(first, true, &error, cx);
                        }
                    } else {
                        if !to_unhide.is_empty() {
                            this.gx_store_unhide_sessions_atomically(&to_unhide, cx);
                        }
                        if let Some((first_failed, err)) = failed_all.first() {
                            this.gx_store_say_close_failed(first_failed, true, err, cx);
                        }
                    }
                    if !local_cross.is_empty() {
                        this.gx_store_schedule_remote_cascade_unhide(local_cross, cx);
                    }
                });
            })
            .detach();
        }

        // Remote batches: chunked `/api/closeSessions` per machine; falls back to children-first
        // `/api/killSession` ONLY when reachable and remote answers HTTP 404/426 (older daemon).
        #[cfg(not(ghostex_web))]
        for (machine_id, targets) in remote_targets {
            use crate::app::helpers::gpui_normalize_remote_machine_id;
            use crate::app::remote_conn::sidebar_rpc::{
                GPUI_REMOTE_CLOSE_SESSIONS_UNSUPPORTED, GPUI_REMOTE_GXSERVER_REQUEST_FAILED,
                GpuiRemoteSidebarRpcMode,
            };
            let per_target = remote_cascades_by_machine
                .remove(&machine_id)
                .unwrap_or_default();
            let mut same_all: Vec<SessionKey> = Vec::new();
            let mut same_cascade_only: Vec<SessionKey> = Vec::new();
            let mut cross_all: Vec<SessionKey> = Vec::new();
            for (root, same_c, cross_c) in &per_target {
                for k in same_c {
                    if !same_all.contains(k) {
                        same_all.push(k.clone());
                    }
                    if !same_cascade_only.contains(k) {
                        same_cascade_only.push(k.clone());
                    }
                }
                if !same_all.contains(root) {
                    same_all.push(root.clone());
                }
                for k in cross_c {
                    if !cross_all.contains(k) {
                        cross_all.push(k.clone());
                    }
                }
            }
            let Some(normalized) = gpui_normalize_remote_machine_id(&machine_id) else {
                let mut restore = same_all;
                restore.extend(cross_all);
                self.gx_store_unhide_sessions_atomically(&restore, cx);
                continue;
            };
            let reached = self.gpui_remote_gxserver_chat_target(&normalized).is_some();
            let ordered_keys = sort_sessions_children_first(
                &self.gx_store.core,
                &targets.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
            );
            let remote_chunks: Vec<Value> = ordered_keys
                .chunks(BATCH_CLOSE_CHUNK_SIZE)
                .map(|chunk| {
                    let sessions_json: Vec<Value> = chunk
                        .iter()
                        .map(|key| json!({ "projectId": key.project_id, "sessionId": key.session_id }))
                        .collect();
                    json!({
                        "sessions": sessions_json,
                        "reason": "gpui-sidebar",
                        "closeSource": close_source_label,
                        "respectClaudeCloudSleep": true,
                    })
                })
                .collect();
            let timeout = Duration::from_millis(ghostex_gx_core::REMOTE_AWAITED_TIMEOUT_MS);
            let close_source_for_fallback = close_source_label.clone();
            cx.spawn(async move |this, cx| {
                let machine = MachineId::Remote(machine_id.clone());
                let mut unsupported = false;
                let mut any_chunk_ok = false;
                let mut chunk_err: Option<String> = None;
                let mut kept_all: Vec<SessionKey> = Vec::new();
                let mut failed_all: Vec<(SessionKey, String)> = Vec::new();
                let mut closed_all: Option<Vec<SessionKey>> = Some(Vec::new());
                for params in remote_chunks {
                    let sent = this.update(cx, |this, cx| {
                        this.start_gpui_remote_sidebar_rpc(
                            normalized.as_str(),
                            "/api/closeSessions",
                            Some(params),
                            timeout,
                            GpuiRemoteSidebarRpcMode::Awaited,
                            cx,
                        )
                    });
                    let Ok(task) = sent else {
                        return;
                    };
                    match task.await {
                        Ok(response) => {
                            any_chunk_ok = true;
                            for k in kept_open_sessions_from_response(&machine, &response) {
                                if !kept_all.contains(&k) {
                                    kept_all.push(k);
                                }
                            }
                            for f in failed_sessions_from_response(&machine, &response) {
                                if !failed_all.iter().any(|(k, _)| k == &f.0) {
                                    failed_all.push(f);
                                }
                            }
                            match (
                                &mut closed_all,
                                closed_sessions_from_response(&machine, &response),
                            ) {
                                (Some(acc), Some(list)) => {
                                    for k in list {
                                        if !acc.contains(&k) {
                                            acc.push(k);
                                        }
                                    }
                                }
                                _ => closed_all = None,
                            }
                        }
                        Err(error)
                            if !any_chunk_ok
                                && reached
                                && error == GPUI_REMOTE_CLOSE_SESSIONS_UNSUPPORTED =>
                        {
                            unsupported = true;
                            break;
                        }
                        Err(error) => {
                            chunk_err = Some(error);
                            break;
                        }
                    }
                }
                if !unsupported {
                    let _ = this.update(cx, |this, cx| {
                        if !any_chunk_ok {
                            let error = chunk_err.unwrap_or_default();
                            let mut restore = same_all;
                            restore.extend(cross_all);
                            this.gx_store_unhide_sessions_atomically(&restore, cx);
                            if let Some((first, _)) = targets.first() {
                                this.gx_store_say_close_failed(first, reached, &error, cx);
                            }
                            return;
                        }
                        let failed_keys: Vec<SessionKey> =
                            failed_all.iter().map(|(k, _)| k.clone()).collect();
                        let mut to_unhide = kept_all.clone();
                        for k in &failed_keys {
                            if !to_unhide.contains(k) {
                                to_unhide.push(k.clone());
                            }
                        }
                        let mut safety_unhide = cross_all;
                        if let Some(closed) = closed_all {
                            for k in &same_cascade_only {
                                if !closed.contains(k) && !to_unhide.contains(k) {
                                    to_unhide.push(k.clone());
                                }
                            }
                        } else {
                            for k in same_cascade_only {
                                if !safety_unhide.contains(&k) {
                                    safety_unhide.push(k);
                                }
                            }
                        }
                        for (key, restorable) in &targets {
                            if !kept_all.contains(key) && !failed_keys.contains(key) {
                                close_went_through(key);
                                if *restorable {
                                    this.gx_store_record_closed_session(key.clone());
                                }
                            }
                        }
                        if let Some(error) = chunk_err {
                            this.gx_store_unhide_sessions_atomically(&same_all, cx);
                            if let Some((first, _)) = targets.first() {
                                this.gx_store_say_close_failed(first, reached, &error, cx);
                            }
                        } else {
                            if !to_unhide.is_empty() {
                                this.gx_store_unhide_sessions_atomically(&to_unhide, cx);
                            }
                            if let Some((first_failed, err)) = failed_all.first() {
                                this.gx_store_say_close_failed(first_failed, reached, err, cx);
                            }
                        }
                        if !safety_unhide.is_empty() {
                            this.gx_store_schedule_remote_cascade_unhide(safety_unhide, cx);
                        }
                    });
                    return;
                }
                // Older remote gxserver (HTTP 404/426 on `/api/closeSessions`): fall back to
                // children-first `/api/killSession`; stop immediately on transport/timeout errors.
                let mut succeeded_keys: Vec<SessionKey> = Vec::new();
                let mut failed_keys: Vec<SessionKey> = Vec::new();
                let mut last_error = String::new();
                let mut transport_aborted = false;
                for key in &ordered_keys {
                    if transport_aborted {
                        failed_keys.push(key.clone());
                        continue;
                    }
                    let kill_params = json!({
                        "projectId": key.project_id,
                        "sessionId": key.session_id,
                        "reason": "gpui-sidebar",
                        "closeSource": close_source_for_fallback,
                    });
                    let sent = this.update(cx, |this, cx| {
                        this.start_gpui_remote_sidebar_rpc(
                            normalized.as_str(),
                            "/api/killSession",
                            Some(kill_params),
                            timeout,
                            GpuiRemoteSidebarRpcMode::Awaited,
                            cx,
                        )
                    });
                    let Ok(task) = sent else {
                        return;
                    };
                    match task.await {
                        Ok(_) => {
                            succeeded_keys.push(key.clone());
                            close_went_through(key);
                        }
                        Err(err) => {
                            if err == GPUI_REMOTE_GXSERVER_REQUEST_FAILED {
                                transport_aborted = true;
                            }
                            last_error = err;
                            failed_keys.push(key.clone());
                        }
                    }
                }
                let _ = this.update(cx, |this, cx| {
                    for (key, restorable) in &targets {
                        if *restorable && succeeded_keys.contains(key) {
                            this.gx_store_record_closed_session(key.clone());
                        }
                    }
                    let mut ok_same: Vec<SessionKey> = Vec::new();
                    let mut ok_cross: Vec<SessionKey> = Vec::new();
                    for (root, same_c, cross_c) in &per_target {
                        if succeeded_keys.contains(root) {
                            for k in same_c {
                                if !ok_same.contains(k) {
                                    ok_same.push(k.clone());
                                }
                            }
                            for k in cross_c {
                                if !ok_cross.contains(k) {
                                    ok_cross.push(k.clone());
                                }
                            }
                        }
                    }
                    let mut to_unhide: Vec<SessionKey> = Vec::new();
                    for (root, same_c, cross_c) in &per_target {
                        if failed_keys.contains(root) {
                            if !to_unhide.contains(root) {
                                to_unhide.push(root.clone());
                            }
                            for k in same_c {
                                if !ok_same.contains(k)
                                    && !succeeded_keys.contains(k)
                                    && !to_unhide.contains(k)
                                {
                                    to_unhide.push(k.clone());
                                }
                            }
                            for k in cross_c {
                                if !ok_cross.contains(k) && !to_unhide.contains(k) {
                                    to_unhide.push(k.clone());
                                }
                            }
                        }
                    }
                    if !to_unhide.is_empty() {
                        this.gx_store_unhide_sessions_atomically(&to_unhide, cx);
                    }
                    if let Some(first) = failed_keys.first() {
                        this.gx_store_say_close_failed(first, reached, &last_error, cx);
                    }
                    // Older daemon returns no `closedSessions`: schedule 3 s safety unhide for
                    // succeeded targets' same-machine and cross-machine cascade children.
                    let mut safety_unhide = ok_same;
                    for k in ok_cross {
                        if !safety_unhide.contains(&k) {
                            safety_unhide.push(k);
                        }
                    }
                    if !safety_unhide.is_empty() {
                        this.gx_store_schedule_remote_cascade_unhide(safety_unhide, cx);
                    }
                });
            })
            .detach();
        }
        #[cfg(ghostex_web)]
        let _ = (remote_targets, remote_cascades_by_machine);
    }
}

/// What a paced leg hands back to wait on.
enum PacedLeg {
    Local(gpui::Task<ghostex_gx_core::LifecycleAnswer>),
    Remote(gpui::Task<bool>),
}
