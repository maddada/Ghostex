-- CDXC:Coordinators 2026-12-06 WHY (work-items review Q637 & Q638):
-- `userSeenAt` tracks finished items already reviewed by the user so the Work panel can show a
-- single "N finished since you looked" bar at the top until marked seen.
-- `parentNumber` enables optional one-level parent grouping (`--parent W<n>`) so a release or
-- multi-part feature nests its child items under one card instead of packing one long title.
ALTER TABLE coordinator_work_items ADD COLUMN userSeenAt TEXT;
ALTER TABLE coordinator_work_items ADD COLUMN parentNumber INTEGER;

PRAGMA user_version = 97;
