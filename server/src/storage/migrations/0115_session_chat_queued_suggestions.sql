-- CDXC:Coordinators 2026-12-27 WHY:
-- The suggestions a row of the chat's queue holds, as JSON
-- (server/src/session_chat_queue_suggestions.rs); NULL for a message. An older gxserver reading
-- this database sees an ordinary message with the same words and sends it once.
ALTER TABLE session_chat_queued_prompts ADD COLUMN suggestions TEXT;

PRAGMA user_version = 115;
