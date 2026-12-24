-- Additive: what agents changed in Ghostex for the user (server/src/agent_controls/changes.rs), so
-- the user sees who changed what and can undo it. `target` is what changed as JSON; `before` and
-- `after` are its values as JSON. No foreign keys: a change outlives the chat that made it.
CREATE TABLE IF NOT EXISTS agent_changes (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  atMs INTEGER NOT NULL,
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  who TEXT NOT NULL,
  title TEXT NOT NULL,
  detail TEXT NOT NULL,
  target TEXT NOT NULL,
  before TEXT NOT NULL,
  after TEXT NOT NULL,
  undoneAtMs INTEGER,
  undoneBy TEXT
);

-- The network card addresses connected computers report, so one that sleeps can be woken
-- (server/src/agent_controls/wake.rs); comma separated.
CREATE TABLE IF NOT EXISTS known_computers (
  serverId TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  wakeAddresses TEXT NOT NULL,
  updatedAtMs INTEGER NOT NULL
);

PRAGMA user_version = 108;
