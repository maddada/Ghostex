-- CDXC:SessionLinks 2026-12-27 WHY:
-- What an open session's transcript said about its links, and the length it was read to
-- (server/src/session_links/stored_scans.rs). Kept only in memory, every gxserver start read the
-- transcripts of all open sessions from their beginning again: 17.8 GB on one real computer, over
-- an hour and a half. Losing a row only costs reading that transcript once more.
CREATE TABLE IF NOT EXISTS session_link_scans (
  path TEXT PRIMARY KEY NOT NULL,
  rowJson TEXT NOT NULL
);

PRAGMA user_version = 116;
