use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use rusqlite::{params, Transaction, TransactionBehavior};
use serde_json::{Map, Value};

static SESSIONS_WRITE_GEN: AtomicU64 = AtomicU64::new(1);

/// Number of active/uncommitted writers to `sessions` (tracked via pooled connection `update_hook`
/// + `Drop`/`rollback_hook` and [`SessionsWriteGuard`] for explicit transactions). While non-zero,
/// session-row caches and `ifRevision` fast paths bypass both cache hits and cache admission so
/// another WAL connection can never cache pre-commit rows under a post-write generation.
static SESSIONS_ACTIVE_WRITERS: AtomicUsize = AtomicUsize::new(0);

/// Monotonic in-process generation bumped on every write to `sessions`.
pub(crate) fn sessions_write_generation() -> u64 {
    SESSIONS_WRITE_GEN.load(Ordering::Acquire)
}

pub(crate) fn sessions_active_writers() -> usize {
    SESSIONS_ACTIVE_WRITERS.load(Ordering::Acquire)
}

pub(crate) fn note_sessions_write_started() {
    SESSIONS_ACTIVE_WRITERS.fetch_add(1, Ordering::AcqRel);
    SESSIONS_WRITE_GEN.fetch_add(1, Ordering::Release);
}

pub(crate) fn note_sessions_write_finished() {
    SESSIONS_WRITE_GEN.fetch_add(1, Ordering::Release);
    SESSIONS_ACTIVE_WRITERS.fetch_sub(1, Ordering::AcqRel);
}

pub(crate) fn note_sessions_written() {
    SESSIONS_WRITE_GEN.fetch_add(1, Ordering::AcqRel);
}

/// RAII guard for multi-statement transactions that write `sessions`: keeps
/// `SESSIONS_ACTIVE_WRITERS` non-zero until dropped strictly after `commit()` (or rollback),
/// guaranteeing no concurrent WAL reader caches pre-commit session rows.
pub(crate) struct SessionsWriteGuard;

impl SessionsWriteGuard {
    pub(crate) fn new() -> Self {
        note_sessions_write_started();
        Self
    }
}

impl Drop for SessionsWriteGuard {
    fn drop(&mut self) {
        note_sessions_write_finished();
    }
}

/// Index-only (`idx_sessions_lifecycle_updated`) stamp of currently running rows.
pub(crate) fn running_sessions_index_stamp(db: &rusqlite::Connection) -> (i64, Option<String>) {
    db.prepare_cached(
        "SELECT COUNT(*), MAX(updatedAt) FROM sessions WHERE lifecycleState = 'running'",
    )
    .ok()
    .and_then(|mut stmt| {
        stmt.query_row([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .ok()
    })
    .unwrap_or((0, None))
}

use crate::domain::repository::kept_session::{list_kept_sessions, Listed};
use crate::domain::repository::project::MAX_ID_GENERATION_ATTEMPTS;
use crate::domain::{
    insert_optional_string, merge_session_update, normalize_create_agent_session_params,
    normalize_domain_lifecycle_state, normalize_existing_directory_path, normalize_session_input,
    normalize_session_order_ids, normalize_settled_override, normalize_zmx_provider_state, now_iso,
    path_basename, project_path_state, read_optional_text, read_project_id, read_string_field,
    read_unvalidated_project_lookup_id, read_unvalidated_session_lookup_id,
    reject_stopped_session_revive, session_column_values, session_from_row, session_insert_params,
    session_row_from_sql, sql_error, DomainRepository, DomainResult, DomainStateError,
    ProjectPathState, SessionLifecycleFields,
};
use crate::ids::{create_session_id, create_zmx_session_name, is_gxserver_project_id};

/// The four session columns usage and Native-mode counts need (`list_session_agent_facts`).
pub struct SessionAgentFacts {
    pub lifecycle_state: String,
    pub agent_id: Option<String>,
    pub agent_command: Option<String>,
    pub is_non_cli: bool,
}

impl<'a> DomainRepository<'a> {
    pub fn create_session(
        &self,
        params: &Map<String, Value>,
        create_agent_session: bool,
    ) -> DomainResult<Value> {
        if (create_agent_session || params.get("kind").and_then(Value::as_str) == Some("agent"))
            && crate::server::stop_all_agents::stopping(self)
        {
            return Err(DomainStateError::bad_request(
                "Agents are still stopping. Try again in a moment.",
            ));
        }
        // No new session in a project, or a folder, that is moving (project_folder_move/registry.rs).
        if let Some(project_id) = params.get("projectId").and_then(Value::as_str) {
            crate::project_folder_move::refuse_if_moving(
                project_id,
                params.get("cwd").and_then(Value::as_str),
            )?;
        }
        let mut restored_params;
        let params = if let (Some(project_id), Some(source_id)) = (
            params.get("projectId").and_then(Value::as_str),
            params.get("restoredFromSessionId").and_then(Value::as_str),
        ) {
            let source = self.get_session(project_id, source_id)?;
            let box_source = source
                .as_ref()
                .filter(|s| crate::agentbox::is_agentbox_session(s))
                .cloned();
            if let Some(source) = box_source {
                /*
                CDXC:AgentBox 2026-10-01 WHY:
                Reopening a closed box session from Previous Sessions creates a new row and then deletes the old one. Without the old row's box record the new row started a plain shell (or a local agent) and the delete stopped the box it should have reopened, so the new row takes the box record, agent and launch settings and reattaches to the same box.
                */
                restored_params = params.clone();
                for key in ["agentId", "cwd", "kind", "launchSettings"] {
                    if let Some(value) = source.get(key) {
                        restored_params.insert(key.to_string(), value.clone());
                    }
                }
                let mut runtime_settings = restored_params
                    .get("runtimeSettings")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                for key in ["agentbox", "agentCommand", "agentName", "launchAgentId"] {
                    if let Some(value) = source.pointer(&format!("/runtimeSettings/{key}")) {
                        runtime_settings.insert(key.to_string(), value.clone());
                    }
                }
                restored_params.insert(
                    "runtimeSettings".to_string(),
                    Value::Object(runtime_settings),
                );
                &restored_params
            } else if let Some(source) = source.filter(|s| {
                s.pointer("/runtimeSettings/externalSession")
                    .and_then(Value::as_bool)
                    == Some(true)
            }) {
                let cwd = source
                    .get("cwd")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !std::path::Path::new(cwd).is_dir() {
                    return Err(DomainStateError::bad_request("The original project folder no longer exists. Restore it before resuming this conversation."));
                }
                if !source
                    .pointer("/runtimeSettings/agentSessionPath")
                    .and_then(Value::as_str)
                    .is_some_and(|p| std::path::Path::new(p).is_file())
                {
                    return Err(DomainStateError::bad_request(
                        "The original agent transcript no longer exists.",
                    ));
                }
                restored_params = params.clone();
                for key in ["agentId", "cwd", "runtimeSettings", "launchSettings"] {
                    if let Some(value) = source.get(key) {
                        restored_params.insert(key.to_string(), value.clone());
                    }
                }
                &restored_params
            } else {
                params
            }
        } else {
            params
        };
        let project = self.resolve_create_session_project(params)?;
        self.insert_session_for_project(&project, params, create_agent_session)
    }

    /// CDXC:Sessions 2026-09-08 WHY:
    /// Discovery records stopped history, including conversations whose old worktree has been removed.
    /// Running the launch-time directory check here aborted the entire import and hid both external sessions and project facets.
    /// Normal creation and restore still validate the project directory before reaching the shared insertion path.
    pub(crate) fn import_external_session(
        &self,
        params: &Map<String, Value>,
    ) -> DomainResult<Value> {
        if params.get("lifecycleState").and_then(Value::as_str) != Some("stopped")
            || params
                .get("runtimeSettings")
                .and_then(|settings| settings.get("externalSession"))
                .and_then(Value::as_bool)
                != Some(true)
        {
            return Err(DomainStateError::bad_request(
                "External imports must be stopped history records.",
            ));
        }
        let project_id = read_unvalidated_project_lookup_id(params);
        let project = self.get_project(&project_id)?.ok_or_else(|| {
            DomainStateError::not_found("External session project does not exist.")
        })?;
        self.insert_session_for_project(&project, params, false)
    }

    /// CDXC:ChatImport 2026-12-03 WHY:
    /// A read-only imported chat goes into its project even when that folder is gone (the user's missing-folders toggle), so the launch-time folder check that `create_session` runs is skipped, as it is for outside-chat history. It never starts an agent: waking it is refused (zmx/provider.rs).
    pub(crate) fn import_read_only_chat_session(
        &self,
        params: &Map<String, Value>,
    ) -> DomainResult<Value> {
        if params
            .get("runtimeSettings")
            .and_then(|settings| settings.get(crate::chat_import::READ_ONLY_KEY))
            .and_then(Value::as_bool)
            != Some(true)
        {
            return Err(DomainStateError::bad_request(
                "Only read-only imported chats skip the folder check.",
            ));
        }
        let project_id = read_unvalidated_project_lookup_id(params);
        let project = self.get_project(&project_id)?.ok_or_else(|| {
            DomainStateError::not_found("The imported chat's project does not exist.")
        })?;
        self.insert_session_for_project(&project, params, false)
    }

    fn insert_session_for_project(
        &self,
        project: &Value,
        params: &Map<String, Value>,
        create_agent_session: bool,
    ) -> DomainResult<Value> {
        let project_id = read_string_field(project, "projectId")?;
        let timestamp = now_iso();
        let normalized_params = if create_agent_session {
            normalize_create_agent_session_params(params)
        } else {
            params.clone()
        };
        let normalized_params = with_launch_folder(project, normalized_params);
        // Allocate a globally-unique `Gxxxx` session ID, insert into `sessions`, and record
        // `id_allocations` inside one short `BEGIN IMMEDIATE` write transaction (reusing any
        // caller-owned transaction) so concurrent session creates across connections or processes
        // can never collide on `sessionId` (within or across projects).
        let (session_id, session) = crate::coordinators::in_write_transaction(self.db, |db| {
            let tx_repo = DomainRepository::new(db, self.server_id.as_str());
            for _ in 0..MAX_ID_GENERATION_ATTEMPTS {
                let candidate_id = tx_repo.create_unique_session_id(&project_id)?;
                let candidate = normalize_session_input(
                    &self.server_id,
                    &project_id,
                    &candidate_id,
                    &timestamp,
                    &normalized_params,
                )?;
                if insert_session_row(db, &candidate)? {
                    tx_repo.record_id_allocation(
                        "session",
                        &project_id,
                        &candidate_id,
                        &timestamp,
                    )?;
                    if crate::agents::session_is_draft(&candidate) {
                        crate::new_chat_openers::begin(db, &project_id, &candidate_id)?;
                    }
                    return Ok((candidate_id, candidate));
                }
            }
            Err(DomainStateError::bad_request(
                "Unable to generate a unique gxserver session ID.",
            ))
        })?;
        note_sessions_written();
        let is_stopped_external_import = session
            .pointer("/runtimeSettings/externalSession")
            .and_then(Value::as_bool)
            == Some(true)
            && session.get("lifecycleState").and_then(Value::as_str) == Some("stopped");
        // A session created on a known conversation (a fork, a restore, a resume) starts with it.
        // External history imports (discovered in bulk by `/api/listPreviousSessions`) are stopped
        // historical snapshots rather than live identity transitions, so skip logging them here
        // just like telemetry below skips them.
        if !is_stopped_external_import {
            crate::session_identity_log::log_identity_change(
                &self.server_id,
                &project_id,
                &session_id,
                read_optional_text(session.get("agentId")).as_deref(),
                &crate::session_identity_log::StoredIdentity::default(),
                &crate::session_identity_log::StoredIdentity::of_session(&session),
            );
        }
        /*
        CDXC:Telemetry 2026-08-26:
        The one INSERT INTO sessions in the crate, so every route that creates a
        session — chat, terminal, worktree, fork, board worker, automation —
        counts exactly once here, with no per-caller instrumentation to keep in
        sync.

        Only AGENT sessions are reported. A plain terminal has no `agentId`, and
        emitting those as `custom` would swamp the agent-CLI distribution this
        event exists to measure with rows that carry no agent at all. Unknown
        (user-authored) agent ids are resolved by the executable of their base
        command inside the emitter, so the id itself never leaves the machine.
        */
        if read_optional_text(session.get("agentId")).is_some() && !is_stopped_external_import {
            crate::telemetry::session_started(&session);
        }
        Ok(session)
    }

    /// Gives out an id for a session whose row comes later ([`Self::insert_kept_session`]). Nothing else gets it. In the caller's transaction.
    /// `wanted` is the one it has to be, refused when it isn't free.
    pub(crate) fn keep_session_id(
        &self,
        project_id: &str,
        wanted: Option<&str>,
    ) -> DomainResult<String> {
        let session_id = match wanted {
            None => self.create_unique_session_id(project_id)?,
            Some(id) => {
                // It came from another computer, and names a folder here.
                if !crate::ids::is_gxserver_session_id(id) {
                    return Err(DomainStateError::bad_request("That is no session's id."));
                }
                let given_out = self.given_out_session_ids(project_id)?.contains(id);
                if given_out || self.session_id_in_use(id)? {
                    return Err(DomainStateError::bad_request(
                        "That session's id belongs to another one on this computer.",
                    ));
                }
                id.to_string()
            }
        };
        self.record_id_allocation("session", project_id, &session_id, &now_iso())?;
        Ok(session_id)
    }

    /// The row a session gets under an id that was kept for it, not stored yet.
    pub(crate) fn kept_session_row(
        &self,
        project: &Value,
        params: &Map<String, Value>,
        session_id: &str,
    ) -> DomainResult<Value> {
        validate_project_path_for_session(project)?;
        normalize_session_input(
            &self.server_id,
            &read_string_field(project, "projectId")?,
            session_id,
            &now_iso(),
            &with_launch_folder(project, params.clone()),
        )
    }

    /// Stores that row, in the caller's transaction. It isn't counted as a session started: it is
    /// one that came from another computer (coordinator_move/arriving.rs).
    pub(crate) fn insert_kept_session(&self, row: &Value) -> DomainResult<()> {
        if !insert_session_row(self.db, row)? {
            return Err(DomainStateError::bad_request(
                "That session is on this computer already.",
            ));
        }
        note_sessions_written();
        Ok(())
    }

    pub(crate) fn create_session_transactional(
        &self,
        params: &Map<String, Value>,
        create_agent_session: bool,
    ) -> DomainResult<Value> {
        if let Some(project_id) = params.get("projectId").and_then(Value::as_str) {
            crate::project_folder_move::refuse_if_moving(
                project_id,
                params.get("cwd").and_then(Value::as_str),
            )?;
        }
        /*
        The atomic workspace-terminal endpoint must not expose a session row
        unless its never-reused id allocation is durable too. Keep ordinary
        createSession callers unchanged; this endpoint-scoped wrapper runs the
        existing normalization and writes on one SQLite transaction and only
        returns the allocated identity after commit succeeds. Acquire SQLite's
        writer reservation before reading candidate ids so a concurrent writer
        cannot invalidate this connection's WAL snapshot between allocation
        reads and inserts.
        */
        let _sessions_guard = SessionsWriteGuard::new();
        let transaction = Transaction::new_unchecked(self.db, TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        let repository = DomainRepository::new(&transaction, self.server_id.as_str());
        let session = repository.create_session(params, create_agent_session)?;
        transaction.commit().map_err(sql_error)?;
        drop(_sessions_guard);
        Ok(session)
    }

    pub fn update_session(&self, params: &Map<String, Value>) -> DomainResult<Value> {
        self.update_session_inner(params, false)
    }

    pub fn update_session_for_lifecycle(&self, params: &Map<String, Value>) -> DomainResult<Value> {
        self.update_session_inner(params, true)
    }

    /// CDXC:Sessions 2026-09-26 WHY: The update reads the whole row and writes the whole row back, so two calls that overlap on separate connections lose one write: Park with a tag sends the tag and the park as two concurrent `/api/updateSession` calls, and when the tag call read before the park landed it wrote `isParked = 0` straight back, so the row popped back unparked. Take SQLite's writer reservation before the read so overlapping updates queue and each merges onto the other's result; a caller already inside a transaction owns its own atomicity.
    fn update_session_inner(
        &self,
        params: &Map<String, Value>,
        allow_stopped_lifecycle_revive: bool,
    ) -> DomainResult<Value> {
        if !self.db.is_autocommit() {
            return self.update_session_row(params, allow_stopped_lifecycle_revive);
        }
        let _sessions_guard = SessionsWriteGuard::new();
        let transaction = Transaction::new_unchecked(self.db, TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        let session = DomainRepository::new(&transaction, self.server_id.as_str())
            .update_session_row(params, allow_stopped_lifecycle_revive)?;
        transaction.commit().map_err(sql_error)?;
        drop(_sessions_guard);
        Ok(session)
    }

    fn update_session_row(
        &self,
        params: &Map<String, Value>,
        allow_stopped_lifecycle_revive: bool,
    ) -> DomainResult<Value> {
        let project_id = read_unvalidated_project_lookup_id(params);
        let session_id = read_unvalidated_session_lookup_id(params);
        let current = self.get_session(&project_id, &session_id)?.ok_or_else(|| {
            DomainStateError::not_found(format!(
                "Session {project_id}/{session_id} does not exist."
            ))
        })?;
        if !allow_stopped_lifecycle_revive {
            reject_stopped_session_revive(&current, params, "update-session")?;
        }
        let updated_at = now_iso();
        let was_pinned = current.get("isPinned").and_then(Value::as_bool) == Some(true);
        let identity_before = crate::session_identity_log::StoredIdentity::of_session(&current);
        let previous = current.clone();
        let mut session = merge_session_update(&self.server_id, current, &updated_at, params)?;
        super::session_manual_order::lift_on_first_message(
            &previous,
            &mut session,
            params,
            &updated_at,
        );
        if !was_pinned
            && session.get("isPinned").and_then(Value::as_bool) == Some(true)
            && !params.contains_key("sidebarOrder")
        {
            let order = self.next_pinned_sidebar_order(&project_id, &session_id)?;
            if let Some(object) = session.as_object_mut() {
                object.insert("sidebarOrder".to_string(), Value::from(order));
            }
        }
        super::session_columns::write_changed_columns(self.db, &session_column_values(&session)?)
            .map_err(sql_error)?;
        note_sessions_written();
        crate::joined_chat::registry::note_session(&session);
        // CDXC:SessionIdentity 2026-11-05: every identity change reaches SQLite here or at the
        // INSERT below; see server/src/session_identity_log.rs.
        crate::session_identity_log::log_identity_change(
            &self.server_id,
            &project_id,
            &session_id,
            read_optional_text(session.get("agentId")).as_deref(),
            &identity_before,
            &crate::session_identity_log::StoredIdentity::of_session(&session),
        );
        Ok(session)
    }

    /// CDXC:Sessions 2026-09-29 DECISION: User: "when i pin a session in the sidebar of the gpui app make sure we pin it to the bottom of the pinned list not the top". Pinned rows keep the order `sidebarOrder` gives them, so a newly pinned session takes the slot after the last pinned one. A sibling without a saved order (any sort mode but Manual) sorts after every numbered one, so those siblings are numbered in their current order first; otherwise the new row would jump above them.
    fn next_pinned_sidebar_order(&self, project_id: &str, session_id: &str) -> DomainResult<i64> {
        let mut pinned: Vec<Value> = self
            .list_sessions(Some(project_id))?
            .into_iter()
            .filter(|other| {
                other.get("isPinned").and_then(Value::as_bool) == Some(true)
                    && other.get("sessionId").and_then(Value::as_str) != Some(session_id)
            })
            .collect();
        pinned.sort_by_cached_key(crate::presentation::session_attributes::session_sort_key);
        let has_unordered = pinned
            .iter()
            .any(|other| other.get("sidebarOrder").and_then(Value::as_f64).is_none());
        if !has_unordered {
            let max = pinned
                .iter()
                .filter_map(|other| other.get("sidebarOrder").and_then(Value::as_f64))
                .fold(0.0_f64, f64::max);
            return Ok(max.floor() as i64 + 1000);
        }
        for (index, other) in pinned.iter().enumerate() {
            if let Some(other_id) = other.get("sessionId").and_then(Value::as_str) {
                self.db
                    .execute(
                        "UPDATE sessions SET sidebarOrder = ?3 WHERE projectId = ?1 AND sessionId = ?2",
                        params![project_id, other_id, ((index + 1) * 1000) as i64],
                    )
                    .map_err(sql_error)?;
            }
        }
        Ok(((pinned.len() + 1) * 1000) as i64)
    }

    pub fn update_session_order(&self, params: &Map<String, Value>) -> DomainResult<Vec<Value>> {
        let _sessions_guard = SessionsWriteGuard::new();
        let tx = Transaction::new_unchecked(self.db, TransactionBehavior::Immediate)
            .map_err(sql_error)?;
        let sessions = self.update_session_order_in_transaction(params, |_, _| Ok(()))?;
        tx.commit().map_err(sql_error)?;
        drop(_sessions_guard);
        Ok(sessions)
    }
    pub(crate) fn update_session_order_in_transaction(
        &self,
        params: &Map<String, Value>,
        mut changed: impl FnMut(&str, &str) -> DomainResult<()>,
    ) -> DomainResult<Vec<Value>> {
        debug_assert!(!self.db.is_autocommit());
        let project_id = read_project_id(params)?;
        if self
            .get_project_without_session_history(&project_id)?
            .is_none()
        {
            return Err(DomainStateError::not_found(format!(
                "Project {project_id} does not exist."
            )));
        }
        let session_ids = normalize_session_order_ids(params.get("sessionIds"))?;
        let updated_at = now_iso();
        /*
        CDXC:Sessions 2026-06-22-05:50:
        updateSessionOrder is one manual sidebar-order write in TypeScript gxserver. If a later session ID is missing or SQLite rejects a row, earlier sidebarOrder and updatedAt writes must roll back instead of leaving a partially reordered sidebar.
        */
        let mut sessions = Vec::new();
        for (index, session_id) in session_ids.iter().enumerate() {
            let current = self.get_session(&project_id, session_id)?.ok_or_else(|| {
                DomainStateError::not_found(format!(
                    "Session {project_id}/{session_id} does not exist."
                ))
            })?;
            let sidebar_order = ((index + 1) * 1000) as i64;
            if current["sidebarOrder"].as_f64() == Some(sidebar_order as f64) {
                sessions.push(current);
                continue;
            }
            let mut update = Map::new();
            update.insert("projectId".to_string(), Value::String(project_id.clone()));
            update.insert("sessionId".to_string(), Value::String(session_id.clone()));
            update.insert(
                "sidebarOrder".to_string(),
                Value::Number(serde_json::Number::from(sidebar_order)),
            );
            let session = merge_session_update(&self.server_id, current, &updated_at, &update)?;
            self.db
                    .execute(
                        "UPDATE sessions SET updatedAt = ?3, sidebarOrder = ?4 WHERE projectId = ?1 AND sessionId = ?2",
                        params![project_id, session_id, updated_at, sidebar_order],
                    )
                    .map_err(sql_error)?;
            changed(&project_id, session_id)?;
            sessions.push(session);
        }
        Ok(sessions)
    }

    /*
    CDXC:StateSync 2026-07-29-00:00:
    Settle/snooze is written through this narrow statement instead of
    `update_session` so the guarded lifecycle RPCs stay the only way to change
    it: a generic `/api/updateSession` body can never smuggle a settle past the
    working/attention guards, and a lifecycle write can never disturb title,
    provider state, or launch settings that another agent is mutating
    concurrently.
    */
    pub fn write_session_lifecycle(
        &self,
        project_id: &str,
        session_id: &str,
        lifecycle: &SessionLifecycleFields,
        updated_at: &str,
    ) -> DomainResult<Value> {
        if self.get_session(project_id, session_id)?.is_none() {
            return Err(DomainStateError::not_found(format!(
                "Session {project_id}/{session_id} does not exist."
            )));
        }
        self.db
            .execute(
                r#"
                UPDATE sessions SET
                  updatedAt = ?3,
                  settledAt = ?4,
                  settledOverride = ?5,
                  settledOverrideAt = ?6,
                  snoozedAt = ?7,
                  snoozedUntil = ?8
                WHERE projectId = ?1 AND sessionId = ?2
                "#,
                params![
                    project_id,
                    session_id,
                    updated_at,
                    lifecycle.settled_at,
                    normalize_settled_override(lifecycle.settled_override.as_deref()),
                    lifecycle.settled_override_at,
                    lifecycle.snoozed_at,
                    lifecycle.snoozed_until,
                ],
            )
            .map_err(sql_error)?;
        note_sessions_written();
        self.get_session(project_id, session_id)?.ok_or_else(|| {
            DomainStateError::corrupt_state(format!(
                "Session {project_id}/{session_id} vanished during a lifecycle write."
            ))
        })
    }

    pub fn list_sessions(&self, project_id: Option<&str>) -> DomainResult<Vec<Value>> {
        let rows = if let Some(project_id) = project_id {
            let mut statement = self
                .db
                .prepare(
                    "SELECT * FROM sessions WHERE projectId = ?1 ORDER BY updatedAt DESC, sessionId ASC",
                )
                .map_err(sql_error)?;
            let rows = statement
                .query_map([project_id], session_row_from_sql)
                .map_err(sql_error)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(sql_error)?;
            rows
        } else {
            let mut statement = self
                .db
                .prepare(
                    "SELECT * FROM sessions ORDER BY updatedAt DESC, projectId ASC, sessionId ASC",
                )
                .map_err(sql_error)?;
            let rows = statement
                .query_map([], session_row_from_sql)
                .map_err(sql_error)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(sql_error)?;
            rows
        };
        rows.into_iter()
            .map(|row| session_from_row(&self.server_id, row))
            .collect()
    }

    /*
    CDXC:StateSync 2026-09-01:
    `list_sessions` hydrates all thirty session fields and parses six JSON
    columns per row, which is hundreds of milliseconds on a registry with a few
    thousand rows. Callers that consume a narrow slice of the row get their own
    statement instead, so a hot path never pays for the columns it ignores.
    */

    /// The rows `SessionForkFamilies::build` reads: fork/restore edges plus
    /// just enough lifecycle to tell an active row from a closed one. Every key
    /// carries exactly the value `session_from_row` would have produced for it,
    /// so family derivation is identical to the full-list version.
    ///
    /// CDXC:SessionFork 2026-09-11 WHY:
    /// Family derivation reads six scalar keys and one array out of three JSON columns, but this statement used to hand back the whole columns and parse every object into serde maps, on every presentation delta and every snapshot poll.
    /// On a registry with 8,600 stopped rows that parse was the single largest CPU cost of an otherwise idle gxserver.
    /// SQLite's json_extract pulls just those keys in C and leaves the rest of each column unparsed; the `json_type` guards keep the exact `Value::as_str` / `as_array` semantics the family reader applies to a fully hydrated row.
    pub fn list_session_fork_rows(&self) -> DomainResult<Vec<Value>> {
        self.map_session_fork_rows(|row| row)
    }

    /// `list_session_fork_rows` with each row handed to `map` as soon as it is built, so a caller
    /// that keeps only a few facts per row never holds the whole registry's rows at once.
    ///
    /// CDXC:SessionFork 2026-10-23 WHY:
    /// The fork-family build held one JSON object per session row, about 45 MB for 10,900 rows, while it ran; the cache reads the same rows through `SessionForkFacts`, so only those small facts outlive each row.
    pub fn map_session_fork_rows<T>(
        &self,
        mut map: impl FnMut(Value) -> T,
    ) -> DomainResult<Vec<T>> {
        let mut statement = self
            .db
            .prepare_cached(&format!(
                "SELECT {SESSION_FORK_COLUMNS} FROM sessions ORDER BY updatedAt DESC, projectId ASC, sessionId ASC"
            ))
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], SessionForkRow::from_sql)
            .map_err(sql_error)?;
        let mut mapped = Vec::new();
        for row in rows {
            mapped.push(map(session_fork_row_value(
                &self.server_id,
                row.map_err(sql_error)?,
            )?));
        }
        Ok(mapped)
    }

    /// Project id, session id and `updatedAt` of every session changed at or after `since`, newest
    /// first: what the Library's slow run reads (library/old_files.rs), without hydrating a row.
    pub(crate) fn sessions_changed_since(
        &self,
        since: &str,
    ) -> DomainResult<Vec<(String, String, String)>> {
        self.db
            .prepare_cached(
                "SELECT projectId, sessionId, updatedAt FROM sessions
                 WHERE updatedAt >= ?1 ORDER BY updatedAt DESC, sessionId ASC",
            )
            .map_err(sql_error)?
            .query_map([since], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)
    }

    /// Full session rows whose `runtimeSettings.<key>` is a JSON object, in `list_sessions`
    /// order: the rows a `session.pointer("/runtimeSettings/<key>").and_then(Value::as_object)`
    /// filter over the whole registry keeps, with the test run in SQLite so only those rows are
    /// hydrated. `key` is a plain identifier.
    pub fn list_sessions_with_runtime_object(&self, key: &str) -> DomainResult<Vec<Value>> {
        let mut statement = self
            .db
            .prepare_cached(
                "SELECT * FROM sessions WHERE json_type(runtimeSettingsJson, ?1) = 'object' ORDER BY updatedAt DESC, projectId ASC, sessionId ASC",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map([format!("$.{key}")], session_row_from_sql)
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows.into_iter()
            .map(|row| session_from_row(&self.server_id, row))
            .collect()
    }

    /// Every row's `lifecycleState`, `agentId`, string `runtimeSettings.agentCommand`, and
    /// effective Native-mode flag (`nonCliMode` else `acpMode`), read without hydrating any row.
    pub fn list_session_agent_facts(&self) -> DomainResult<Vec<SessionAgentFacts>> {
        let mut statement = self
            .db
            .prepare_cached(
                r#"
                SELECT lifecycleState, agentId,
                       CASE WHEN json_type(runtimeSettingsJson, '$.agentCommand') = 'text'
                            THEN json_extract(runtimeSettingsJson, '$.agentCommand') END,
                       CASE WHEN json_type(runtimeSettingsJson, '$.nonCliMode') IN ('true', 'false')
                            THEN json_type(runtimeSettingsJson, '$.nonCliMode') = 'true'
                            ELSE json_type(runtimeSettingsJson, '$.acpMode') = 'true'
                       END
                FROM sessions
                "#,
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok(SessionAgentFacts {
                    lifecycle_state: row.get(0)?,
                    agent_id: row.get(1)?,
                    agent_command: row.get(2)?,
                    is_non_cli: row.get::<_, Option<bool>>(3)?.unwrap_or(false),
                })
            })
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        Ok(rows)
    }

    /// Every agent conversation id the registry records, stopped rows included: each row's
    /// `runtimeSettings.agentSessionId` and the strings in its
    /// `runtimeSettings.previousAgentSessionIds`, exactly the values a hydrated row's
    /// `Value::as_str` / `as_array` reads would give. SQLite pulls the two keys out of the JSON
    /// column, so no row is hydrated.
    pub fn list_recorded_agent_session_ids(&self) -> DomainResult<Vec<String>> {
        self.agent_session_ids(
            r#"
                SELECT CASE WHEN json_type(runtimeSettingsJson, '$.agentSessionId') = 'text'
                            THEN json_extract(runtimeSettingsJson, '$.agentSessionId') END,
                       CASE WHEN json_type(runtimeSettingsJson, '$.previousAgentSessionIds') = 'array'
                            THEN json_extract(runtimeSettingsJson, '$.previousAgentSessionIds') END
                FROM sessions
                "#,
        )
    }

    /// [`Self::list_recorded_agent_session_ids`] without the conversations imported from outside
    /// Ghostex (`runtimeSettings.externalSession`): the chats Ghostex started, which are all the
    /// history Ghostex reads while Read chats from outside Ghostex is off
    /// (crate::agent_data_access).
    pub fn list_ghostex_started_agent_session_ids(&self) -> DomainResult<Vec<String>> {
        self.agent_session_ids(
            r#"
                SELECT CASE WHEN json_type(runtimeSettingsJson, '$.agentSessionId') = 'text'
                            THEN json_extract(runtimeSettingsJson, '$.agentSessionId') END,
                       CASE WHEN json_type(runtimeSettingsJson, '$.previousAgentSessionIds') = 'array'
                            THEN json_extract(runtimeSettingsJson, '$.previousAgentSessionIds') END
                FROM sessions
                WHERE json_type(runtimeSettingsJson, '$.externalSession') IS NOT 'true'
                "#,
        )
    }

    fn agent_session_ids(&self, query: &str) -> DomainResult<Vec<String>> {
        let mut statement = self.db.prepare_cached(query).map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            })
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        let mut ids = Vec::new();
        for (current, previous) in rows {
            ids.extend(current);
            let Some(previous) = previous else {
                continue;
            };
            let Value::Array(items) = serde_json::from_str(&previous).map_err(|error| {
                DomainStateError::corrupt_state(format!(
                    "Corrupt previousAgentSessionIds in a session row: {error}"
                ))
            })?
            else {
                continue;
            };
            ids.extend(items.into_iter().filter_map(|item| match item {
                Value::String(id) => Some(id),
                _ => None,
            }));
        }
        Ok(ids)
    }

    /// `list_sessions` narrowed to the rows a presentation snapshot can
    /// publish: every row that is not durably `stopped`, plus the stopped rows
    /// `should_include_presentation_session` keeps (pinned, parked, favorite,
    /// or tagged). The SQL predicate is a superset of that in-memory check,
    /// which still runs on the result, so a snapshot built from this list is
    /// identical to one built from the full registry.
    ///
    /// CDXC:StateSync 2026-09-11 WHY:
    /// The snapshot poll and the presentation subscribe hydrated every row of the registry on each call and then discarded all but the pinned stopped ones; with 8,600 stopped rows next to 190 live ones that was a third of an idle gxserver's CPU.
    /// Fork families are not derived from this list; they need the whole registry and come from `list_session_fork_rows`.
    /// SEE-ALSO: `select_presentation_sessions` in presentation/session_projection.rs, `should_include_presentation_session` in presentation/session_attributes.rs.
    ///
    /// CDXC:StateSync 2026-10-23 WHY:
    /// The one `OR` across five columns could use no index, so this still read every row. The two
    /// halves are disjoint (the `lifecycleState` CHECK allows five values), so they are listed
    /// separately: live rows through `idx_sessions_lifecycle_updated`, kept stopped rows through the
    /// partial `idx_sessions_presentation_kept`, whose `WHERE` the second half repeats word for word
    /// so SQLite can use it. The `+` keeps the planner off the lifecycle index for `stopped`, which
    /// would visit all 10,000+ stopped rows.
    pub fn list_presentation_sessions(&self) -> DomainResult<Vec<Value>> {
        if let Some(sessions) = self.kept_sessions(Listed::Presented) {
            return sessions;
        }
        let mut statement = self
            .db
            .prepare_cached(
                r#"
                SELECT * FROM sessions
                WHERE lifecycleState IN ('running', 'sleeping', 'missing', 'unknown')
                UNION ALL
                SELECT * FROM sessions
                WHERE +lifecycleState = 'stopped'
                  AND (isPinned = 1 OR isParked = 1 OR isFavorite = 1 OR (sessionTag IS NOT NULL AND sessionTag <> ''))
                ORDER BY updatedAt DESC, projectId ASC, sessionId ASC
                "#,
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], session_row_from_sql)
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows.into_iter()
            .map(|row| session_from_row(&self.server_id, row))
            .collect()
    }

    /// `list_presentation_sessions` narrowed to `keys` (project id, session id): the same rows the
    /// full list holds for those sessions, read by key instead of listing the whole registry.
    pub fn list_presentation_sessions_for(
        &self,
        keys: &[(String, String)],
    ) -> DomainResult<Vec<Value>> {
        let mut statement = self
            .db
            .prepare_cached(
                r#"
                SELECT * FROM sessions
                WHERE projectId = ?1 AND sessionId = ?2
                  AND (lifecycleState IN ('running', 'sleeping', 'missing', 'unknown')
                    OR (lifecycleState = 'stopped'
                      AND (isPinned = 1 OR isParked = 1 OR isFavorite = 1
                        OR (sessionTag IS NOT NULL AND sessionTag <> ''))))
                "#,
            )
            .map_err(sql_error)?;
        let mut sessions = Vec::with_capacity(keys.len());
        for (project_id, session_id) in keys {
            let rows = statement
                .query_map([project_id, session_id], session_row_from_sql)
                .map_err(sql_error)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(sql_error)?;
            for row in rows {
                sessions.push(session_from_row(&self.server_id, row)?);
            }
        }
        // The full list's order (`ORDER BY updatedAt DESC, projectId, sessionId`), so a reader that
        // ranks rows by their place sees them as it would in the whole list.
        let text = |session: &Value, key: &str| {
            session
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        sessions.sort_by(|a, b| {
            text(b, "updatedAt")
                .cmp(&text(a, "updatedAt"))
                .then_with(|| text(a, "projectId").cmp(&text(b, "projectId")))
                .then_with(|| text(a, "sessionId").cmp(&text(b, "sessionId")))
        });
        Ok(sessions)
    }

    /// `list_sessions` narrowed to rows that are not durably `stopped`, i.e.
    /// `running`, `sleeping`, `missing`, and `unknown`.
    ///
    /// The `missing`/`unknown` rows have to stay: presentation's
    /// `effective_lifecycle_state` promotes any non-`stopped` row whose
    /// `providerState` says `exists` to `running`, so dropping them here would
    /// hide live sessions. A `stopped` row, by contrast, can never be active —
    /// that same promotion explicitly refuses to override `stopped` — so this
    /// is a lossless narrowing for every active-only caller.
    ///
    /// The column is `TEXT NOT NULL CHECK (lifecycleState IN ('running',
    /// 'sleeping', 'stopped', 'missing', 'unknown'))`, and hydration passes
    /// each of those five values through unchanged, so the SQL predicate and
    /// an in-memory `lifecycleState != "stopped"` filter select the same rows.
    /// The predicate names the four other states rather than `<> 'stopped'`
    /// so `idx_sessions_lifecycle_updated` can serve it.
    pub fn list_sessions_excluding_stopped(
        &self,
        project_id: Option<&str>,
    ) -> DomainResult<Vec<Value>> {
        if project_id.is_none() {
            if let Some(sessions) = self.kept_sessions(Listed::Live) {
                return sessions;
            }
        }
        let rows = if let Some(project_id) = project_id {
            let mut statement = self
                .db
                .prepare_cached(
                    "SELECT * FROM sessions WHERE projectId = ?1 AND lifecycleState IN ('running', 'sleeping', 'missing', 'unknown') ORDER BY updatedAt DESC, sessionId ASC",
                )
                .map_err(sql_error)?;
            let rows = statement
                .query_map([project_id], session_row_from_sql)
                .map_err(sql_error)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(sql_error)?;
            rows
        } else {
            let mut statement = self
                .db
                .prepare_cached(
                    "SELECT * FROM sessions WHERE lifecycleState IN ('running', 'sleeping', 'missing', 'unknown') ORDER BY updatedAt DESC, projectId ASC, sessionId ASC",
                )
                .map_err(sql_error)?;
            let rows = statement
                .query_map([], session_row_from_sql)
                .map_err(sql_error)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(sql_error)?;
            rows
        };
        rows.into_iter()
            .map(|row| session_from_row(&self.server_id, row))
            .collect()
    }

    /// The `(projectId, sessionId)` pairs of every session row that is not durably `stopped`
    /// (`running`, `sleeping`, `missing`, `unknown`), without hydrating any session row.
    pub fn list_open_session_keys(&self) -> DomainResult<Vec<(String, String)>> {
        let mut statement = self
            .db
            .prepare_cached(
                "SELECT projectId, sessionId FROM sessions WHERE lifecycleState IN ('running', 'sleeping', 'missing', 'unknown')",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        Ok(rows)
    }

    /// One ordered read for the selected projects, including missing and unknown rows.
    pub(crate) fn open_sessions_by_project(
        &self,
        ids: &[&str],
    ) -> DomainResult<std::collections::HashMap<String, Vec<Value>>> {
        let mut grouped = std::collections::HashMap::<String, Vec<Value>>::new();
        if ids.is_empty() {
            return Ok(grouped);
        }
        let mut stmt = self.db.prepare_cached(
            "SELECT * FROM sessions WHERE projectId IN (SELECT value FROM json_each(?1))
             AND lifecycleState IN ('running','sleeping','missing','unknown') ORDER BY projectId, updatedAt DESC, sessionId",
        ).map_err(sql_error)?;
        let rows = stmt
            .query_map([serde_json::json!(ids).to_string()], session_row_from_sql)
            .map_err(sql_error)?;
        for row in rows {
            let row = session_from_row(&self.server_id, row.map_err(sql_error)?)?;
            if let Some(id) = row["projectId"].as_str() {
                grouped.entry(id.to_owned()).or_default().push(row);
            }
        }
        Ok(grouped)
    }

    /// Full session rows narrowed to one durable `lifecycleState`. The stored
    /// column and the hydrated field agree for every recognized state, so this
    /// selects exactly the rows a caller's in-memory `lifecycleState` filter
    /// would have kept.
    pub fn list_sessions_with_lifecycle_state(
        &self,
        lifecycle_state: &str,
    ) -> DomainResult<Vec<Value>> {
        if lifecycle_state == "running" {
            return Ok(self.running_sessions()?.as_ref().clone());
        }
        self.read_sessions_with_lifecycle_state(lifecycle_state)
    }

    /// The `running` sessions as `list_sessions_with_lifecycle_state("running")` lists them,
    /// shared: the same list as last time while none of their rows was written.
    ///
    /// CDXC:SessionStatus 2026-12-27 WHY:
    /// Seven background loops (title sync every 1 s, async questions 2 s, self-heal 3 s, fleet status 5 s, stall and open questions 10 s, hookless activity 2 s) ask for this list, and parsing every running row's JSON for each was much of gxserver's CPU. The parsed chats come from `kept_session`, so a change to any column of a running row, or a row starting or stopping, is seen on the next call.
    pub fn running_sessions(&self) -> DomainResult<std::sync::Arc<Vec<Value>>> {
        use std::sync::{Arc, Mutex};
        /// The chats the list was made of, and the list.
        type Made = (Vec<Arc<Value>>, Arc<Vec<Value>>);
        static LAST: Mutex<Option<Made>> = Mutex::new(None);
        let Some(chats) = list_kept_sessions(self.db, &self.server_id, Listed::Running) else {
            return self
                .read_sessions_with_lifecycle_state("running")
                .map(Arc::new);
        };
        let chats = chats?;
        let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((made_of, list)) = last.as_ref() {
            if made_of.len() == chats.len()
                && made_of.iter().zip(&chats).all(|(a, b)| Arc::ptr_eq(a, b))
            {
                return Ok(Arc::clone(list));
            }
        }
        let list = Arc::new(chats.iter().map(|chat| chat.as_ref().clone()).collect());
        *last = Some((chats, Arc::clone(&list)));
        Ok(list)
    }

    /// A list from the chats kept in memory; `None` when it has to be read here.
    fn kept_sessions(&self, listed: Listed) -> Option<DomainResult<Vec<Value>>> {
        let sessions = list_kept_sessions(self.db, &self.server_id, listed)?;
        Some(sessions.map(|sessions| {
            sessions
                .iter()
                .map(|session| session.as_ref().clone())
                .collect()
        }))
    }

    fn read_sessions_with_lifecycle_state(
        &self,
        lifecycle_state: &str,
    ) -> DomainResult<Vec<Value>> {
        let mut statement = self
            .db
            .prepare_cached(
                "SELECT * FROM sessions WHERE lifecycleState = ?1 ORDER BY updatedAt DESC, projectId ASC, sessionId ASC",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map([lifecycle_state], session_row_from_sql)
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows.into_iter()
            .map(|row| session_from_row(&self.server_id, row))
            .collect()
    }

    /// Whether a `running` session's trimmed `agentId` is `agent_id`: the rows a
    /// `list_sessions_with_lifecycle_state("running")` caller keeps with
    /// `read_session_text(session, "agentId") == Some(agent_id)`.
    pub fn has_running_session_with_agent(&self, agent_id: &str) -> DomainResult<bool> {
        let chats = super::session_marks::session_marks(self.db).map_err(sql_error)?;
        Ok(chats.iter().any(|chat| {
            chat.lifecycle == "running" && chat.agent_id.as_deref().map(str::trim) == Some(agent_id)
        }))
    }

    /// Cached in-memory keys of OpenCode / Neon Hub sessions from `session_marks`:
    /// `(running_or_sleeping, all_opencode)`. Lets the OpenCode mirror refresher exit early on
    /// computers without OpenCode and avoid hydrating non-OpenCode sessions.
    pub fn opencode_session_keys(
        &self,
    ) -> DomainResult<(
        std::collections::HashSet<(String, String)>,
        std::collections::HashSet<(String, String)>,
    )> {
        let chats = super::session_marks::session_marks(self.db).map_err(sql_error)?;
        let mut live = std::collections::HashSet::new();
        let mut all = std::collections::HashSet::new();
        for chat in chats.iter() {
            let Some(agent_id) = chat.agent_id.as_deref().map(str::trim) else {
                continue;
            };
            if !crate::opencode_turn_activity::runs_opencode(agent_id) {
                continue;
            }
            let key = (chat.project_id.clone(), chat.session_id.clone());
            if matches!(chat.lifecycle.as_str(), "running" | "sleeping") {
                live.insert(key.clone());
            }
            all.insert(key);
        }
        Ok((live, all))
    }

    /// Full session rows whose recorded agent conversation is `agent_session_id`, in `list_sessions` order.
    ///
    /// CDXC:PromptSearch 2026-09-21 WHY:
    /// Opening a Find result only needs the rows that own one conversation, but it used to hydrate every row through `list_sessions`. On a registry with 9,000 stopped rows that was most of a second between Enter and the modal closing; the JSON filter runs in SQLite and hydrates the handful of rows that match.
    pub fn list_sessions_with_agent_session_id(
        &self,
        agent_session_id: &str,
    ) -> DomainResult<Vec<Value>> {
        let mut statement = self
            .db
            .prepare(
                "SELECT * FROM sessions WHERE json_extract(runtimeSettingsJson, '$.agentSessionId') = ?1 ORDER BY updatedAt DESC, projectId ASC, sessionId ASC",
            )
            .map_err(sql_error)?;
        let rows = statement
            .query_map([agent_session_id], session_row_from_sql)
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows.into_iter()
            .map(|row| session_from_row(&self.server_id, row))
            .collect()
    }

    /// Full session rows whose agent runs in an agentbox box (`runtimeSettings.agentbox.boxName`),
    /// optionally only the running ones. The JSON filter runs in SQLite, so the activity poller's
    /// tick hydrates only box sessions.
    pub fn list_agentbox_sessions(&self, running_only: bool) -> DomainResult<Vec<Value>> {
        let mut statement = self
            .db
            .prepare(if running_only {
                "SELECT * FROM sessions WHERE lifecycleState = 'running' AND json_extract(runtimeSettingsJson, '$.agentbox.boxName') IS NOT NULL ORDER BY updatedAt DESC, projectId ASC, sessionId ASC"
            } else {
                "SELECT * FROM sessions WHERE json_extract(runtimeSettingsJson, '$.agentbox.boxName') IS NOT NULL ORDER BY updatedAt DESC, projectId ASC, sessionId ASC"
            })
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], session_row_from_sql)
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows.into_iter()
            .map(|row| session_from_row(&self.server_id, row))
            .collect()
    }

    pub fn get_session(&self, project_id: &str, session_id: &str) -> DomainResult<Option<Value>> {
        let session = self.get_shared_session(project_id, session_id)?;
        Ok(session.map(std::sync::Arc::unwrap_or_clone))
    }

    /// `get_session` for a caller that only reads it: a chat read lately comes from memory
    /// (`kept_session`), and is not copied.
    pub(crate) fn get_shared_session(
        &self,
        project_id: &str,
        session_id: &str,
    ) -> DomainResult<Option<std::sync::Arc<Value>>> {
        super::kept_session::read_stored_session(self.db, &self.server_id, project_id, session_id)?
            .map(|stored| stored.session)
            .transpose()
    }

    pub fn remove_session(&self, params: &Map<String, Value>) -> DomainResult<Value> {
        let project_id = read_unvalidated_project_lookup_id(params);
        let session_id = read_unvalidated_session_lookup_id(params);
        let current = self.get_session(&project_id, &session_id)?.ok_or_else(|| {
            DomainStateError::not_found(format!(
                "Session {project_id}/{session_id} does not exist."
            ))
        })?;
        crate::coordinator_move::check_removal(self.db, &project_id, Some(&session_id))?;
        self.db
            .execute(
                "DELETE FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
                params![project_id, session_id],
            )
            .map_err(sql_error)?;
        note_sessions_written();
        Ok(current)
    }

    pub fn resolve_create_session_project(
        &self,
        params: &Map<String, Value>,
    ) -> DomainResult<Value> {
        let project_id = params
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if is_gxserver_project_id(project_id) {
            if let Some(project) = self.get_project(project_id)? {
                validate_project_path_for_session(&project)?;
                return Ok(project);
            }
        }

        let project_path_param = params.get("projectPath").filter(|value| !value.is_null());
        let project_path = project_path_param.or_else(|| params.get("cwd"));
        if let Some(path_value) = project_path
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        {
            let normalized_path = normalize_existing_directory_path(
                Some(&Value::String(path_value.to_string())),
                if project_path_param.is_some() {
                    "projectPath"
                } else {
                    "cwd"
                },
            )?;
            if let Some(existing) = self.find_project_by_path(&normalized_path)? {
                return Ok(existing);
            }
            let mut create_params = Map::new();
            create_params.insert(
                "name".to_string(),
                Value::String(
                    read_optional_text(params.get("projectName"))
                        .unwrap_or_else(|| path_basename(&normalized_path)),
                ),
            );
            create_params.insert("path".to_string(), Value::String(normalized_path));
            return self.create_project(&create_params);
        }

        if !project_id.is_empty() && !is_gxserver_project_id(project_id) {
            return Err(DomainStateError::bad_request(format!(
                "Invalid gxserver project ID: {project_id}."
            )));
        }
        if !project_id.is_empty() {
            return Err(DomainStateError::not_found(format!(
                "Project {project_id} does not exist."
            )));
        }
        Err(DomainStateError::bad_request(
            "createSession requires projectId, projectPath, or cwd.",
        ))
    }

    /// CDXC:SessionIdentity 2026-12-23 WHY:
    /// The phone finds a session by its id alone, so a new id must be free in every project here.
    /// Each candidate is looked up, since an import would otherwise load every id on the computer for each session.
    pub(crate) fn create_unique_session_id(&self, project_id: &str) -> DomainResult<String> {
        let given_out = self.given_out_session_ids(project_id)?;
        for _ in 0..MAX_ID_GENERATION_ATTEMPTS {
            let candidate = create_session_id();
            if !given_out.contains(&candidate) && !self.session_id_in_use(&candidate)? {
                return Ok(candidate);
            }
        }
        Err(DomainStateError::bad_request(
            "Unable to generate a unique gxserver session ID.",
        ))
    }

    /// Whether a session in any project has this id (`idx_sessions_session_id`).
    fn session_id_in_use(&self, session_id: &str) -> DomainResult<bool> {
        self.db
            .prepare_cached("SELECT 1 FROM sessions WHERE sessionId = ?1")
            .and_then(|mut statement| statement.exists([session_id]))
            .map_err(sql_error)
    }

    /// Every id this project gave out, also for sessions that are gone.
    fn given_out_session_ids(&self, project_id: &str) -> DomainResult<HashSet<String>> {
        let mut statement = self
            .db
            .prepare("SELECT id FROM id_allocations WHERE kind = 'session' AND parentId = ?1")
            .map_err(sql_error)?;
        let ids = statement
            .query_map([project_id], |row| row.get::<_, String>(0))
            .map_err(sql_error)?
            .collect::<std::result::Result<HashSet<_>, _>>()
            .map_err(sql_error)?;
        Ok(ids)
    }
}

/// What a fork row (`list_session_fork_rows`) reads of a chat's row.
pub(crate) const SESSION_FORK_COLUMNS: &str = "projectId, sessionId, lifecycleState,
    CASE WHEN json_type(providerStateJson, '$.lifecycleState') = 'text'
         THEN json_extract(providerStateJson, '$.lifecycleState') END AS providerLifecycle,
    CASE WHEN json_type(launchSettingsJson, '$.forkedFromSessionId') = 'text'
         THEN json_extract(launchSettingsJson, '$.forkedFromSessionId') END AS launchFork,
    CASE WHEN json_type(runtimeSettingsJson, '$.forkedFromSessionId') = 'text'
         THEN json_extract(runtimeSettingsJson, '$.forkedFromSessionId') END AS runtimeFork,
    CASE WHEN json_type(runtimeSettingsJson, '$.agentSessionId') = 'text'
         THEN json_extract(runtimeSettingsJson, '$.agentSessionId') END AS agentSession,
    CASE WHEN json_type(runtimeSettingsJson, '$.sessionPersistenceProvider') = 'text'
         THEN json_extract(runtimeSettingsJson, '$.sessionPersistenceProvider') END AS persistence,
    CASE WHEN json_type(runtimeSettingsJson, '$.previousAgentSessionIds') = 'array'
         THEN json_extract(runtimeSettingsJson, '$.previousAgentSessionIds') END AS previousAgentSessions,
    restoredFromSessionId, createdAt, lastActiveAt, updatedAt";

struct SessionForkRow {
    project_id: String,
    session_id: String,
    lifecycle_state: String,
    provider_lifecycle_state: Option<String>,
    launch_forked_from_session_id: Option<String>,
    runtime_forked_from_session_id: Option<String>,
    agent_session_id: Option<String>,
    session_persistence_provider: Option<String>,
    /// The `previousAgentSessionIds` array as JSON text, present only when the
    /// stored value is an array.
    previous_agent_session_ids_json: Option<String>,
    restored_from_session_id: Option<String>,
    created_at: Option<String>,
    last_active_at: Option<String>,
}

impl SessionForkRow {
    fn from_sql(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            project_id: row.get("projectId")?,
            session_id: row.get("sessionId")?,
            lifecycle_state: row.get("lifecycleState")?,
            provider_lifecycle_state: row.get("providerLifecycle")?,
            launch_forked_from_session_id: row.get("launchFork")?,
            runtime_forked_from_session_id: row.get("runtimeFork")?,
            agent_session_id: row.get("agentSession")?,
            session_persistence_provider: row.get("persistence")?,
            previous_agent_session_ids_json: row.get("previousAgentSessions")?,
            restored_from_session_id: row.get("restoredFromSessionId")?,
            created_at: row.get("createdAt")?,
            last_active_at: row.get("lastActiveAt")?,
        })
    }
}

/// One fork row (`SESSION_FORK_COLUMNS`) as `list_session_fork_rows` gives it.
pub(crate) fn read_session_fork_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    session_fork_row_value("", SessionForkRow::from_sql(row)?)
        .map_err(|_| rusqlite::Error::InvalidQuery)
}

fn session_fork_row_value(server_id: &str, row: SessionForkRow) -> DomainResult<Value> {
    let row_id = format!("{}/{}", row.project_id, row.session_id);
    let zmx_name = create_zmx_session_name(server_id, &row.project_id, &row.session_id);
    let mut provider_state = Map::new();
    insert_optional_string(
        &mut provider_state,
        "lifecycleState",
        row.provider_lifecycle_state,
    );
    let provider_state = normalize_zmx_provider_state(provider_state, &zmx_name);
    let mut hidden = Map::new();
    insert_optional_string(
        &mut hidden,
        "restoredFromSessionId",
        row.restored_from_session_id,
    );
    let mut launch_settings = Map::new();
    insert_optional_string(
        &mut launch_settings,
        "forkedFromSessionId",
        row.launch_forked_from_session_id,
    );
    let mut runtime_settings = Map::new();
    insert_optional_string(
        &mut runtime_settings,
        "agentSessionId",
        row.agent_session_id,
    );
    insert_optional_string(
        &mut runtime_settings,
        "forkedFromSessionId",
        row.runtime_forked_from_session_id,
    );
    insert_optional_string(
        &mut runtime_settings,
        "sessionPersistenceProvider",
        row.session_persistence_provider,
    );
    if let Some(previous_ids_json) = row.previous_agent_session_ids_json {
        let previous_ids: Value = serde_json::from_str(&previous_ids_json).map_err(|error| {
            DomainStateError::corrupt_state(format!(
                "session {row_id} runtimeSettingsJson.previousAgentSessionIds did not decode: {error}"
            ))
        })?;
        runtime_settings.insert("previousAgentSessionIds".to_string(), previous_ids);
    }
    let mut session = Map::new();
    insert_optional_string(&mut session, "createdAt", row.created_at);
    insert_optional_string(&mut session, "lastActiveAt", row.last_active_at);
    session.insert("hiddenMetadata".to_string(), Value::Object(hidden));
    session.insert("launchSettings".to_string(), Value::Object(launch_settings));
    session.insert(
        "lifecycleState".to_string(),
        Value::String(normalize_domain_lifecycle_state(Some(&Value::String(
            row.lifecycle_state,
        )))),
    );
    session.insert("projectId".to_string(), Value::String(row.project_id));
    session.insert("providerState".to_string(), Value::Object(provider_state));
    session.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    session.insert("sessionId".to_string(), Value::String(row.session_id));
    Ok(Value::Object(session))
}

/// `params` with the folder the session starts in and its custom agent's icon.
fn with_launch_folder(project: &Value, mut params: Map<String, Value>) -> Map<String, Value> {
    /*
    A project-backed terminal starts in the project directory whenever the
    caller does not request a more specific cwd. Persist that effective
    launch directory on the session row as well: Linux shells commonly
    publish only its final path component as their OSC title, and title
    ingestion needs the daemon-owned cwd to distinguish that shell label
    from a real terminal or agent session name.
    */
    if read_optional_text(params.get("cwd")).is_none() {
        // A chat in No project starts in the home folder, not in its project's empty managed
        // folder (CDXC:Projects 2026-11-27 in no_project/project.rs).
        if crate::no_project::is_no_project_project(project) {
            params.insert(
                "cwd".to_string(),
                Value::String(
                    crate::resume_lookup::home_dir()
                        .to_string_lossy()
                        .to_string(),
                ),
            );
        } else if let Some(project_path) = read_optional_text(project.get("path")) {
            params.insert("cwd".to_string(), Value::String(project_path));
        }
    }
    stamp_custom_agent_icon(project, &mut params);
    params
}

/// Stores a new session's row. False when its id is taken.
fn insert_session_row(db: &rusqlite::Connection, session: &Value) -> DomainResult<bool> {
    let inserted = db.execute(
        r#"
        INSERT INTO sessions (
          projectId, sessionId, kind, title, lifecycleState, providerStateJson, zmxName, cwd,
          agentId, commandId, isPinned, isFavorite, sessionTag, restoredFromSessionId, restoredFromHistoryId,
          launchSettingsJson, runtimeSettingsJson, completionRulesJson, attentionRulesJson,
          notificationRulesJson, worktreeJson, createdAt, updatedAt, lastActiveAt, sidebarOrder,
          settledAt, settledOverride, settledOverrideAt, snoozedAt, snoozedUntil, isParked
        ) VALUES (
          ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
          ?9, ?10, ?11, ?12, ?13, ?14, ?15,
          ?16, ?17, ?18, ?19,
          ?20, ?21, ?22, ?23, ?24, ?25,
          ?26, ?27, ?28, ?29, ?30, ?31
        )
        "#,
        session_insert_params(session)?,
    );
    match inserted {
        Ok(_) => Ok(true),
        Err(error) if crate::coordinators::is_unique_constraint_error(&error) => Ok(false),
        Err(error) => Err(sql_error(error)),
    }
}

fn validate_project_path_for_session(project: &Value) -> DomainResult<()> {
    let path = project
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .unwrap_or("the saved project path");
    let message = match project_path_state(project) {
        ProjectPathState::Available => return Ok(()),
        ProjectPathState::Missing => format!("Project folder does not exist: {path}"),
        ProjectPathState::NotDirectory => {
            format!("Project path is not a directory: {path}")
        }
        ProjectPathState::Unavailable => format!("Project folder is unavailable: {path}"),
    };
    // The folder watch reads this project now, so its header gets the missing folder's mark even
    // on a disk the watch otherwise leaves alone (project_folder_problem.rs).
    if let Some(project_id) = project.get("projectId").and_then(Value::as_str) {
        crate::project_folder_problem::recheck_project_folder(project_id);
    }
    Err(DomainStateError {
        code: "projectPathUnavailable",
        message,
    })
}

/// CDXC:SessionChat 2026-09-21 WHY: A custom agent's id (`custom-claude-…`) names no transcript family; only `launchSettings.icon` does. A launch sends the icon, but restoring a previous session sends the agent id alone, so the restored row reached chat as "not running a recognized coding agent" until live-process detection rewrote its agent id. Every create that names a project custom agent without an icon takes the icon from that agent's definition, so the row is right from its first read.
fn stamp_custom_agent_icon(project: &Value, params: &mut Map<String, Value>) {
    let Some(agent_id) = read_optional_text(params.get("agentId")) else {
        return;
    };
    if read_optional_text(
        params
            .get("launchSettings")
            .and_then(|settings| settings.get("icon")),
    )
    .is_some()
    {
        return;
    }
    let Some(icon) = crate::presentation::util::project_custom_agent_icon(Some(project), &agent_id)
    else {
        return;
    };
    let mut launch_settings = params
        .get("launchSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    launch_settings.insert("icon".to_string(), Value::String(icon));
    params.insert("launchSettings".to_string(), Value::Object(launch_settings));
}
