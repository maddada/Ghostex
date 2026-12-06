-- CDXC:Coordinators 2026-12-06 WHY (work-items review Card 6):
-- Record where a finished work item actually landed (`main`, `app`, `release`, `phone`, `none`,
-- or `""` for older items and user card drags), so items finished on `main` show as "in your app
-- after the next rebuild" until Ghostex is rebuilt.
ALTER TABLE coordinator_work_items ADD COLUMN landed TEXT NOT NULL DEFAULT '';

PRAGMA user_version = 95;
