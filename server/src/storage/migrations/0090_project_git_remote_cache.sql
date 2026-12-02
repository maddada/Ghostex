-- Additive cache of last-known project git origin URL and repository root path so a restarted
-- gxserver publishes cross-machine project identity on its first presentation snapshot instead of
-- waiting for background git probes. No foreign keys so parked or removed projects never cascade.
CREATE TABLE IF NOT EXISTS project_git_remote_cache (
  familyRootPath TEXT PRIMARY KEY,
  isGitRepo INTEGER NOT NULL CHECK (isGitRepo IN (0, 1)),
  originUrl TEXT,
  repositoryRootPath TEXT,
  updatedAt TEXT NOT NULL
);

PRAGMA user_version = 90;
