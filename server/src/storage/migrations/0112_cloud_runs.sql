-- CDXC:CloudBoxes 2026-12-25 WHY:
-- `ghostex cloud run` (server/src/cloud_boxes/runs/): the projects the user allowed, the boxes that
-- run their heavy commands, those commands, and the daily limit. Kept apart from cloud_boxes, whose
-- rows an older Ghostex lists as boxes with sessions on them. No key is stored here.
CREATE TABLE IF NOT EXISTS cloud_run_projects (
  projectKey TEXT PRIMARY KEY NOT NULL,
  rowJson TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS cloud_run_boxes (
  boxId TEXT PRIMARY KEY NOT NULL,
  deletedMs INTEGER,
  rowJson TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS cloud_run_runs (
  runId TEXT PRIMARY KEY NOT NULL,
  startedMs INTEGER NOT NULL,
  ended INTEGER NOT NULL DEFAULT 0 CHECK (ended IN (0, 1)),
  rowJson TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS cloud_run_runs_started ON cloud_run_runs (startedMs);

CREATE TABLE IF NOT EXISTS cloud_run_settings (
  key TEXT PRIMARY KEY NOT NULL,
  value TEXT NOT NULL
);

PRAGMA user_version = 112;
