//! A row says what is being done to its chat until it is done or failed, and the row of a copy goes
//! again when the copy could not be made (`row_work.rs`, `sidebar_actions/fork.rs`).

use ghostex_gx_core::protocol::SessionKind;
use ghostex_gx_core::{
    build_pending_presentation_session, forked_session, ChangeSummary, Core, Event, Intent,
    MachineId, RowWork, SessionKey, SidebarInputs, SidebarViewModel,
};
use serde_json::json;

const NOW_MS: u64 = 1_790_000_000_000;

struct Host {
    core: Core,
    model: SidebarViewModel,
    /// What the list has not been told yet, as the app collects it.
    changes: ChangeSummary,
    revision: i64,
}

impl Host {
    /// One project with one chat, "Search box".
    fn new() -> Self {
        let mut host = Self {
            core: Core::new(),
            model: SidebarViewModel::default(),
            changes: ChangeSummary::default(),
            revision: 0,
        };
        host.publish("running");
        host
    }

    fn publish(&mut self, lifecycle: &str) {
        self.revision += 1;
        let at = "2026-12-24T00:00:00.000Z";
        let frame = json!({
            "type": "presentationSnapshot",
            "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
            "serverId": "server",
            "revision": self.revision,
            "snapshot": {
                "revision": self.revision, "generatedAt": at,
                "projects": [{ "projectId": "P1", "title": "Site", "path": "/home/me/site",
                    "pathState": "available", "groupIds": ["P1:active"], "sortKey": "1:P1",
                    "createdAt": at, "updatedAt": at }],
                "groups": [{ "groupId": "P1:active", "projectId": "P1", "title": "Active",
                    "sessionIds": ["G1"], "sortKey": "1:P1:active" }],
                "sessions": [{ "sessionId": "G1", "projectId": "P1", "groupId": "P1:active",
                    "kind": "agent", "surface": "workspace", "zmxName": "S1", "sortKey": "1:G1",
                    "visibleInSidebarByDefault": true, "title": "Search box",
                    "displayTitle": "Search box", "titleSource": "user", "activity": "idle",
                    "lifecycleState": lifecycle, "agentId": "claude", "agentIcon": "claude",
                    "createdAt": at, "updatedAt": at }],
            },
        });
        let output = self
            .core
            .handle_raw_frame(MachineId::Local, &frame.to_string(), NOW_MS)
            .expect("the frame parses");
        self.changes.merge(output.changes);
    }

    fn intent(&mut self, intent: Intent) {
        let output = self.core.handle(Event::Intent(intent), NOW_MS);
        self.changes.merge(output.changes);
    }

    fn say(&mut self, session: &SessionKey, work: Option<RowWork>) {
        let session = session.clone();
        self.intent(Intent::ShowRowWork { session, work });
    }

    /// The rows by title, each with what it says is being done.
    fn rows(&mut self) -> Vec<(String, Option<&'static str>)> {
        let inputs = SidebarInputs::default();
        let changes = std::mem::take(&mut self.changes);
        self.model.update(&self.core, &inputs, &changes, NOW_MS);
        let view = self.model.view();
        let sessions = view.groups.iter().flat_map(|group| &group.core.sessions);
        let mut rows: Vec<_> = sessions
            .map(|session| {
                let work = session.row.work_in_progress.map(RowWork::label);
                (session.row.display_title.clone(), work)
            })
            .collect();
        rows.sort();
        rows
    }
}

fn chat() -> SessionKey {
    SessionKey::local("P1", "G1")
}

#[test]
fn the_words_show_until_it_is_done_or_failed() {
    let mut host = Host::new();
    let plain = [("Search box".to_string(), None)];
    assert_eq!(host.rows(), plain);

    host.say(&chat(), Some(RowWork::Moving));
    assert_eq!(host.rows()[0].1, Some("Moving…"));
    // It failed: the words go and the row is as it was.
    host.say(&chat(), None);
    assert_eq!(host.rows(), plain);
}

#[test]
fn a_row_is_asleep_only_when_gxserver_says_so() {
    let mut host = Host::new();
    host.say(&chat(), Some(RowWork::GoingToSleep));
    assert_eq!(host.rows()[0].1, Some("Going to sleep…"));
    let row = host.core.presentation().session(&chat()).unwrap();
    assert_eq!(row.lifecycle_state.as_str(), "running");
    drop(row);

    host.publish("sleeping");
    assert_eq!(host.rows()[0].1, None, "the row shows it sleeps");
}

#[test]
fn a_copy_that_could_not_be_made_leaves_no_row() {
    let mut host = Host::new();
    let copy = SessionKey::local("P1", "pending-1");
    let title = "Fork: Search box";
    let row = build_pending_presentation_session(
        "P1",
        &copy.session_id,
        SessionKind::Agent,
        title,
        false,
        Some("claude"),
        Some("claude"),
        None,
        NOW_MS,
    );
    host.intent(Intent::StagePendingSession {
        session: copy.clone(),
        row: Box::new(row),
        expires_at_ms: NOW_MS + 30_000,
        focus: false,
    });
    host.say(&copy, Some(RowWork::BeingMade));
    let making = [
        (title.to_string(), Some("Being made…")),
        ("Search box".to_string(), None),
    ];
    assert_eq!(host.rows(), making);

    // An answer that names no session is a failure too.
    let nameless = json!({ "fork": { "session": { "sessionId": " " } } });
    assert_eq!(forked_session(&chat(), &nameless), None);
    host.say(&copy, None);
    host.intent(Intent::RemovePendingSession { session: copy });
    assert_eq!(host.rows(), [("Search box".to_string(), None)]);
}

/// Waking says so until the row is awake, and a Full Reload until it is over: the row sleeps and
/// wakes in between.
#[test]
fn a_row_says_that_it_wakes_or_reloads() {
    let mut host = Host::new();
    let chat = SessionKey::local("P1", "G1");
    host.publish("sleeping");
    host.say(&chat, Some(RowWork::WakingUp));
    assert_eq!(host.rows()[0].1, Some("Waking up…"));
    host.publish("running");
    assert_eq!(host.rows()[0].1, None, "awake before the call answered");
    host.say(&chat, Some(RowWork::Reloading));
    for lifecycle in ["sleeping", "running"] {
        host.publish(lifecycle);
        assert_eq!(host.rows()[0].1, Some("Reloading…"), "{lifecycle}");
    }
    host.say(&chat, None);
    assert_eq!(host.rows()[0].1, None);
}
