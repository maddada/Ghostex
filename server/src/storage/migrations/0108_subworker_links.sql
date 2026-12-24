-- CDXC:SubworkerSessions 2026-12-24 WHY:
-- A session an agent opened (a subworker) folds under the session that opened it, so it needs a record
-- of who that was. A table of its own, not `lead_links` or `coordinator_threads`: a subworker sends its
-- opener no turn reports and holds no work items, which every reader of those two assumes.
-- `serverId` is '' for a subworker on this computer, else the computer it runs on (the opener's
-- computer keeps the link). `state` is what the watcher last saw. `closedAt` is set once the subworker
-- closed; one opened again after that is never closed by itself. Keyed by session with no foreign
-- key, like `lead_links` (0084).
CREATE TABLE IF NOT EXISTS subworker_links (
  serverId TEXT NOT NULL DEFAULT '',
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  openerProjectId TEXT NOT NULL,
  openerSessionId TEXT NOT NULL,
  title TEXT NOT NULL DEFAULT '',
  state TEXT NOT NULL DEFAULT 'working',
  reportedPromptKey TEXT,
  closedAt TEXT,
  createdAt TEXT NOT NULL,
  updatedAt TEXT NOT NULL,
  PRIMARY KEY (serverId, projectId, sessionId)
);

CREATE INDEX IF NOT EXISTS idx_subworker_links_opener ON subworker_links(openerProjectId, openerSessionId);

PRAGMA user_version = 108;
