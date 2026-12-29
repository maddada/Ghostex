//! A project that several computers have shows one gold crown, and every computer works out the same
//! one from what each says about its own main coordinator (src/main_coordinators.rs).

use ghostex_gx_core::protocol::PresentationSnapshot;
use ghostex_gx_core::{
    ConnectionUpdate, Core, Event, MachineId, ProjectJoining, ProjectKey, SessionKey,
};
use serde_json::{json, Value};

const NOW_MS: u64 = 1_790_000_000_000;
const ORIGIN: &str = "git@github.com:example/garden.git";

/// A project at `path` with one coordinator that its computer calls the main one.
struct Project {
    id: &'static str,
    path: &'static str,
    created: &'static str,
    picked: Option<&'static str>,
}

fn project(
    id: &'static str,
    path: &'static str,
    created: &'static str,
    picked: Option<&'static str>,
) -> Project {
    Project {
        id,
        path,
        created,
        picked,
    }
}

fn frame(server_id: &str, projects: &[Project], parent_of: &[(&str, &str)]) -> String {
    let rows = projects.iter().map(|project| {
        let mut row = json!({
            "projectId": project.id,
            "title": project.id,
            "path": project.path,
            "pathState": "available",
            "groupIds": [format!("{}:active", project.id)],
            "sortKey": project.id,
            "gitRemoteOriginUrl": ORIGIN,
            "gitRepositoryRootPath": project.path,
            "createdAt": "2026-10-01T00:00:00.000Z",
            "updatedAt": "2026-11-07T00:00:00.000Z",
        });
        if let Some((_, parent)) = parent_of.iter().find(|(id, _)| *id == project.id) {
            row["worktree"] =
                json!({ "branch": "work", "name": "work", "parentProjectId": parent });
        }
        row
    });
    let groups = projects.iter().map(|project| {
        json!({
            "groupId": format!("{}:active", project.id),
            "projectId": project.id,
            "title": "Active",
            "sessionIds": [format!("{}-lead", project.id)],
            "sortKey": project.id,
        })
    });
    let sessions = projects.iter().map(|project| {
        let mut row = json!({
            "sessionId": format!("{}-lead", project.id),
            "projectId": project.id,
            "groupId": format!("{}:active", project.id),
            "kind": "agent",
            "surface": "workspace",
            "zmxName": project.id,
            "sortKey": project.id,
            "visibleInSidebarByDefault": true,
            "alias": project.id,
            "title": project.id,
            "activity": "idle",
            "lifecycleState": "running",
            "createdAt": project.created,
            "updatedAt": "2026-11-07T00:00:00.000Z",
            "coordinatorRole": "coordinator",
            "isMainCoordinator": true,
        });
        if let Some(picked) = project.picked {
            row["mainCoordinatorPickedAt"] = json!(picked);
        }
        row
    });
    json!({
        "type": "presentationSnapshot",
        "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
        "serverId": server_id,
        "revision": 1,
        "snapshot": {
            "revision": 1,
            "generatedAt": "2026-11-07T00:00:00.000Z",
            "projects": rows.collect::<Vec<_>>(),
            "groups": groups.collect::<Vec<_>>(),
            "sessions": sessions.collect::<Vec<_>>(),
        },
    })
    .to_string()
}

fn show(core: &mut Core, machine: &MachineId, frame: &str) -> Vec<SessionKey> {
    core.handle_raw_frame(machine.clone(), frame, NOW_MS)
        .expect("the frame parses")
        .changes
        .sessions_changed
}

/// The projects whose coordinator has the gold crown, as the rows are drawn.
fn crowns(core: &Core) -> Vec<String> {
    let mut crowns = Vec::new();
    for (_, entry) in core.presentation().machines() {
        let Some(loaded) = entry.loaded() else {
            continue;
        };
        for session in loaded.server_sessions() {
            let shown = entry
                .effective_session(&session.project_id, &session.session_id)
                .expect("a listed row");
            if shown.is_main_coordinator {
                crowns.push(session.project_id.clone());
            }
        }
    }
    crowns.sort();
    crowns
}

fn laptop() -> MachineId {
    MachineId::Remote("laptop".to_string())
}

fn garden(id: &'static str, created: &'static str, picked: Option<&'static str>) -> [Project; 1] {
    [project(id, "/home/me/garden", created, picked)]
}

const EARLY: &str = "2026-11-01T00:00:00.000Z";
const LATE: &str = "2026-12-01T00:00:00.000Z";

#[test]
fn both_computers_crown_the_same_one() {
    let picks = [
        // Ghostex filled both in, or both are from an older version: the oldest.
        (EARLY, None, LATE, None, "DESK"),
        (LATE, None, EARLY, None, "LAP"),
        // One the user picked beats a filled-in one, however old that is.
        (EARLY, None, LATE, Some("2026-12-20T10:00:00.000Z"), "LAP"),
        // The last pick wins, written with another offset too.
        (
            EARLY,
            Some("2026-12-20T10:00:00.000Z"),
            LATE,
            Some("2026-12-20T13:30:00.000+04:00"),
            "DESK",
        ),
    ];
    for (desk_made, desk_picked, lap_made, lap_picked, crowned) in picks {
        let desk = frame("S1a", &garden("DESK", desk_made, desk_picked), &[]);
        let lap = frame("S2b", &garden("LAP", lap_made, lap_picked), &[]);
        for (here, there) in [(&desk, &lap), (&lap, &desk)] {
            let mut core = Core::new();
            show(&mut core, &MachineId::Local, here);
            show(&mut core, &laptop(), there);
            assert_eq!(crowns(&core), [crowned]);
        }
    }
}

#[test]
fn a_computer_that_is_away_keeps_the_crown_and_the_one_here_is_written_to() {
    let mut core = Core::new();
    let desk = frame("S1a", &garden("DESK", EARLY, None), &[]);
    let lap = garden("LAP", LATE, Some("2026-12-20T10:00:00.000Z"));
    show(&mut core, &MachineId::Local, &desk);
    // The row that loses its crown is redrawn, though its own computer said nothing new.
    let moved = show(&mut core, &laptop(), &frame("S2b", &lap, &[]));
    assert!(moved.contains(&SessionKey::local("DESK", "DESK-lead")));

    let here = ProjectKey::local("DESK");
    let writes_to = |core: &Core| {
        let key = core.presentation().main_coordinator_in_reach(&here);
        key.map(|key| key.project_id)
    };
    assert_eq!(writes_to(&core).as_deref(), Some("LAP"));
    core.handle(
        Event::Connection {
            machine: laptop(),
            update: ConnectionUpdate::Lost { error: None },
        },
        NOW_MS,
    );
    assert_eq!(crowns(&core), ["LAP"]);
    assert_eq!(writes_to(&core).as_deref(), Some("DESK"));

    // With computers that aren't connected left out of the list, the crown is on the one shown.
    let joining = ProjectJoining {
        away_left_out: true,
        ..Default::default()
    };
    core.set_project_joining(joining);
    assert_eq!(crowns(&core), ["DESK"]);
}

#[test]
fn projects_drawn_apart_keep_their_own() {
    let clones = [
        project("ONE", "/home/me/garden", EARLY, None),
        project("TWO", "/home/me/garden-2", LATE, None),
        project("WORK", "/home/me/garden-work", LATE, None),
    ];
    let snapshot: Value =
        serde_json::from_str(&frame("S1a", &clones, &[("WORK", "ONE")])).expect("a frame");
    let snapshot: PresentationSnapshot =
        serde_json::from_value(snapshot["snapshot"].clone()).expect("a snapshot");
    let mut core = Core::reading([(MachineId::Local, "S1a".to_string(), snapshot)], NOW_MS);
    assert_eq!(crowns(&core), ["ONE"]);

    let mut set = |change: fn(&mut ProjectJoining)| {
        let mut joining = ProjectJoining::default();
        change(&mut joining);
        core.set_project_joining(joining);
        crowns(&core)
    };
    assert_eq!(
        set(|joining| joining.copies_on_one_computer = false),
        ["ONE", "TWO"]
    );
    assert_eq!(set(|_| {}), ["ONE"]);
    assert_eq!(set(|joining| joining.apart = true).len(), 2);
}
