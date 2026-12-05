-- CDXC:Coordinators 2026-12-06 WHY (work-items review Card 1):
-- Record every real user message to a coordinator as a request (R<n>) so asks cannot vanish,
-- link requests as per-ask checklist rows on work items, store multiple links and earlier-ask
-- history, and archive finished items past 14 days as one-line summaries instead of deleting them.
CREATE TABLE IF NOT EXISTS coordinator_user_requests (
  coordinatorProjectId TEXT NOT NULL,
  coordinatorSessionId TEXT NOT NULL,
  requestNumber INTEGER NOT NULL,
  text TEXT NOT NULL,
  createdAt TEXT NOT NULL,
  skippedReason TEXT NOT NULL DEFAULT '',
  skippedAt TEXT,
  PRIMARY KEY (coordinatorProjectId, coordinatorSessionId, requestNumber)
);

CREATE TABLE IF NOT EXISTS coordinator_work_archive (
  coordinatorProjectId TEXT NOT NULL,
  coordinatorSessionId TEXT NOT NULL,
  itemNumber INTEGER NOT NULL,
  title TEXT NOT NULL,
  summary TEXT NOT NULL DEFAULT '',
  landed TEXT NOT NULL DEFAULT '',
  requestsText TEXT NOT NULL DEFAULT '',
  createdAt TEXT NOT NULL,
  finishedAt TEXT NOT NULL,
  PRIMARY KEY (coordinatorProjectId, coordinatorSessionId, itemNumber)
);

ALTER TABLE coordinator_work_items ADD COLUMN requestsJson TEXT NOT NULL DEFAULT '[]';
ALTER TABLE coordinator_work_items ADD COLUMN linksJson TEXT NOT NULL DEFAULT '[]';
ALTER TABLE coordinator_work_items ADD COLUMN askedBefore TEXT NOT NULL DEFAULT '';

PRAGMA user_version = 96;
