-- CDXC:LeadLinks 2026-12-03 WHY:
-- GitHub #985: a linked Claude Code session that ends the lead's turn waiting on a background
-- agent writes its real answer in a later turn, started by the agent's hand-back, not by anyone
-- typing. `reportedOwedSince` keeps the `owedSince` of the turn last reported, so the watcher can
-- find the lead's message again and report that later turn as the same task's continuation.
ALTER TABLE lead_links ADD COLUMN reportedOwedSince TEXT;

PRAGMA user_version = 91;
