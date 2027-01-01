//! Pin, park, star, tag, snooze and wake show on the press, on a row of any computer, and a refused
//! call takes back exactly what its press showed (`sidebar_actions/press.rs`).

use ghostex_gx_core::{
    plan_remote_session_action, session_press, Core, Event, Intent, MachineId, RemoteStep,
    SessionKey,
};
use serde_json::{json, Value};

const NOW_MS: u64 = 1_790_000_000_000;
const MACHINE: &str = "remote-mac1";

fn snapshot() -> Value {
    json!({
        "revision": 1,
        "generatedAt": "2026-11-02T00:00:00.000Z",
        "projects": [{
            "projectId": "R1",
            "title": "R1",
            "path": "/Users/me/dev/R1",
            "pathState": "available",
            "groupIds": ["R1:active"],
            "sortKey": "1:R1",
            "createdAt": "2026-10-01T00:00:00.000Z",
            "updatedAt": "2026-11-02T00:00:00.000Z",
        }],
        "groups": [{
            "groupId": "R1:active",
            "projectId": "R1",
            "title": "Active",
            "sessionIds": ["RS1"],
            "sortKey": "1:R1:active",
        }],
        "sessions": [{
            "sessionId": "RS1",
            "projectId": "R1",
            "groupId": "R1:active",
            "kind": "agent",
            "surface": "workspace",
            "zmxName": "S90-RS1",
            "sortKey": "000000000000:0:1:RS1",
            "visibleInSidebarByDefault": true,
            "alias": "Session RS1",
            "activity": "idle",
            "pendingQuestionCount": 0,
            "lifecycleState": "running",
            "createdAt": "2026-11-02T00:00:00.000Z",
            "updatedAt": "2026-11-02T00:00:00.000Z",
        }],
    })
}

fn frame(server_id: &str, snapshot: Value) -> String {
    json!({
        "type": "presentationSnapshot",
        "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
        "serverId": server_id,
        "revision": 1,
        "snapshot": snapshot,
    })
    .to_string()
}

struct Host {
    core: Core,
    machine: MachineId,
    revision: i64,
}

impl Host {
    fn new(machine: MachineId) -> Self {
        let mut core = Core::new();
        core.handle_raw_frame(machine.clone(), &frame("server", snapshot()), NOW_MS)
            .expect("the frame parses");
        Self {
            core,
            machine,
            revision: 1,
        }
    }

    fn key(&self) -> SessionKey {
        SessionKey {
            machine: self.machine.clone(),
            project_id: "R1".into(),
            session_id: "RS1".into(),
        }
    }

    fn message(&self, kind: &str, field: &str, value: Value) -> Value {
        let mut message = json!({ "type": kind, "sessionId": self.key().to_sidebar_session_id() });
        message[field] = value;
        message
    }

    fn press(&mut self, message: &Value) -> ghostex_gx_core::SessionPress {
        let press = session_press(message, NOW_MS).expect("a press that shows at once");
        self.core.handle(
            Event::Intent(Intent::PatchSession {
                session: press.session.clone(),
                patch: press.patch.clone(),
            }),
            NOW_MS,
        );
        press
    }

    fn refuse(&mut self, press: &ghostex_gx_core::SessionPress) {
        self.core.handle(
            Event::Intent(Intent::TakeBackSessionPatch {
                session: press.session.clone(),
                refused: press.patch.clone(),
            }),
            NOW_MS,
        );
    }

    /// The daemon's own row arrives, with `fields` on it.
    fn daemon_says(&mut self, fields: Value) {
        self.revision += 1;
        let mut snapshot = snapshot();
        snapshot["revision"] = json!(self.revision);
        for (name, value) in fields.as_object().unwrap() {
            snapshot["sessions"][0][name] = value.clone();
        }
        let mut frame: Value = serde_json::from_str(&frame("server", snapshot)).unwrap();
        frame["revision"] = json!(self.revision);
        self.core
            .handle_raw_frame(self.machine.clone(), &frame.to_string(), NOW_MS)
            .expect("the frame parses");
    }

    /// `(pinned, parked, snoozed until)` as the sidebar shows the row.
    fn shown(&self) -> (bool, bool, Option<String>) {
        let row = self.core.presentation().session(&self.key()).unwrap();
        (row.is_pinned, row.is_parked, row.snoozed_until.clone())
    }
}

const UNTIL: &str = "2027-01-01T09:00:00.000Z";

#[test]
fn a_press_shows_at_once_and_a_refusal_takes_it_back() {
    for machine in [MachineId::Local, MachineId::Remote(MACHINE.into())] {
        let mut host = Host::new(machine);
        let untouched = (false, false, None);
        assert_eq!(host.shown(), untouched);

        let pin = host.message("setSessionPinned", "pinned", json!(true));
        let pin = host.press(&pin);
        assert_eq!(host.shown(), (true, false, None), "on the press");
        host.refuse(&pin);
        assert_eq!(host.shown(), untouched, "refused");
        assert_eq!(pin.failure_title, "Couldn't pin the chat");

        let snooze = host.message("snoozeSession", "snoozedUntil", json!(UNTIL));
        let snooze = host.press(&snooze);
        assert_eq!(host.shown(), (false, false, Some(UNTIL.into())));
        host.refuse(&snooze);
        assert_eq!(host.shown(), untouched);

        // Woken on the press, and snoozed again when that is refused.
        host.daemon_says(json!({ "snoozedUntil": UNTIL }));
        let wake = host.message("unsnoozeSession", "at", Value::Null);
        let wake = host.press(&wake);
        assert_eq!(host.shown(), untouched);
        host.refuse(&wake);
        assert_eq!(host.shown(), (false, false, Some(UNTIL.into())));
    }
}

#[test]
fn quick_presses_on_one_chat_stand_on_their_own() {
    let mut host = Host::new(MachineId::Local);
    let pin = host.message("setSessionPinned", "pinned", json!(true));
    let pin = host.press(&pin);
    let park = host.message("setSessionParked", "parked", json!(true));
    let park = host.press(&park);
    assert_eq!(host.shown(), (true, true, None), "both show");
    // An older row that knows of neither changes nothing.
    host.daemon_says(json!({ "alias": "Renamed" }));
    assert_eq!(host.shown(), (true, true, None));
    host.refuse(&park);
    assert_eq!(host.shown(), (true, false, None), "only the park goes");
    host.daemon_says(json!({ "isPinned": true }));
    host.refuse(&pin);
    assert_eq!(
        host.shown(),
        (true, false, None),
        "what the daemon says stays"
    );
}

/// Another computer's refused pin stops there and names what failed; a snooze keeps its own words.
#[test]
fn a_refusal_on_another_computer_says_so() {
    let host = Host::new(MachineId::Remote(MACHINE.into()));
    for (kind, field, value, title) in [
        (
            "setSessionPinned",
            "pinned",
            json!(true),
            "Couldn't pin the chat",
        ),
        (
            "setSessionParked",
            "parked",
            json!(true),
            "Couldn't park the chat",
        ),
        (
            "snoozeSession",
            "snoozedUntil",
            json!(UNTIL),
            "Snooze failed",
        ),
    ] {
        let plan = plan_remote_session_action(&host.message(kind, field, value), true).unwrap();
        let RemoteStep::Stopped { toast: Some(toast) } = plan.step_after(0, false) else {
            panic!("{kind} says nothing")
        };
        assert_eq!(toast.title, title);
        assert!(toast.description.is_some());
    }
}
