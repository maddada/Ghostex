-- Additive: who ever opened a new chat (server/src/new_chat_openers.rs). The row with an empty
-- `openedBy` is written with the chat itself and says that the others are complete; a chat without
-- it was made by an older gxserver. The rows go and move with the chat.
CREATE TABLE IF NOT EXISTS new_chat_openers (
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  openedBy TEXT NOT NULL,
  PRIMARY KEY (projectId, sessionId, openedBy),
  FOREIGN KEY (projectId, sessionId) REFERENCES sessions(projectId, sessionId)
    ON DELETE CASCADE ON UPDATE CASCADE
);

PRAGMA user_version = 120;
