-- Import Chats (server/src/chat_import): one row per chat brought in from Claude Code, the Claude
-- desktop app or T3 Code, keyed by the source and its own id, so a Re-import shows only new chats
-- and never brings one in twice. Additive; no foreign keys, so closing or removing the imported
-- session keeps its receipt.
CREATE TABLE IF NOT EXISTS chat_import_receipts (
  source TEXT NOT NULL,
  nativeId TEXT NOT NULL,
  agentSessionId TEXT,
  projectId TEXT,
  sessionId TEXT,
  readOnly INTEGER NOT NULL DEFAULT 0 CHECK (readOnly IN (0, 1)),
  importedAt TEXT NOT NULL,
  PRIMARY KEY (source, nativeId)
);

PRAGMA user_version = 91;
