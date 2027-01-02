-- Additive: the commands an agent left running with `ghostex wait --wake-me`
-- (server/src/kept_commands/). `state` is starting, running or ended. The command line is not
-- stored. No foreign keys, like session_inbox_deliveries: a closed chat's command is still ended.
CREATE TABLE IF NOT EXISTS session_kept_commands (
  commandId TEXT PRIMARY KEY,
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  botId TEXT,
  reason TEXT NOT NULL,
  state TEXT NOT NULL,
  runnerPid INTEGER,
  runnerBirth TEXT,
  stopBy TEXT,
  stopAtMs INTEGER,
  startedAtMs INTEGER NOT NULL,
  untilMs INTEGER NOT NULL,
  endedAtMs INTEGER
);

CREATE INDEX IF NOT EXISTS idx_session_kept_commands_state
  ON session_kept_commands (state, endedAtMs);

PRAGMA user_version = 124;
