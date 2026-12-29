-- CDXC:Coordinators 2026-12-29 WHY:
-- How far each move of a coordinator to another computer is (server/src/coordinator_move/), on the
-- computer it leaves (`old`) and the one it goes to (`new`): a move goes on after either of them
-- stopped, or the connection dropped, only from what is written here. A row is never deleted: a move
-- that was refused or ended stays so for a late second try. The index allows one open move of a chat.
CREATE TABLE IF NOT EXISTS coordinator_moves (
  moveId TEXT PRIMARY KEY,
  side TEXT NOT NULL CHECK (side IN ('old', 'new', 'copy')),
  state TEXT NOT NULL,
  projectId TEXT NOT NULL,
  sessionId TEXT NOT NULL,
  otherJson TEXT NOT NULL DEFAULT '{}',
  keyText TEXT,
  keyHash TEXT NOT NULL DEFAULT '',
  seal TEXT NOT NULL DEFAULT '',
  countsJson TEXT NOT NULL DEFAULT '{}',
  lineJson TEXT NOT NULL DEFAULT '[]',
  heldBy TEXT NOT NULL DEFAULT '',
  holdUntilMs INTEGER NOT NULL DEFAULT 0,
  createdAt TEXT NOT NULL,
  updatedAt TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_coordinator_moves_session
  ON coordinator_moves(projectId, sessionId);

CREATE UNIQUE INDEX IF NOT EXISTS idx_coordinator_moves_one_open
  ON coordinator_moves(projectId, sessionId)
  WHERE state IN ('packed', 'released', 'received');

PRAGMA user_version = 120;
