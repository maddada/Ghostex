-- Additive: which agent a thread runs on, kept with what it sent (server/src/inbox_deliveries.rs),
-- so its row in the coordinator's chat still has that agent's logo once the thread is closed, and
-- the pull request a row is about. An older gxserver leaves all three empty.
ALTER TABLE session_inbox_deliveries ADD COLUMN agent TEXT NOT NULL DEFAULT '';
ALTER TABLE session_inbox_deliveries ADD COLUMN link TEXT NOT NULL DEFAULT '';
ALTER TABLE coordinator_remote_threads ADD COLUMN agent TEXT NOT NULL DEFAULT '';

-- The rows from before, as `agent_of` in inbox_deliveries.rs reads a thread on this computer.
UPDATE session_inbox_deliveries SET agent = COALESCE((
  SELECT COALESCE(
    NULLIF(TRIM(CASE WHEN json_valid(launchSettingsJson)
                     THEN json_extract(launchSettingsJson, '$.icon') END), ''),
    agentId)
  FROM sessions
  WHERE projectId = substr(threadRef, 1, instr(threadRef, ':') - 1)
    AND sessionId = substr(threadRef, instr(threadRef, ':') + 1)
), '') WHERE instr(threadRef, ':') > 0;

PRAGMA user_version = 125;
