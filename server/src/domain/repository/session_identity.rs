//! Finding a project's sessions by the agent conversation they record.

use rusqlite::params;
use serde_json::Value;

use crate::domain::{
    session_from_row, session_row_from_sql, sql_error, DomainRepository, DomainResult,
};

/// `DomainRepository::list_sessions_matching_identity`: ?1 project id, ?2 agent session id, ?3 transcript path.
///
/// CDXC:SessionIdentity 2026-12-26 WHY:
/// One `OR` over both values read the settings JSON of the project's every row, stopped history included, for each hook event of a chat that has no name yet (issue #2587: gigabytes a minute with thousands of stopped chats). The two halves are separate index lookups now. Each repeats its index's expression from storage/migrations/0113_session_identity_index.sql word for word; when they differ, SQLite reads the whole project again and reports no error.
pub(crate) const SESSIONS_MATCHING_IDENTITY_SQL: &str = r#"
    SELECT * FROM sessions
    WHERE rowid IN (
      SELECT rowid FROM sessions
      WHERE projectId = ?1
        AND CASE WHEN json_valid(runtimeSettingsJson) THEN trim(json_extract(runtimeSettingsJson, '$.agentSessionId')) END = ?2
      UNION
      SELECT rowid FROM sessions
      WHERE projectId = ?1
        AND CASE WHEN json_valid(runtimeSettingsJson) THEN trim(json_extract(runtimeSettingsJson, '$.agentSessionPath')) END = ?3
    )
    ORDER BY updatedAt DESC, sessionId ASC
"#;

impl DomainRepository<'_> {
    /// The project's rows that can satisfy `identities_match_strength` for an
    /// agent identity: same agent session id or same agent session path. A
    /// superset of the in-memory match (agent-family checks and the
    /// shared-store carve-out stay with the caller), read without hydrating
    /// the rest of the project.
    ///
    /// CDXC:SessionIdentity 2026-09-11 WHY:
    /// The live-process identity pass runs on every presentation poll and, while a session's title is still a placeholder, re-hunts a trusted title among the project's other rows each time.
    /// That hunt hydrated the whole project, 7,000 stopped rows included, for every such session on every poll; it was the largest CPU cost left in gxserver after the presentation reads were scoped.
    /// SEE-ALSO: `select_trusted_title_for_identity` in agents/identity/trusted_titles.rs and `live_process_identity_update_is_noop` in agents/identity/state_update.rs.
    pub fn list_sessions_matching_identity(
        &self,
        project_id: &str,
        agent_session_id: Option<&str>,
        agent_session_path: Option<&str>,
    ) -> DomainResult<Vec<Value>> {
        if agent_session_id.is_none() && agent_session_path.is_none() {
            return Ok(Vec::new());
        }
        let mut statement = self
            .db
            .prepare_cached(SESSIONS_MATCHING_IDENTITY_SQL)
            .map_err(sql_error)?;
        let rows = statement
            .query_map(
                params![project_id, agent_session_id, agent_session_path],
                session_row_from_sql,
            )
            .map_err(sql_error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        rows.into_iter()
            .map(|row| session_from_row(&self.server_id, row))
            .collect()
    }
}
