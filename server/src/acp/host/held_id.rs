//! Repeats a conversation id gxserver left out while the session was switching its agent.
//!
//! CDXC:SessionChat 2026-12-29 WHY:
//! "Use another agent" on the phone, seen live: the waiting message reached Claude and Claude answered, but the chat stayed on "starting", showed no answer and offered to send the message again. While a session switches its agent, gxserver takes no conversation id from anyone, so that the old agent's cannot land on the new agent's row (agents/draft_switch.rs). An agent that starts and answers before the switch has ended (within about 0.3 s) reported its id only then; gxserver answered the report as taken, and nothing repeated it until the chat closed.
//! The report itself was applied, so only the id is sent again: a repeated `Stop` would announce the finished turn twice. The old agent cannot repeat its id onto the new row, because a switch ends only after the old agent's host is gone.
//! SEE-ALSO: server/src/acp/activity_report.rs (when it is tried again).

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::agents::CONVERSATION_ID_HELD_KEY;

/// An event name no activity rule knows, so the event carries the id and nothing else.
const CONVERSATION_ID_EVENT: &str = "ConversationId";

/// The last report whose id was left out, without its time.
#[derive(Clone, Default)]
pub(super) struct HeldId(Arc<Mutex<Option<Value>>>);

impl HeldId {
    /// Sends the report, or only its id when the rest of the same report was applied before.
    /// Whether gxserver took all of it.
    pub(super) fn report(
        &self,
        params: Value,
        send: impl FnOnce(Value) -> Result<Value, String>,
    ) -> bool {
        let mut held = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let mut report = params.clone();
        if let Some(report) = report.as_object_mut() {
            report.remove("timestamp");
        }
        let repeated = held.as_ref() == Some(&report);
        let Ok(answer) = send(if repeated { id_only(&params) } else { params }) else {
            return false;
        };
        let left_out = answer
            .pointer(&format!("/result/{CONVERSATION_ID_HELD_KEY}"))
            .and_then(Value::as_bool)
            == Some(true);
        *held = left_out.then_some(report);
        !left_out
    }
}

fn id_only(params: &Value) -> Value {
    let mut only = json!({ "eventName": CONVERSATION_ID_EVENT });
    for key in [
        "projectId",
        "sessionId",
        "agentName",
        "agentSessionId",
        "agentSessionPath",
        "timestamp",
    ] {
        if let Some(value) = params.get(key) {
            only[key] = value.clone();
        }
    }
    only
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(timestamp: i64) -> Value {
        json!({
            "projectId": "P1", "sessionId": "G1", "agentName": "claude", "eventName": "Stop",
            "status": "idle", "agentSessionId": "a1", "timestamp": timestamp,
        })
    }

    #[test]
    fn a_left_out_id_is_repeated_without_the_finished_turn() {
        let held = HeldId::default();
        let left_out = || Ok(json!({ "result": { CONVERSATION_ID_HELD_KEY: true } }));
        let taken = || Ok(json!({ "result": { "changed": true } }));

        assert!(!held.report(stop(1), |sent| {
            assert_eq!(sent["eventName"], "Stop");
            left_out()
        }));
        for timestamp in [2, 3] {
            assert!(!held.report(stop(timestamp), |sent| {
                assert_eq!(sent["eventName"], CONVERSATION_ID_EVENT);
                assert_eq!(sent["agentSessionId"], "a1");
                assert_eq!(sent.get("status"), None);
                left_out()
            }));
        }
        // An answer that never came keeps what is still to be sent.
        assert!(!held.report(stop(4), |_| Err("timed out".to_string())));
        assert!(held.report(stop(5), |sent| {
            assert_eq!(sent["eventName"], CONVERSATION_ID_EVENT);
            taken()
        }));
        // The next turn's end is reported whole again.
        assert!(held.report(stop(6), |sent| {
            assert_eq!(sent["eventName"], "Stop");
            taken()
        }));
    }

    #[test]
    fn a_change_while_the_id_is_left_out_is_reported_whole() {
        let held = HeldId::default();
        let left_out = || Ok(json!({ "result": { CONVERSATION_ID_HELD_KEY: true } }));
        assert!(!held.report(stop(1), |_| left_out()));
        let mut working = stop(2);
        working["eventName"] = json!("UserPromptSubmit");
        assert!(!held.report(working, |sent| {
            assert_eq!(sent["eventName"], "UserPromptSubmit");
            left_out()
        }));
    }
}
