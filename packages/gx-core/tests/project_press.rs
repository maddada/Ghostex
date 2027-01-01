//! A project's new name, its Close and its Remove show on the press, on any computer, and a refusal
//! brings back the old name or the project (`presentation_store/local_edits.rs`).

use ghostex_gx_core::{Core, Event, Intent, MachineId, ProjectKey};
use serde_json::{json, Value};

const NOW_MS: u64 = 1_790_000_000_000;

struct Host {
    core: Core,
    machine: MachineId,
    revision: i64,
}

impl Host {
    fn new(machine: MachineId) -> Self {
        let mut host = Self {
            core: Core::new(),
            machine,
            revision: 0,
        };
        host.daemon_says(&["Website"]);
        host
    }

    /// The computer's own list of projects arrives.
    fn daemon_says(&mut self, titles: &[&str]) {
        self.revision += 1;
        let projects: Vec<Value> = titles
            .iter()
            .map(|title| {
                json!({ "projectId": "P1", "title": title, "path": "/home/me/site",
                    "pathState": "available", "groupIds": ["P1:active"], "sortKey": "1:site:P1" })
            })
            .collect();
        let groups: Vec<Value> = titles
            .iter()
            .map(|_| {
                json!({ "groupId": "P1:active", "projectId": "P1", "title": "Active",
                    "sessionIds": [], "sortKey": "1:site:P1:active" })
            })
            .collect();
        let frame = json!({
            "type": "presentationSnapshot",
            "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
            "serverId": "server",
            "revision": self.revision,
            "snapshot": { "revision": self.revision, "generatedAt": "2026-12-24T00:00:00.000Z",
                "projects": projects, "groups": groups, "sessions": [] },
        });
        self.core
            .handle_raw_frame(self.machine.clone(), &frame.to_string(), NOW_MS)
            .expect("the frame parses");
    }

    fn project(&self) -> ProjectKey {
        ProjectKey {
            machine: self.machine.clone(),
            project_id: "P1".into(),
        }
    }

    fn run(&mut self, intent: Intent) {
        self.core.handle(Event::Intent(intent), NOW_MS);
    }

    fn rename(&mut self, title: &str) {
        let project = self.project();
        let title = title.to_string();
        self.run(Intent::RenameProject { project, title });
    }

    fn refuse_rename(&mut self, title: &str) {
        let project = self.project();
        let title = title.to_string();
        self.run(Intent::TakeBackProjectRename { project, title });
    }

    /// The project's name in the sidebar, or `None` while it isn't there.
    fn shown(&self) -> Option<String> {
        let machine = self.core.presentation().machine(&self.machine)?;
        let project = machine.loaded()?.project("P1")?;
        (!machine.is_project_hidden("P1")).then(|| project.title.clone())
    }
}

fn computers() -> [MachineId; 2] {
    [MachineId::Local, MachineId::Remote("remote-mac1".into())]
}

#[test]
fn a_new_name_shows_at_once_and_the_old_one_is_back_when_refused() {
    for machine in computers() {
        let mut host = Host::new(machine);
        host.rename("Shop");
        assert_eq!(host.shown().as_deref(), Some("Shop"), "on the press");
        host.daemon_says(&["Website"]);
        assert_eq!(host.shown().as_deref(), Some("Shop"), "an older list");
        host.refuse_rename("Shop");
        assert_eq!(host.shown().as_deref(), Some("Website"));

        host.rename("Shop");
        host.daemon_says(&["Shop"]);
        // Renamed on another device since: that name wins, now and after a late refusal.
        host.daemon_says(&["Store"]);
        host.refuse_rename("Shop");
        assert_eq!(host.shown().as_deref(), Some("Store"));
    }
}

#[test]
fn renaming_twice_keeps_the_last_name_and_the_first_one_to_go_back_to() {
    let mut host = Host::new(MachineId::Local);
    host.rename("Shop");
    host.rename("Store");
    host.refuse_rename("Shop");
    assert_eq!(host.shown().as_deref(), Some("Store"), "still on its way");
    host.refuse_rename("Store");
    assert_eq!(host.shown().as_deref(), Some("Website"));
}

#[test]
fn a_closed_project_goes_at_once_and_is_back_when_refused() {
    for machine in computers() {
        let mut host = Host::new(machine);
        let project = host.project();
        host.run(Intent::HideProject {
            project: project.clone(),
        });
        assert_eq!(host.shown(), None, "on the press");
        host.daemon_says(&["Website"]);
        assert_eq!(host.shown(), None, "an older list does not bring it back");
        host.run(Intent::UnhideProject {
            project: project.clone(),
        });
        assert_eq!(host.shown().as_deref(), Some("Website"));

        host.run(Intent::HideProject { project });
        host.daemon_says(&[]);
        host.daemon_says(&["Website"]);
        assert_eq!(host.shown().as_deref(), Some("Website"), "opened again");
    }
}
