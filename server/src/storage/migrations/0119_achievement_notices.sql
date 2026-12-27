-- CDXC:Achievements 2026-12-27 WHY:
-- When an app showed the small notice about a newly earned badge (server/src/achievements/notices.rs).
-- They are shown minutes apart, so which one was shown is kept. A new column with no default, so an
-- older gxserver leaves it alone.
ALTER TABLE achievements ADD COLUMN noticeAt TEXT;

PRAGMA user_version = 119;
