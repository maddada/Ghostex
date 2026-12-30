-- CDXC:SessionChat 2026-12-29 WHY:
-- What the user was writing when a tapped answer took its place in the chat box
-- (server/src/session_chat_queue.rs `comes_back`): it goes back there once the answers are sent.
-- An older gxserver reading this database keeps it as the paused message it also is.
ALTER TABLE session_chat_queued_prompts ADD COLUMN comesBack INTEGER NOT NULL DEFAULT 0;

PRAGMA user_version = 122;
