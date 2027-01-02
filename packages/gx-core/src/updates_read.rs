//! Telling another computer that a chat's updates were read here.
//!
//! A chat's computer clears its updates dot once it hears that the user has the chat in front of
//! them. Its own app reports what is on screen (`/api/reportClientActivity`), and gxserver takes
//! that from its own computer only, so for a chat of another computer the app sends that computer
//! the "seen" a click on a finished chat sends (`/api/updateAgentActivity`, `acknowledge`).
//!
//! CDXC:Coordinators 2027-01-02 WHY:
//! A click sends that "seen" only for a chat in `attention`. A coordinator with nothing but updates
//! is idle, so opened from another computer its blue dot stayed however often the user read it.

use std::collections::HashMap;

use ghostex_gx_protocol::{PresentationSession, SessionActivity};

use crate::keys::SessionKey;

/// How long after a "seen" the dot may still be there before it is sent again.
const SEND_AGAIN_MS: u64 = 30_000;

/// Which updates this app already said were read.
#[derive(Debug, Default)]
pub struct UpdatesRead {
    /// The updates' time and when they were reported.
    sent: HashMap<SessionKey, (String, u64)>,
}

impl UpdatesRead {
    /// Whether to tell `session`'s computer now that the user, who has it on screen, read its
    /// updates. Remembers a yes, so the many frames that ask send one report.
    pub fn take(&mut self, session: &SessionKey, row: &PresentationSession, now_ms: u64) -> bool {
        let Some(updates_at) = row
            .unseen_news_at
            .as_ref()
            .filter(|_| !session.machine.is_local())
        else {
            self.sent.remove(session);
            return false;
        };
        // "Seen" also ends the chat's state: a running turn must keep its own, and a finished one
        // is seen by opening it (`attention.rs`), not by standing in a pane beside the open chat.
        if matches!(
            row.activity,
            SessionActivity::Working | SessionActivity::Attention
        ) {
            return false;
        }
        if self.sent.get(session).is_some_and(|(at, sent_ms)| {
            at == updates_at && now_ms.saturating_sub(*sent_ms) < SEND_AGAIN_MS
        }) {
            return false;
        }
        self.sent
            .insert(session.clone(), (updates_at.clone(), now_ms));
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    fn row(activity: &str, updates_at: Option<&str>) -> PresentationSession {
        let mut row = json!({
            "sessionId": "G1",
            "projectId": "P1",
            "groupId": "P1:active",
            "kind": "agent",
            "surface": "workspace",
            "zmxName": "S90-P1-G1",
            "sortKey": "000000000000:0:1:G1",
            "visibleInSidebarByDefault": true,
            "alias": "G1",
            "activity": activity,
            "lifecycleState": "running",
            "title": "Lead",
            "displayTitle": "Lead",
            "providerSessionExists": true,
        });
        if let Some(at) = updates_at {
            row["unseenNewsAt"] = Value::from(at);
        }
        serde_json::from_value(row).expect("the row parses")
    }

    fn remote() -> SessionKey {
        SessionKey::remote("mac", "P1", "G1")
    }

    #[test]
    fn updates_read_on_another_computer_are_reported_once() {
        let mut read = UpdatesRead::default();
        let updated = row("idle", Some("2027-01-02T10:00:00Z"));
        assert!(read.take(&remote(), &updated, 1_000));
        // Every frame that still draws the dot until the other computer answers.
        assert!(!read.take(&remote(), &updated, 1_016));
        // The dot is still there much later: the report was lost.
        assert!(read.take(&remote(), &updated, 1_000 + SEND_AGAIN_MS));
        // Newer updates while the chat stays open.
        let newer = row("idle", Some("2027-01-02T10:05:00Z"));
        assert!(read.take(&remote(), &newer, 1_100 + SEND_AGAIN_MS));
    }

    #[test]
    fn a_running_or_finished_turn_keeps_its_state() {
        let mut read = UpdatesRead::default();
        let at = Some("2027-01-02T10:00:00Z");
        assert!(!read.take(&remote(), &row("working", at), 1_000));
        assert!(!read.take(&remote(), &row("attention", at), 1_000));
        // Idle again with the updates still unread.
        assert!(read.take(&remote(), &row("idle", at), 1_001));
    }

    #[test]
    fn nothing_is_sent_without_updates_or_for_this_computer() {
        let mut read = UpdatesRead::default();
        assert!(!read.take(&remote(), &row("idle", None), 1_000));
        let local = SessionKey::local("P1", "G1");
        let updated = row("idle", Some("2027-01-02T10:00:00Z"));
        assert!(!read.take(&local, &updated, 1_000));
    }
}
