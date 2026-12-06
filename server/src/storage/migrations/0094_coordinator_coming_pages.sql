-- CDXC:Coordinators 2026-12-06 WHY:
-- The Live pages a coordinator's user asked for that are not shown yet ("Being built" in the
-- Inbox, server/src/coordinators/coming_pages.rs). A row is added when a thread is started for a
-- page (its brief asks for one, or `start-thread --page`) or the coordinator adds its own coming
-- page, and leaves the list when the page is shown (`shownAt`) or the user drops it (`droppedAt`).
-- `builder*` is who makes it: a thread, a thread on another computer (`builderServerId`), or the
-- coordinator itself. A new table, so going back to an older gxserver leaves it unread.
CREATE TABLE IF NOT EXISTS coordinator_coming_pages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  coordinatorProjectId TEXT NOT NULL,
  coordinatorSessionId TEXT NOT NULL,
  builderServerId TEXT,
  builderProjectId TEXT NOT NULL,
  builderSessionId TEXT NOT NULL,
  title TEXT NOT NULL,
  ask TEXT NOT NULL DEFAULT '',
  source TEXT NOT NULL DEFAULT '',
  askedAt TEXT NOT NULL,
  shownAt TEXT,
  shownPageId TEXT,
  droppedAt TEXT
);

CREATE INDEX IF NOT EXISTS idx_coordinator_coming_pages_open
  ON coordinator_coming_pages(coordinatorProjectId, coordinatorSessionId)
  WHERE shownAt IS NULL AND droppedAt IS NULL;

PRAGMA user_version = 94;
