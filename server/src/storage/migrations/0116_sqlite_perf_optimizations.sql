-- CDXC:ServerDaemon 2026-12-27 WHY:
-- 1) Moving hot `agentActivity` transitions out of the monolithic `runtimeSettingsJson` blob into
--    a dedicated `agentActivityJson` column avoids rewriting up to 145 KiB + overflow pages and
--    skips re-evaluating JSON expression indexes (0064, 0113) and the fork trigger (0037) on every
--    activity hook/tick. Older versions ignore the new column and recompute live activity on start.
-- 2) Indexing `session_chat_send_requests(updatedAtMs)` eliminates full-table prune scans.
-- 3) Content-addressed coordinator thread rule tables eliminate ~85% verbatim duplication and
--    near-megabyte monolithic `metadata` row rewrites.
ALTER TABLE sessions ADD COLUMN agentActivityJson TEXT;

CREATE INDEX IF NOT EXISTS idx_session_chat_send_requests_updated
  ON session_chat_send_requests(updatedAtMs);

CREATE TABLE IF NOT EXISTS coordinator_thread_rule_texts (
  hash TEXT PRIMARY KEY,
  text TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS coordinator_thread_rule_assignments (
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  textHash TEXT NOT NULL,
  updatedAt TEXT NOT NULL,
  PRIMARY KEY (projectId, sessionId)
);

CREATE INDEX IF NOT EXISTS idx_coordinator_thread_rule_assignments_hash
  ON coordinator_thread_rule_assignments(textHash);

PRAGMA user_version = 116;
