-- Additive: who asked for each compaction (server/src/chat_compactions.rs), so a chat can say why it
-- was compacted. Requests hold a sent /compact until its transcript rows are seen; rows hold what a
-- transcript row was found to be. No message text. No foreign keys, like session_secret_lines.
CREATE TABLE IF NOT EXISTS chat_compaction_requests (
  requestId INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  cause TEXT NOT NULL,
  atMs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_chat_compaction_requests_session
  ON chat_compaction_requests (projectId, sessionId, atMs);

CREATE TABLE IF NOT EXISTS chat_compaction_rows (
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  rowId TEXT NOT NULL,
  cause TEXT NOT NULL,
  atMs INTEGER NOT NULL,
  PRIMARY KEY (projectId, sessionId, rowId)
);

CREATE INDEX IF NOT EXISTS idx_chat_compaction_rows_row
  ON chat_compaction_rows (rowId);

-- A /compact Ghostex queued for a sleeping or busy agent keeps its reason until it is typed.
ALTER TABLE session_chat_queued_prompts ADD COLUMN compactReason TEXT;

PRAGMA user_version = 107;
