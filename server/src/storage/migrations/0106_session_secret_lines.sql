-- Additive: how each secret request a chat showed ended (server/src/secret_requests/lines.rs), so
-- the chat keeps one line for it. Only the request's label, its outcome and when: never the value,
-- its file or the request's id. `lineId` is random and names nothing else. No foreign keys, like
-- session_agent_restarts.
CREATE TABLE IF NOT EXISTS session_secret_lines (
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  lineId TEXT NOT NULL,
  label TEXT NOT NULL,
  outcome TEXT NOT NULL,
  atMs INTEGER NOT NULL,
  PRIMARY KEY (projectId, sessionId, lineId)
);

CREATE INDEX IF NOT EXISTS idx_session_secret_lines_session
  ON session_secret_lines (projectId, sessionId, atMs);

PRAGMA user_version = 106;
