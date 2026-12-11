-- CDXC:SessionChat 2026-12-12 WHY:
-- A queued message the user paused (server/src/session_chat_queue.rs `set_prompt_paused`): it
-- stays at the bottom of the queue and never sends on its own until resumed. Added with a
-- default so an older gxserver reading this database keeps working.
ALTER TABLE session_chat_queued_prompts ADD COLUMN paused INTEGER NOT NULL DEFAULT 0;

PRAGMA user_version = 102;
