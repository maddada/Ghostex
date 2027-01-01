-- CDXC:GBots 2026-12-25 WHY:
-- 1 while a GBot follows the computer's (or its project's) permission level instead of having one
-- of its own (server/src/gbots/level.rs). `approval` then stays `ask`, so a Ghostex from before
-- this column, which reads only `approval`, asks first. GBots from before keep their own level:
-- the table never said whether a person picked it.
ALTER TABLE gbots_bots ADD COLUMN followsLevel INTEGER NOT NULL DEFAULT 0;

PRAGMA user_version = 111;
