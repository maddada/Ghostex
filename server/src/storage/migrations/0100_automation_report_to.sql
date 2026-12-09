-- CDXC:Automations 2026-12-09 DECISION (GitHub #1459, Q1068-Q1072):
-- Optional JSON `reportToJson` on each automation definition naming where finished runs with
-- findings, errors, or questions report (`{"kind":"user"|"chief"|"projectCoordinator"}` or
-- `{"kind":"session","projectId":"...","sessionId":"...","title":"..."}`). NULL keeps existing
-- automations on direct user notifications ("Just me (sidebar)"), and older gxserver builds
-- safely leave the nullable column unread.
ALTER TABLE automations ADD COLUMN reportToJson TEXT;

PRAGMA user_version = 100;
