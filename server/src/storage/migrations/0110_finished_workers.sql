-- CDXC:Coordinators 2026-12-24 WHY:
-- What the pass that closes finished workers must remember across restarts, by worker: a table of
-- its own because a worker on another computer has no `coordinator_threads` row. `serverId` is '' for
-- a worker on this computer. Each mark holds the Mark Done time it was made for, so a worker that is
-- picked up again and finishes again starts afresh: `closedFor` (it was closed after that finish; one
-- opened again since stays open), `keepOpenFor` (marked done with keep open), `askedFor` (its open
-- points went to the Inbox), `heldFor` (its coordinator was told what keeps it open) and `oldFor` (it
-- finished before the pass first ran, and nobody kept it open on purpose).
CREATE TABLE IF NOT EXISTS finished_workers (
  serverId TEXT NOT NULL DEFAULT '',
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  closedFor TEXT,
  keepOpenFor TEXT,
  askedFor TEXT,
  heldFor TEXT,
  oldFor TEXT,
  updatedAt TEXT NOT NULL,
  PRIMARY KEY (serverId, projectId, sessionId)
);

PRAGMA user_version = 110;
