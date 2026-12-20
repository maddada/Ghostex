-- CDXC:LeadLinks 2026-12-16 WHY:
-- GitHub #1697, item 3: a link set up with `--report-marker <word>` forwards a finished turn only
-- when its final message starts with that word (server/src/server/lead_runtime.rs). NULL (every
-- link before this, and every link without the flag) forwards every finished turn the lead
-- started, as before. A nullable column, so an older gxserver reading this database ignores it
-- and forwards every turn.
ALTER TABLE lead_links ADD COLUMN reportMarker TEXT;

PRAGMA user_version = 105;
