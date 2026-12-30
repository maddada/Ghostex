-- Additive: what a chat's threads sent to its Inbox (server/src/inbox_deliveries.rs), so the chat
-- keeps a card for each where it arrived after the Inbox itself let it go. Live pages have their
-- own index (session_chat_resources) and are not repeated here. No foreign keys, like
-- session_secret_lines.
CREATE TABLE IF NOT EXISTS session_inbox_deliveries (
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  deliveryId TEXT NOT NULL,
  place TEXT NOT NULL,
  kind TEXT NOT NULL,
  title TEXT NOT NULL,
  thread TEXT NOT NULL DEFAULT '',
  threadRef TEXT NOT NULL DEFAULT '',
  pageId TEXT NOT NULL DEFAULT '',
  outcome TEXT NOT NULL DEFAULT '',
  answer TEXT NOT NULL DEFAULT '',
  atMs INTEGER NOT NULL,
  settledAtMs INTEGER,
  PRIMARY KEY (projectId, sessionId, deliveryId)
);

CREATE INDEX IF NOT EXISTS idx_session_inbox_deliveries_session
  ON session_inbox_deliveries (projectId, sessionId, atMs);

PRAGMA user_version = 123;
