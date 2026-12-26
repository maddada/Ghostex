-- CDXC:Achievements 2026-12-27 WHY:
-- What the user has done in Ghostex so far (server/src/achievements/): one row per achievement that
-- has started. `fromPast` marks one that was already reached before this gxserver first counted, so
-- it is never announced or sent as newly earned. `achievement_state` holds the marker of that first
-- count and how the sidebar's Getting started card was left. New tables, so an older gxserver
-- leaves them unread.
CREATE TABLE IF NOT EXISTS achievements (
  id TEXT PRIMARY KEY NOT NULL,
  progress INTEGER NOT NULL DEFAULT 0,
  earnedAt TEXT,
  fromPast INTEGER NOT NULL DEFAULT 0 CHECK (fromPast IN (0, 1))
);

CREATE TABLE IF NOT EXISTS achievement_state (
  key TEXT PRIMARY KEY NOT NULL,
  value TEXT NOT NULL
);

PRAGMA user_version = 115;
