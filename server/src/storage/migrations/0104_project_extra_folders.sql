-- CDXC:Projects 2026-12-15 WHY:
-- A project's extra folders (server/src/domain/project_folders.rs): absolute paths the project
-- covers beside its main folder (`path`). Added with a default so an older gxserver reading this
-- database keeps working and simply ignores the list.
ALTER TABLE projects ADD COLUMN extraFoldersJson TEXT NOT NULL DEFAULT '[]';

PRAGMA user_version = 104;
