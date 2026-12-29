//! Project groups changed on another computer show at once, stay while it still publishes the old
//! ones, and go back when it refuses (`EditDocument`).

use ghostex_gx_core::{Core, Event, Intent, MachineId, SideStateUpdate};
use serde_json::{json, Value};

const NOW_MS: u64 = 1_790_000_000_000;

struct Host {
    core: Core,
    revision: i64,
}

fn there() -> MachineId {
    MachineId::Remote("studio".to_string())
}

fn groups(title: &str) -> Value {
    json!({
        "collections": { "c1": { "collectionId": "c1", "title": title, "projectIds": ["P1"] } },
        "nextCollectionNumber": 2,
        "order": ["c1"],
    })
}

impl Host {
    fn new() -> Self {
        let mut host = Self {
            core: Core::new(),
            revision: 0,
        };
        host.publish("Site");
        host
    }

    /// The whole presentation again, as after each change there.
    fn publish(&mut self, title: &str) {
        self.revision += 1;
        let frame = json!({
            "type": "presentationSnapshot",
            "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
            "serverId": "server",
            "revision": self.revision,
            "snapshot": {
                "revision": self.revision, "generatedAt": "2026-12-29T00:00:00.000Z",
                "projects": [], "groups": [], "sessions": [],
                "sidebarProjectCollections": groups(title),
            },
        });
        self.core
            .handle_raw_frame(there(), &frame.to_string(), NOW_MS)
            .expect("the frame parses");
    }

    fn edit(&mut self, title: &str, ends: bool) {
        let state = serde_json::from_value(groups(title)).expect("groups");
        let edit = Intent::EditDocument {
            machine: there(),
            document: Box::new(SideStateUpdate::ProjectCollections(state)),
            ends,
        };
        self.core.handle(Event::Intent(edit), NOW_MS);
    }

    fn shown(&self) -> String {
        let machine = self.core.presentation().machine(&there()).expect("known");
        let groups = json!(machine.side_state().project_collections);
        groups["collections"]["c1"]["title"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }
}

#[test]
fn an_edit_shows_at_once_and_stays_until_it_is_published() {
    let mut host = Host::new();
    host.edit("Shop", false);
    assert_eq!(host.shown(), "Shop");
    host.publish("Site");
    assert_eq!(
        host.shown(),
        "Shop",
        "it was published before the edit got there"
    );
    // Changed once more before the first one landed.
    host.edit("Store", false);
    host.publish("Shop");
    assert_eq!(host.shown(), "Store");
    host.publish("Store");
    host.publish("Renamed there");
    assert_eq!(host.shown(), "Renamed there");
}

#[test]
fn a_refused_edit_goes_back_to_what_the_computer_has() {
    let mut host = Host::new();
    host.edit("Shop", false);
    host.edit("Shop", true);
    assert_eq!(host.shown(), "Site");

    host.edit("Shop", false);
    host.edit("Store", false);
    host.edit("Shop", true);
    assert_eq!(host.shown(), "Store", "a newer one stands");
    host.publish("Shop");
    host.edit("Store", true);
    assert_eq!(host.shown(), "Shop", "the one before it had landed");
}
