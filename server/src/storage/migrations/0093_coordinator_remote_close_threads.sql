-- CDXC:Coordinators 2026-12-05 WHY:
-- Closing a coordinator now closes its threads on other computers too (they stayed open), and
-- restoring it wakes the ones that were not done. `closedWithCoordinatorAt` marks the threads on
-- another computer that close took with it, as the same column does on `coordinator_threads`
-- (0050), so the restore knows which ones to bring back.
ALTER TABLE coordinator_remote_threads ADD COLUMN closedWithCoordinatorAt TEXT;

PRAGMA user_version = 93;
