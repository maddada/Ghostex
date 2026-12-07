-- CDXC:Coordinators 2026-12-07 WHY:
-- A Being built page keeps the user's whole message it was asked for in (`request`, JSON
-- `{id, timestamp, blocks}` with its text and picture blocks), read from the coordinator's own
-- transcript, so "Read message" shows it as the chat does (server/src/coordinators/coming_pages.rs).
-- NULL until looked for, '' when it was not found. A new nullable column, so going back to an
-- older gxserver leaves it unread.
ALTER TABLE coordinator_coming_pages ADD COLUMN request TEXT;

PRAGMA user_version = 98;
