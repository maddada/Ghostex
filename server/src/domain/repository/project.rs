use std::collections::HashSet;

use rusqlite::{params, OptionalExtension};
use serde_json::{Map, Value};

use crate::domain::{
    are_project_worktree_metadata_equal, detect_registered_git_worktree_metadata,
    find_project_by_path_in, merge_project_update, normalize_existing_directory_path,
    normalize_project_input, normalize_project_root_path, normalize_project_system_kind,
    normalize_project_visibility, now_iso, path_basename, project_from_row, project_insert_params,
    project_insert_values, project_row_from_sql, project_row_without_session_history_from_sql,
    read_optional_text, read_string_field, read_unvalidated_project_lookup_id,
    recent_project_from_project, sql_error, DomainRepository, DomainResult, DomainStateError,
};
use crate::ids::create_project_id;

/// Every `projects` column `project_row_without_session_history_from_sql` reads.
pub(super) const PROJECT_COLUMNS_WITHOUT_SESSION_HISTORY: &str = "projectId, name, path, identityIconJson, isPinned, isFavorite, isRecentProject, recentClosedAt, visibility, systemKind, defaultCommand, worktreeJson, customAgentsJson, customAgentOrderJson, customCommandsJson, customCommandOrderJson, deletedDefaultCommandIdsJson, launchSettingsJson, runtimeSettingsJson, completionRulesJson, attentionRulesJson, notificationRulesJson, gitConfigJson, projectBoardConfigJson, createdAt, updatedAt, extraFoldersJson";

pub(crate) const MAX_ID_GENERATION_ATTEMPTS: usize = 1024;

/// The error when a project changed under every attempt of an update (`update_project`).
pub(crate) const PROJECT_CHANGED_DURING_UPDATE: &str =
    "The project changed while it was being updated. Try again.";

/// How many times a project or shared agent update reads, merges and writes.
pub(crate) const PROJECT_UPDATE_ATTEMPTS: usize = 3;

impl DomainRepository<'_> {
    /// Read the project and its protected columns together for `update_project`'s compare-and-set.
    fn get_project_for_update(
        &self,
        project_id: &str,
    ) -> DomainResult<Option<(Value, StoredProjectFields)>> {
        let row = self
            .db
            .prepare_cached("SELECT * FROM projects WHERE projectId = ?1")
            .map_err(sql_error)?
            .query_row([project_id], |row| {
                Ok((
                    project_row_from_sql(row)?,
                    StoredProjectFields {
                        launch_settings_json: row.get("launchSettingsJson")?,
                        worktree_json: row.get("worktreeJson")?,
                        agents_json: row.get("customAgentsJson")?,
                        order_json: row.get("customAgentOrderJson")?,
                    },
                ))
            })
            .optional()
            .map_err(sql_error)?;
        row.map(|(row, stored)| Ok((project_from_row(row)?, stored)))
            .transpose()
    }
}

/// A full-row write must not restore an old placement or an old shared agent list.
struct StoredProjectFields {
    launch_settings_json: Option<String>,
    worktree_json: Option<String>,
    agents_json: String,
    order_json: String,
}

/// Holds an update between its read and its write once (`pause_project_update`).
#[cfg(test)]
type UpdatePauses =
    std::collections::HashMap<String, (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>;

#[cfg(test)]
fn update_pauses() -> std::sync::MutexGuard<'static, UpdatePauses> {
    static PAUSES: std::sync::OnceLock<std::sync::Mutex<UpdatePauses>> = std::sync::OnceLock::new();
    PAUSES
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
fn paused_update_for_test(project_id: &str) {
    let pause = update_pauses().remove(project_id);
    if let Some((reached, release)) = pause {
        let _ = reached.send(());
        let _ = release.recv();
    }
}

/// Pauses the next `update_project` of `project_id` after it read and merged the row, before it
/// writes: it says so on `reached` and waits for `release`.
#[cfg(test)]
pub(crate) fn pause_project_update(
    project_id: &str,
    reached: std::sync::mpsc::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
) {
    update_pauses().insert(project_id.to_string(), (reached, release));
}

impl<'a> DomainRepository<'a> {
    pub fn create_project(&self, params: &Map<String, Value>) -> DomainResult<Value> {
        let timestamp = now_iso();
        crate::coordinators::in_write_transaction(self.db, |db| {
            let tx_repo = DomainRepository::new(db, self.server_id.as_str());
            for _ in 0..MAX_ID_GENERATION_ATTEMPTS {
                let project_id = tx_repo.create_unique_project_id()?;
                let project = normalize_project_input(&project_id, &timestamp, params)?;
                match db.execute(
                    r#"
                INSERT INTO projects (
                  projectId, name, path, identityIconJson, isPinned, isFavorite, isRecentProject, recentClosedAt, defaultCommand, worktreeJson,
                  customAgentsJson, customAgentOrderJson, customCommandsJson, customCommandOrderJson,
                  deletedDefaultCommandIdsJson, launchSettingsJson, runtimeSettingsJson, completionRulesJson,
                  attentionRulesJson, notificationRulesJson, gitConfigJson, projectBoardConfigJson,
                  previousSessionHistoryJson, createdAt, updatedAt, visibility, systemKind, extraFoldersJson
                ) VALUES (
                  ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                  ?11, ?12, ?13, ?14,
                  ?15, ?16, ?17, ?18,
                  ?19, ?20, ?21, ?22,
                  ?23, ?24, ?25, ?26, ?27, ?28
                )
                "#,
                    project_insert_params(&project)?,
                ) {
                    Ok(_) => {
                        tx_repo.record_id_allocation("project", "", &project_id, &timestamp)?;
                        return Ok(project);
                    }
                    Err(error) if crate::coordinators::is_unique_constraint_error(&error) => {
                        continue;
                    }
                    Err(error) => return Err(sql_error(error)),
                }
            }
            Err(DomainStateError::bad_request(
                "Unable to generate a unique gxserver project ID.",
            ))
        })
    }

    /// Writes the merged row only while its placement and agent columns still hold what was read, so an
    /// update that read the row before a move never writes the old workspace back. When they
    /// changed, it reads and merges again, up to `PROJECT_UPDATE_ATTEMPTS` times, then fails with
    /// `PROJECT_CHANGED_DURING_UPDATE`, or with `notFound` when the row is gone by then.
    ///
    /// CDXC:WorkMode 2026-11-03 WHY:
    /// Compare-and-set rather than a lock around every update: most updates (names, pins, board links, settings) don't move the project, and a lock around each read and write would serialize them all.
    pub fn update_project(&self, params: &Map<String, Value>) -> DomainResult<Value> {
        let project_id = read_unvalidated_project_lookup_id(params);
        let updated_at = now_iso();
        for _ in 0..PROJECT_UPDATE_ATTEMPTS {
            let (current, stored) = self.get_project_for_update(&project_id)?.ok_or_else(|| {
                DomainStateError::not_found(format!("Project {project_id} does not exist."))
            })?;
            let project = merge_project_update(current, &updated_at, params)?;
            #[cfg(test)]
            paused_update_for_test(&project_id);
            let mut values = project_insert_values(&project)?;
            values.push(stored.launch_settings_json.into());
            values.push(stored.worktree_json.into());
            values.push(stored.agents_json.into());
            values.push(stored.order_json.into());
            let written = self
                .db
                .execute(
                    r#"
                UPDATE projects SET
                  name = ?2,
                  path = ?3,
                  identityIconJson = ?4,
                  isPinned = ?5,
                  isFavorite = ?6,
                  isRecentProject = ?7,
                  recentClosedAt = ?8,
                  defaultCommand = ?9,
                  worktreeJson = ?10,
                  customAgentsJson = ?11,
                  customAgentOrderJson = ?12,
                  customCommandsJson = ?13,
                  customCommandOrderJson = ?14,
                  deletedDefaultCommandIdsJson = ?15,
                  launchSettingsJson = ?16,
                  runtimeSettingsJson = ?17,
                  completionRulesJson = ?18,
                  attentionRulesJson = ?19,
                  notificationRulesJson = ?20,
                  gitConfigJson = ?21,
                  projectBoardConfigJson = ?22,
                  previousSessionHistoryJson = ?23,
                  updatedAt = ?25,
                  visibility = ?26,
                  systemKind = ?27,
                  extraFoldersJson = ?28
                WHERE projectId = ?1 AND launchSettingsJson IS ?29 AND worktreeJson IS ?30
                  AND customAgentsJson IS ?31 AND customAgentOrderJson IS ?32
                "#,
                    rusqlite::params_from_iter(values),
                )
                .map_err(sql_error)?;
            if written == 0 {
                continue;
            }
            return Ok(project);
        }
        // The last write may have missed because the row is gone, not because it changed.
        if self.get_project(&project_id)?.is_none() {
            return Err(DomainStateError::not_found(format!(
                "Project {project_id} does not exist."
            )));
        }
        Err(DomainStateError {
            code: "conflict",
            message: PROJECT_CHANGED_DURING_UPDATE.to_string(),
        })
    }

    /// Read before projecting the shared roster. A second writer must not overwrite a
    /// newer list with one derived from a stale snapshot (migration 0063).
    pub(crate) fn projects_revision(&self) -> DomainResult<String> {
        self.db
            .query_row(
                "SELECT value FROM metadata WHERE key = 'projectsRevision'",
                [],
                |row| row.get(0),
            )
            .map_err(sql_error)
    }

    /// Called inside the transaction that also reserves the presentation revisions.
    /// CDXC:AgentLauncher 2026-12-21 WHY:
    /// Recent projects can become the newest source of the shared roster on restore.
    /// Update their copies too, without decoding or rewriting their session histories.
    pub(crate) fn update_agent_roster(
        &self,
        revision: &str,
        agents: &Value,
        order: &Value,
    ) -> DomainResult<Option<HashSet<String>>> {
        // Only a stale snapshot is retryable. An empty set is a successful no-op.
        if self.projects_revision()? != revision {
            return Ok(None);
        }
        let agents = crate::domain::stringify_domain_json_field("customAgents", agents)?;
        let order = crate::domain::normalize_string_array(Some(order));
        let order = crate::domain::stringify_domain_json_field(
            "customAgentOrder",
            &serde_json::json!(order),
        )?;
        let mut statement = self.db.prepare_cached(
            "UPDATE projects SET customAgentsJson = ?1, customAgentOrderJson = ?2, updatedAt = ?3
             WHERE customAgentsJson IS NOT ?1 OR customAgentOrderJson IS NOT ?2
             RETURNING projectId",
        ).map_err(sql_error)?;
        let rows = statement
            .query_map(params![agents, order, now_iso()], |row| row.get(0))
            .map_err(sql_error)?;
        rows.collect::<rusqlite::Result<_>>()
            .map(Some)
            .map_err(sql_error)
    }

    pub fn relocate_project(&self, params: &Map<String, Value>) -> DomainResult<Value> {
        let project_id = read_unvalidated_project_lookup_id(params);
        if self.get_project(&project_id)?.is_none() {
            return Err(DomainStateError::not_found(format!(
                "Project {project_id} does not exist."
            )));
        }
        let path = normalize_existing_directory_path(params.get("path"), "path")?;
        if let Some(existing) = self.find_project_by_path(&path)? {
            let existing_project_id = existing
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or("");
            if existing_project_id != project_id {
                return Err(DomainStateError::bad_request(format!(
                    "Project folder is already registered by project {existing_project_id}: {path}"
                )));
            }
        }
        let mut update = Map::new();
        update.insert("projectId".to_string(), Value::String(project_id));
        update.insert("path".to_string(), Value::String(path));
        self.update_project(&update)
    }

    /// `relocate_project` for a project whose folder went missing (Locate Folder… in the missing
    /// folder dialog): every session that sat in the old folder, or below it, and whose folder is
    /// gone moves along to the same place in the new one, or to the new folder itself when that
    /// subfolder is not there.
    ///
    /// CDXC:Projects 2026-11-19 WHY: The user's shortpoint project pointed at a folder renamed
    /// outside Ghostex, so opening its coordinator showed "Couldn't open this terminal". Locating
    /// the folder fixed only the project's own path: every session row kept the old folder as its
    /// cwd, and gxserver refused to start a terminal in a folder that does not exist
    /// (`restoreBlocked`), so the project looked fixed while each of its terminals still failed.
    /// A session whose folder still exists stays where it is. The `relocatedProjectSession` marker
    /// makes a Codex resume name the new folder (`with_codex_moved_cwd` in agents/resume_plan.rs).
    ///
    /// CDXC:Projects 2026-11-20 DECISION: Security review: `/api/relocateProject` is for a project
    /// whose folder is missing, so an agent, the CLI or another computer can't re-root a healthy
    /// project at another folder (its sessions would follow). Unless `allow_present_folder` (the
    /// owner's own app), a project whose folder is still there is refused with `conflict`, inside
    /// the same transaction as the move, so `ghostex relocate-project` does what its help says.
    pub fn relocate_project_moving_sessions(
        &self,
        params: &Map<String, Value>,
        allow_present_folder: bool,
    ) -> DomainResult<RelocatedProject> {
        // One transaction for the project and its sessions, so a failure leaves the old folder
        // everywhere and a retry starts from the same state; a caller already inside one owns it.
        if !self.db.is_autocommit() {
            return self
                .relocate_project_moving_sessions_in_transaction(params, allow_present_folder);
        }
        let transaction =
            rusqlite::Transaction::new_unchecked(self.db, rusqlite::TransactionBehavior::Immediate)
                .map_err(sql_error)?;
        let relocated = DomainRepository::new(&transaction, self.server_id.as_str())
            .relocate_project_moving_sessions_in_transaction(params, allow_present_folder)?;
        transaction.commit().map_err(sql_error)?;
        Ok(relocated)
    }

    fn relocate_project_moving_sessions_in_transaction(
        &self,
        params: &Map<String, Value>,
        allow_present_folder: bool,
    ) -> DomainResult<RelocatedProject> {
        let project_id = read_unvalidated_project_lookup_id(params);
        let old_project = self.get_project_without_session_history(&project_id)?;
        // Not while `ghostex move-project-folder` moves this project, its folder or the folder
        // it would be pointed at.
        for path in [
            old_project
                .as_ref()
                .and_then(|project| project.get("path"))
                .and_then(Value::as_str),
            params.get("path").and_then(Value::as_str),
        ] {
            crate::project_folder_move::refuse_if_moving(&project_id, path)?;
        }
        if !allow_present_folder {
            if let Some(project) = old_project.as_ref() {
                if crate::domain::project_path_state(project)
                    == crate::domain::ProjectPathState::Available
                {
                    let name =
                        read_optional_text(project.get("name")).unwrap_or(project_id.clone());
                    let path = read_optional_text(project.get("path")).unwrap_or_default();
                    return Err(DomainStateError {
                        code: "conflict",
                        message: format!(
                            "{name}'s folder is still there ({path}), so Ghostex leaves the project where it is. Relocating is only for a project whose folder is missing."
                        ),
                    });
                }
            }
        }
        let old_path = old_project.and_then(|project| read_optional_text(project.get("path")));
        let project = self.relocate_project(params)?;
        let mut relocated = RelocatedProject {
            project,
            moved_session_ids: Vec::new(),
        };
        let (Some(old_path), Some(new_path)) =
            (old_path, read_optional_text(relocated.project.get("path")))
        else {
            return Ok(relocated);
        };
        if old_path == new_path {
            return Ok(relocated);
        }
        let old_folder = ghostex_paths::folder_below::MissingFolderRoot::new(&old_path);
        let moved_at = crate::domain::now_iso();
        for session in self.list_sessions(Some(&project_id))? {
            let Some(update) =
                plan_relocated_project_session_move(&session, &old_folder, &new_path, &moved_at)
            else {
                continue;
            };
            self.update_session(&update)?;
            if let Some(session_id) = read_optional_text(session.get("sessionId")) {
                relocated.moved_session_ids.push(session_id);
            }
        }
        Ok(relocated)
    }

    pub fn list_projects(&self) -> DomainResult<Vec<Value>> {
        if let Some(set) = super::project_cache::cached_projects(self.db, true) {
            return Ok(set.projects.clone());
        }
        let mut statement = self
            .db
            .prepare_cached("SELECT * FROM projects ORDER BY updatedAt DESC, projectId ASC")
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], project_row_from_sql)
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows.into_iter().map(project_from_row).collect()
    }

    /// Every project as `list_projects` returns them, lent to `read` instead of copied out of the
    /// cache (CDXC:StateSync 2026-11-10 in presentation/snapshot.rs).
    pub(crate) fn with_projects<R>(&self, read: impl FnOnce(&[Value]) -> R) -> DomainResult<R> {
        if let Some(set) = super::project_cache::cached_projects(self.db, true) {
            return Ok(read(&set.projects));
        }
        Ok(read(&self.list_projects()?))
    }

    pub(crate) fn with_project_metadata<R>(
        &self,
        read: impl FnOnce(&[Value]) -> R,
    ) -> DomainResult<R> {
        if let Some(set) = super::project_cache::cached_metadata(self.db) {
            return Ok(read(&set.projects));
        }
        Ok(read(&self.read_projects_without_session_history()?))
    }

    pub(crate) fn cached_project_metadata(
        &self,
    ) -> Option<std::sync::Arc<super::project_cache::ProjectSet>> {
        super::project_cache::cached_metadata(self.db)
    }

    pub(crate) fn try_with_project_metadata<R>(
        &self,
        read: impl FnOnce(&[Value]) -> DomainResult<R>,
    ) -> DomainResult<R> {
        self.with_project_metadata(read)?
    }

    pub(crate) fn first_project_metadata(&self) -> DomainResult<Option<Value>> {
        let row = self
            .db
            .prepare_cached(&format!(
                "SELECT {PROJECT_COLUMNS_WITHOUT_SESSION_HISTORY} FROM projects
             ORDER BY updatedAt DESC, projectId ASC LIMIT 1"
            ))
            .map_err(sql_error)?
            .query_row([], project_row_without_session_history_from_sql)
            .optional()
            .map_err(sql_error)?;
        row.map(project_from_row).transpose()
    }

    pub(crate) fn project_metadata_result(
        &self,
        only: Option<&str>,
    ) -> DomainResult<super::ListProjectsResult> {
        use super::ListProjectsResult;
        if let Some(id) = only {
            return Ok(ListProjectsResult::Read(
                self.get_project_without_session_history(id)?
                    .into_iter()
                    .collect(),
            ));
        }
        if let Some(set) = super::project_cache::cached_metadata(self.db) {
            return Ok(ListProjectsResult::Cached(set));
        }
        self.read_projects_without_session_history()
            .map(ListProjectsResult::Read)
    }

    /// `/api/listProjects`' result without copying the cached set (`ListProjectsResult`).
    pub(crate) fn list_projects_result(&self) -> DomainResult<super::ListProjectsResult> {
        if let Some(set) = super::project_cache::cached_projects(self.db, true) {
            return Ok(super::ListProjectsResult::Cached(set));
        }
        self.list_projects().map(super::ListProjectsResult::Read)
    }

    /// Opt-in slim `/api/listProjects` result dropping `customAgents`, `customAgentOrder`, and
    /// `previousSessionHistory`, cached per `projectsRevision`.
    pub(crate) fn list_projects_slim_result(&self) -> DomainResult<super::ListProjectsResult> {
        if let Some(set) = super::project_cache::cached_metadata(self.db) {
            return Ok(super::ListProjectsResult::CachedSlim(set));
        }
        let projects = self
            .list_projects_without_session_history()?
            .into_iter()
            .map(|project| super::project_cache::slim_project(&project))
            .collect();
        Ok(super::ListProjectsResult::Read(projects))
    }

    /// `list_projects_slim_result` for the one project `id` names.
    pub(crate) fn project_slim_result(&self, id: &str) -> DomainResult<super::ListProjectsResult> {
        Ok(super::ListProjectsResult::Read(
            self.get_project_without_session_history(id)?
                .iter()
                .map(super::project_cache::slim_project)
                .collect(),
        ))
    }

    /// Opt-in slim `/api/listProjects` result that also swaps `identityIcon.iconDataUrl` for
    /// `identityIcon.iconRef`, cached per `projectsRevision`.
    pub(crate) fn list_projects_slim_chosen_icon_refs_result(
        &self,
    ) -> DomainResult<super::ListProjectsResult> {
        if let Some(set) = super::project_cache::cached_metadata(self.db) {
            return Ok(super::ListProjectsResult::CachedSlimChosenIconRefs(set));
        }
        let projects = self
            .list_projects_without_session_history()?
            .into_iter()
            .map(|project| super::project_cache::slim_project_with_chosen_icon_ref(&project))
            .collect();
        Ok(super::ListProjectsResult::Read(projects))
    }

    /// `list_projects` without each project's `previousSessionHistory`, for readers that never
    /// look at it (the key is absent from every returned project).
    ///
    /// CDXC:StateSync 2026-10-23 WHY:
    /// A project's restorable session history is its largest column (130 KB on the machine this was profiled on), and every full read parsed it, including the session deltas and the sidebar HUD reads that only want the project's settings. The history is still part of `get_project`/`list_projects`, which updates, trusted titles and the presentation's domain projects need.
    pub fn list_projects_without_session_history(&self) -> DomainResult<Vec<Value>> {
        self.with_project_metadata(|rows| rows.to_vec())
    }

    pub(crate) fn sidebar_projects(&self) -> DomainResult<Vec<Value>> {
        self.list_projects_without_session_history()
    }

    fn read_projects_without_session_history(&self) -> DomainResult<Vec<Value>> {
        let mut statement = self
            .db
            .prepare_cached(&format!(
                "SELECT {PROJECT_COLUMNS_WITHOUT_SESSION_HISTORY} FROM projects ORDER BY updatedAt DESC, projectId ASC"
            ))
            .map_err(sql_error)?;
        let rows = statement
            .query_map([], project_row_without_session_history_from_sql)
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows.into_iter().map(project_from_row).collect()
    }

    /// `get_project` without the project's `previousSessionHistory` (see
    /// `list_projects_without_session_history`).
    pub fn get_project_without_session_history(
        &self,
        project_id: &str,
    ) -> DomainResult<Option<Value>> {
        if let Some(set) = super::project_cache::existing_metadata(self.db)
            .or_else(|| super::project_cache::cached_projects(self.db, false))
        {
            return Ok(set
                .get(project_id)
                .map(super::project_cache::without_session_history));
        }
        let row = self
            .db
            .prepare_cached(&format!(
                "SELECT {PROJECT_COLUMNS_WITHOUT_SESSION_HISTORY} FROM projects WHERE projectId = ?1"
            ))
            .map_err(sql_error)?
            .query_row([project_id], project_row_without_session_history_from_sql)
            .optional()
            .map_err(sql_error)?;
        row.map(project_from_row).transpose()
    }

    pub fn list_recent_projects(&self) -> DomainResult<Vec<Value>> {
        /*
        CDXC:Projects 2026-06-24-12:27:
        Recent Projects are explicit parked gxserver projects. Return only
        path-bearing rows marked `isRecentProject` and compute sessionCount
        from the domain sessions table; do not infer recency from presentation
        labels, inactive lifecycle states, shell titles, stdout, commands, or
        filesystem scans.

        CDXC:Projects 2026-06-30-21:23:
        Hidden/system projects are not user workspaces and must not leak through
        the Recent Projects drawer. Keep Remote Attach carrier rows durable for
        session ownership while excluding them from every active or recent
        project list clients render.
        */
        self.try_with_project_metadata(|rows| self.recent_projects_from_set(rows))
    }

    /// `list_recent_projects` from the cached project set: the same rows, order and fields as its
    /// query, with every session count from the chats' marks in memory (a coordinator and its workers count as one).
    ///
    /// CDXC:Projects 2026-11-10 WHY: the query read every parked project whole (357 here, 0.86 MB
    /// of JSON columns parsed) and counted each one's sessions separately, to keep five small
    /// fields: 274 of 3,605 busy samples of gxserver while phones polled. The cache holds the same
    /// rows parsed under `projectsRevision`. The filter and order repeat the query's SQL: `trim`
    /// strips spaces only, and a missing `recentClosedAt` sorts last.
    fn recent_projects_from_set(&self, projects: &[Value]) -> DomainResult<Vec<Value>> {
        fn text<'a>(project: &'a Value, key: &str) -> Option<&'a str> {
            project.get(key).and_then(Value::as_str)
        }
        let mut recent: Vec<&Value> = projects
            .iter()
            .filter(|project| {
                project.get("isRecentProject") == Some(&Value::Bool(true))
                    && text(project, "path").is_some_and(|path| !path.trim_matches(' ').is_empty())
                    && text(project, "visibility") != Some("hidden")
                    && text(project, "systemKind") != Some("remoteAttachCarrier")
            })
            .collect();
        recent.sort_by(|left, right| {
            text(right, "recentClosedAt")
                .cmp(&text(left, "recentClosedAt"))
                .then_with(|| text(right, "updatedAt").cmp(&text(left, "updatedAt")))
                .then_with(|| text(left, "projectId").cmp(&text(right, "projectId")))
        });
        let counts = if recent.is_empty() {
            Default::default()
        } else {
            let chats = super::session_marks::session_marks(self.db).map_err(sql_error)?;
            let sessions: Vec<(String, String)> = chats
                .iter()
                .map(|chat| (chat.project_id.to_string(), chat.session_id.to_string()))
                .collect();
            crate::coordinators::own_session_counts(self.db, &sessions)?
        };
        recent
            .into_iter()
            .map(|project| {
                let session_count = text(project, "projectId")
                    .and_then(|project_id| counts.get(project_id).copied())
                    .unwrap_or(0);
                recent_project_from_project(project, session_count)
            })
            .collect()
    }

    pub fn get_project(&self, project_id: &str) -> DomainResult<Option<Value>> {
        if let Some(set) = super::project_cache::cached_projects(self.db, false) {
            return Ok(set.get(project_id).cloned());
        }
        let row = self
            .db
            .prepare_cached("SELECT * FROM projects WHERE projectId = ?1")
            .map_err(sql_error)?
            .query_row([project_id], project_row_from_sql)
            .optional()
            .map_err(sql_error)?;
        row.map(project_from_row).transpose()
    }

    pub fn remove_project(&self, project_id: &str) -> DomainResult<Value> {
        let current = self.get_project(project_id)?.ok_or_else(|| {
            DomainStateError::not_found(format!("Project {project_id} does not exist."))
        })?;
        crate::coordinator_move::check_removal(self.db, project_id, None)?;
        self.db
            .execute("DELETE FROM projects WHERE projectId = ?1", [project_id])
            .map_err(sql_error)?;
        crate::agents::lead_links::forget_project(self.db, project_id)?;
        Ok(current)
    }

    pub fn close_project_to_recent(&self, project_id: &str) -> DomainResult<Value> {
        /*
        CDXC:Projects 2026-06-24-12:38:
        GPUI Close Project is a producer-side park mutation, not a generic project update. The daemon must verify the trusted project id still exists, require a stored path so `/api/listRecentProjects` can expose only real path-bearing rows, and stamp `recentClosedAt` with server time instead of accepting renderer-supplied timestamps.
        */
        let current = self.get_project(project_id)?.ok_or_else(|| {
            DomainStateError::not_found(format!("Project {project_id} does not exist."))
        })?;
        let has_path = current
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|path| !path.is_empty());
        if !has_path {
            return Err(DomainStateError::bad_request(
                "Project must have a stored path before it can be parked as recent.",
            ));
        }
        let mut params = Map::new();
        params.insert(
            "projectId".to_string(),
            Value::String(project_id.to_string()),
        );
        params.insert("isRecentProject".to_string(), Value::Bool(true));
        params.insert("recentClosedAt".to_string(), Value::String(now_iso()));
        self.update_project(&params)
    }

    pub fn restore_recent_project(&self, project_id: &str) -> DomainResult<Value> {
        let current = self.get_project(project_id)?.ok_or_else(|| {
            DomainStateError::not_found(format!("Recent project {project_id} does not exist."))
        })?;
        if current.get("isRecentProject").and_then(Value::as_bool) != Some(true) {
            return Ok(current);
        }
        let mut params = Map::new();
        params.insert(
            "projectId".to_string(),
            Value::String(project_id.to_string()),
        );
        params.insert("isRecentProject".to_string(), Value::Bool(false));
        params.insert("recentClosedAt".to_string(), Value::Null);
        self.update_project(&params)
    }

    pub fn remove_recent_project(&self, project_id: &str) -> DomainResult<Value> {
        let current = self.get_project(project_id)?.ok_or_else(|| {
            DomainStateError::not_found(format!("Recent project {project_id} does not exist."))
        })?;
        if current.get("isRecentProject").and_then(Value::as_bool) != Some(true) {
            return Err(DomainStateError::not_found(format!(
                "Recent project {project_id} does not exist."
            )));
        }
        self.remove_project(project_id)
    }

    pub fn add_project_path(&self, params: &Map<String, Value>) -> DomainResult<Value> {
        let create_if_missing =
            params.get("createIfMissing").and_then(Value::as_bool) == Some(true);
        let path = normalize_project_root_path(
            params
                .get("path")
                .filter(|value| !value.is_null())
                .or_else(|| params.get("projectPath")),
            "path",
            create_if_missing,
        )?;
        let mut create_params = params.clone();
        create_params.remove("createIfMissing");
        create_params.insert("path".to_string(), Value::String(path.clone()));
        let name =
            read_optional_text(create_params.get("name")).unwrap_or_else(|| path_basename(&path));
        create_params.insert("name".to_string(), Value::String(name.clone()));
        let (worktree, existing) = self.with_projects(|projects| {
            let worktree = detect_registered_git_worktree_metadata(projects, &path, &name);
            let existing = find_project_by_path_in(projects, &path);
            (worktree, existing)
        })?;
        /*
        CDXC:Worktrees 2026-06-22-00:35:
        Rust gxserver must preserve the TypeScript Add Worktree/Add Project path-registration contract. When /api/addProjectPath receives a linked Git worktree path, detect the already registered main checkout and store worktree metadata under that canonical parent project ID; if the path was registered earlier without metadata, repair that existing row in place so the macOS sidebar groups it exactly like the old server.

        CDXC:Projects 2026-06-30-21:23:
        Project visibility and system-project roles belong to gxserver, because mobile, CLI, GPUI, and macOS all read project/session inventory from the daemon. `/api/addProjectPath` must repair an existing path row when a producer marks it hidden/system, otherwise old Remote Attach carrier rows can keep leaking into non-macOS project lists.
        */
        if let Some(existing) = existing {
            let mut update_params = Map::new();
            update_params.insert(
                "projectId".to_string(),
                Value::String(read_string_field(&existing, "projectId")?),
            );
            if let Some(mut worktree) = worktree {
                // A session folder's row (multi_repo) keeps saying it holds several repos.
                if existing
                    .pointer("/worktree/multiRepo")
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    worktree.insert("multiRepo".to_string(), Value::Bool(true));
                }
                if !are_project_worktree_metadata_equal(existing.get("worktree"), &worktree) {
                    update_params.insert("worktree".to_string(), Value::Object(worktree));
                }
            }
            if params.contains_key("visibility") {
                let visibility = normalize_project_visibility(params.get("visibility"))?;
                if existing.get("visibility").and_then(Value::as_str) != Some(visibility.as_str()) {
                    update_params.insert("visibility".to_string(), Value::String(visibility));
                }
            }
            if params.contains_key("systemKind") {
                match normalize_project_system_kind(params.get("systemKind"))? {
                    Some(system_kind)
                        if existing.get("systemKind").and_then(Value::as_str)
                            != Some(system_kind.as_str()) =>
                    {
                        update_params.insert("systemKind".to_string(), Value::String(system_kind));
                    }
                    None if existing.get("systemKind").is_some() => {
                        update_params.insert("systemKind".to_string(), Value::Null);
                    }
                    _ => {}
                }
            }
            if update_params.len() > 1 {
                return self.update_project(&update_params);
            }
            return Ok(existing);
        }
        if let Some(worktree) = worktree {
            create_params.insert("worktree".to_string(), Value::Object(worktree));
        }
        self.create_project(&create_params)
    }

    pub(crate) fn find_project_by_path(
        &self,
        normalized_path: &str,
    ) -> DomainResult<Option<Value>> {
        self.with_projects(|projects| find_project_by_path_in(projects, normalized_path))
    }

    fn create_unique_project_id(&self) -> DomainResult<String> {
        let existing = self.existing_project_ids()?;
        for _ in 0..MAX_ID_GENERATION_ATTEMPTS {
            let candidate = create_project_id();
            if !existing.contains(&candidate) {
                return Ok(candidate);
            }
        }
        Err(DomainStateError::bad_request(
            "Unable to generate a unique gxserver project ID.",
        ))
    }

    fn existing_project_ids(&self) -> DomainResult<HashSet<String>> {
        let mut statement = self
            .db
            .prepare("SELECT projectId AS id FROM projects UNION SELECT id FROM id_allocations WHERE kind = 'project'")
            .map_err(sql_error)?;
        let ids = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sql_error)?
            .collect::<std::result::Result<HashSet<_>, _>>()
            .map_err(sql_error)?;
        Ok(ids)
    }

    pub(crate) fn record_id_allocation(
        &self,
        kind: &str,
        parent_id: &str,
        id: &str,
        created_at: &str,
    ) -> DomainResult<()> {
        self.db
            .execute(
                "INSERT OR IGNORE INTO id_allocations (id, kind, parentId, createdAt) VALUES (?1, ?2, ?3, ?4)",
                params![id, kind, parent_id, created_at],
            )
            .map_err(sql_error)?;
        Ok(())
    }
}

/// `relocate_project_moving_sessions`' answer: the project, and the sessions that moved with it
/// (the route publishes a delta for each, so every client sees their new folder).
pub struct RelocatedProject {
    pub project: Value,
    pub moved_session_ids: Vec<String>,
}

/// Runtime-settings key a session gets when it moved with its project's located folder
/// (`relocate_project_moving_sessions`): the folder it left and when.
pub const RELOCATED_PROJECT_SESSION_RUNTIME_KEY: &str = "relocatedProjectSession";

/// The session update that moves `session` from the missing `old_path` (or a folder below it) to
/// the same place under `new_path`; `None` when the session's folder still exists or lies
/// elsewhere.
fn plan_relocated_project_session_move(
    session: &Value,
    old_folder: &ghostex_paths::folder_below::MissingFolderRoot,
    new_path: &str,
    moved_at: &str,
) -> Option<Map<String, Value>> {
    let cwd = read_optional_text(session.get("cwd"))?;
    if std::path::Path::new(&cwd).is_dir() {
        return None;
    }
    let below = old_folder.parts_below(&cwd)?;
    let windows = cfg!(windows) || ghostex_paths::folder_below::is_windows_path(new_path);
    let separator = if windows { "\\" } else { "/" };
    let moved = format!(
        "{}{separator}{}",
        new_path.trim_end_matches(|c| c == '/' || (windows && c == '\\')),
        below.join(separator)
    );
    let moved_cwd = if !below.is_empty() && std::path::Path::new(&moved).is_dir() {
        moved
    } else {
        new_path.to_string()
    };
    let mut runtime_settings = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    runtime_settings.insert(
        RELOCATED_PROJECT_SESSION_RUNTIME_KEY.to_string(),
        serde_json::json!({ "fromCwd": cwd, "movedAt": moved_at }),
    );
    let mut update = Map::new();
    for key in ["projectId", "sessionId"] {
        update.insert(
            key.to_string(),
            session.get(key).cloned().unwrap_or(Value::Null),
        );
    }
    update.insert("cwd".to_string(), Value::String(moved_cwd));
    update.insert(
        "runtimeSettings".to_string(),
        Value::Object(runtime_settings),
    );
    Some(update)
}
