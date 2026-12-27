-- CDXC:SessionChat 2026-12-27 WHY:
-- Issue #2774: failing model and effort changes tracked their 30-second deadline only in memory
-- and never transitioned the queued row to `failed`, so a permanent refusal or a server restart
-- kept the first message waiting indefinitely on "Changing model". Persisting when the change
-- first failed lets the 30-second limit hold across restarts while staying backwards compatible
-- with older gxserver versions on rollback (additive NOT NULL column with DEFAULT 0).
ALTER TABLE session_chat_model_selections ADD COLUMN failingSince INTEGER NOT NULL DEFAULT 0;

PRAGMA user_version = 117;
