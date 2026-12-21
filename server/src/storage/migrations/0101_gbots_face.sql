-- CDXC:GBots 2026-12-10 WHY:
-- The GBots space (server/src/gbots/look.rs): each GBot's face (`ghost:<expression>`,
-- `emoji:<emoji>` or `picture`; empty means a ghost picked from its id), the small picture it
-- shows when its face is `picture` (a data URL), and when it was pinned to the top of the list.
ALTER TABLE gbots_bots ADD COLUMN face TEXT;
ALTER TABLE gbots_bots ADD COLUMN picture TEXT;
ALTER TABLE gbots_bots ADD COLUMN pinnedAt TEXT;

PRAGMA user_version = 101;
