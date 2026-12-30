//! A terminal an agent opened says on its hover card which chat opened it.

use ghostex_gx_protocol::PresentationSession;
use serde_json::json;

use super::rows::{session_row, RowContext};
use super::tags::TagCatalog;
use crate::keys::{MachineId, SessionKey};
use crate::presentation_store::{PresentationStore, SnapshotOrigin};

fn tooltip(opened_by: Option<&str>) -> String {
    let session = |id: &str, title: &str| {
        json!({
            "sessionId": id, "projectId": "P1", "groupId": "P1:active", "kind": "terminal",
            "surface": "workspace", "zmxName": id, "title": title, "activity": "idle",
            "lifecycleState": "running"
        })
    };
    let mut terminal = session("S2", "Web shop dev server");
    if let Some(chat) = opened_by {
        terminal["openedByProjectId"] = json!("P1");
        terminal["openedBySessionId"] = json!(chat);
    }
    let snapshot = serde_json::from_value(json!({
        "revision": 7, "generatedAt": "2026-12-30T00:00:00.000Z", "projects": [], "groups": [],
        "sessions": [session("S1", "Sale prices"), terminal],
    }))
    .unwrap();
    let mut store = PresentationStore::default();
    store.apply_snapshot(&MachineId::Local, "S90", snapshot, SnapshotOrigin::Stream);
    let terminal: PresentationSession = serde_json::from_value(terminal).unwrap();
    let catalog = TagCatalog::default();
    let context = RowContext {
        catalog: &catalog,
        debugging_mode: false,
        always_show_state_tooltip: false,
        session_notes: false,
        session_tags: true,
        show_coordinator_links: false,
        side_chat_needs: &Default::default(),
        store: &store,
    };
    session_row(
        SessionKey::local("P1", "S2"),
        &terminal,
        None,
        None,
        &context,
    )
    .title_tooltip
}

#[test]
fn a_terminal_names_the_chat_that_opened_it_while_that_chat_is_there() {
    assert!(tooltip(Some("S1")).ends_with("\nOpened by Sale prices"));
    assert!(!tooltip(Some("S9")).contains("Opened by"));
    assert!(!tooltip(None).contains("Opened by"));
}
