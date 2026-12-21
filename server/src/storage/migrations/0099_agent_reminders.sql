-- CDXC:Automations 2026-12-09 WHY:
-- Reminders an agent sets for itself (`ghostex reminder add`): at `dueAt` gxserver puts `message`
-- into the agent's own session (server/src/automations/reminders.rs). A new table only, so going
-- back to an older gxserver leaves it unread. `setBy` is the session's title when it was set, kept
-- so the Automations page still names it after the session is gone.
CREATE TABLE IF NOT EXISTS agent_reminders (
  reminderId TEXT PRIMARY KEY,
  number INTEGER NOT NULL,
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  agentId TEXT,
  agentSessionId TEXT,
  setBy TEXT NOT NULL DEFAULT '',
  message TEXT NOT NULL,
  dueAt TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending',
  createdAt TEXT NOT NULL,
  updatedAt TEXT NOT NULL,
  firedAt TEXT,
  deliveredSessionId TEXT,
  errorMessage TEXT
);

CREATE INDEX IF NOT EXISTS agent_reminders_status_due ON agent_reminders(status, dueAt);
CREATE INDEX IF NOT EXISTS agent_reminders_project ON agent_reminders(projectId, status);

PRAGMA user_version = 99;
