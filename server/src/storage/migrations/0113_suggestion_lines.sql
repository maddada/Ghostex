-- Additive: suggestions agents wrote only in a report (server/src/session_needs_you/
-- suggestion_lines.rs), so the next agent that comes across the same thing is told it was there
-- before. `projectId` is the main project, also for a worktree's chat; `card` is the Inbox card a
-- line became part of. No foreign keys: a line outlives its chat.
CREATE TABLE IF NOT EXISTS suggestion_lines (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId TEXT NOT NULL,
  sessionProjectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  name TEXT NOT NULL DEFAULT '',
  wordsKey TEXT NOT NULL,
  title TEXT NOT NULL,
  detail TEXT NOT NULL DEFAULT '',
  at TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT '',
  card TEXT NOT NULL DEFAULT '',
  UNIQUE (sessionProjectId, sessionId, wordsKey)
);
CREATE INDEX IF NOT EXISTS suggestion_lines_by_project ON suggestion_lines (projectId, at);

PRAGMA user_version = 113;
