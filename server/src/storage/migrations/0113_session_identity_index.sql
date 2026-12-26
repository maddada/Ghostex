-- CDXC:SessionIdentity 2026-12-26 WHY:
-- `list_sessions_matching_identity` (domain/repository/session.rs) finds a project's rows by agent
-- conversation id or transcript path. No index covered those two JSON values, so every lookup read
-- the settings JSON of the project's whole stopped history: on a server with thousands of stopped
-- chats, running agents made it read gigabytes a minute (issue #2587). SQLite uses these indexes
-- only while the query repeats their expressions word for word.
-- `json_valid` keeps one damaged row from failing this migration, and an older Ghostex's writes
-- from failing after a go back; such a row is simply not in the index.
CREATE INDEX IF NOT EXISTS idx_sessions_project_agent_session_id ON sessions(
  projectId,
  CASE WHEN json_valid(runtimeSettingsJson) THEN trim(json_extract(runtimeSettingsJson, '$.agentSessionId')) END
);

CREATE INDEX IF NOT EXISTS idx_sessions_project_agent_session_path ON sessions(
  projectId,
  CASE WHEN json_valid(runtimeSettingsJson) THEN trim(json_extract(runtimeSettingsJson, '$.agentSessionPath')) END
);

PRAGMA user_version = 113;
