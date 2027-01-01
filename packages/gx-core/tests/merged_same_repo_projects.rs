//! Issue #461: with Separate by machine off, the one-list sidebar keys a project by its repository
//! and its folder inside it. Different folders of one repository (subfolders of a monorepo) stay
//! separate projects, each in its own Space with its own sessions, and a Space switch restores a
//! session of that Space's own projects. Copies at the same folder still merge: on another
//! computer, and a second clone on the same computer (Q1352).

use ghostex_gx_core::protocol::SidebarSpacesState;
use ghostex_gx_core::{
    plan_space_switch_restore, project_machine_key, ConnectionUpdate, Core, Event, Intent,
    MachineId, MachineTabInput, NeedsYou, ProjectKey, SessionKey, SideStateUpdate, SidebarInputs,
    SidebarView, SidebarViewModel, SpaceSwitchFocus, MACHINE_STATE_CONNECTED,
};
use serde_json::{json, Value};

const NOW_MS: u64 = 1_790_000_000_000;
const REMOTE: &str = "remote-hp";
const ORIGIN: &str = "git@github.com:me/monorepo.git";

/// One project with one Active group: (id, path, repository root, session ids).
#[derive(Clone, Copy)]
struct Project<'a> {
    id: &'a str,
    path: &'a str,
    root: &'a str,
    sessions: &'a [&'a str],
}

/// This computer, as the reporter had it: a monorepo and three of its subfolders.
const LOCAL_PROJECTS: [Project<'static>; 4] = [
    Project {
        id: "MONO",
        path: "/Users/me/dev/monorepo",
        root: "/Users/me/dev/monorepo",
        sessions: &["MONO1"],
    },
    Project {
        id: "PX",
        path: "/Users/me/dev/monorepo/product-x",
        root: "/Users/me/dev/monorepo",
        sessions: &["PX1", "PX2"],
    },
    Project {
        id: "TR",
        path: "/Users/me/dev/monorepo/trading",
        root: "/Users/me/dev/monorepo",
        sessions: &["TR1"],
    },
    Project {
        id: "SUB",
        path: "/Users/me/dev/monorepo/company/sub-co",
        root: "/Users/me/dev/monorepo",
        sessions: &["SUB1"],
    },
];

/// A second clone of the same repository on this computer, at its root and at `trading`.
const SECOND_CLONE: [Project<'static>; 2] = [
    Project {
        id: "CL",
        path: "/Users/me/dev/monorepo-2",
        root: "/Users/me/dev/monorepo-2",
        sessions: &["CL1"],
    },
    Project {
        id: "CL-TR",
        path: "/Users/me/dev/monorepo-2/trading",
        root: "/Users/me/dev/monorepo-2",
        sessions: &["CT1"],
    },
];

/// The Space each local project is in.
const SPACES: [(&str, &str, &str); 4] = [
    ("space-a", "A", "MONO"),
    ("space-product", "Product", "PX"),
    ("space-trading", "Trading", "TR"),
    ("space-startup", "Startup", "SUB"),
];

fn frame(server_id: &str, origin: &str, projects: &[Project<'_>]) -> String {
    let mut project_rows = Vec::new();
    let mut groups = Vec::new();
    let mut sessions = Vec::new();
    for (index, project) in projects.iter().enumerate() {
        let id = project.id;
        project_rows.push(json!({
            "projectId": id,
            "title": id,
            "path": project.path,
            "pathState": "available",
            "groupIds": [format!("{id}:active")],
            "sortKey": format!("{index}:{id}"),
            "gitRemoteOriginUrl": origin,
            "gitRepositoryRootPath": project.root,
            "createdAt": "2026-10-01T00:00:00.000Z",
            "updatedAt": "2026-11-07T00:00:00.000Z",
        }));
        groups.push(json!({
            "groupId": format!("{id}:active"),
            "projectId": id,
            "title": "Active",
            "sessionIds": project.sessions,
            "sortKey": format!("{index}:{id}:active"),
        }));
        for session_id in project.sessions {
            sessions.push(session(id, session_id));
        }
    }
    json!({
        "type": "presentationSnapshot",
        "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
        "serverId": server_id,
        "revision": 1,
        "snapshot": {
            "revision": 1,
            "generatedAt": "2026-11-07T00:00:00.000Z",
            "projects": project_rows,
            "groups": groups,
            "sessions": sessions,
        },
    })
    .to_string()
}

fn session(project_id: &str, session_id: &str) -> Value {
    json!({
        "sessionId": session_id,
        "projectId": project_id,
        "groupId": format!("{project_id}:active"),
        "kind": "agent",
        "surface": "workspace",
        "zmxName": format!("S-{session_id}"),
        "sortKey": format!("000000000000:0:1:{session_id}"),
        "visibleInSidebarByDefault": true,
        "alias": format!("Session {session_id}"),
        "title": format!("Session {session_id}"),
        "activity": "idle",
        // A session whose id names ASK waits on the user's answer.
        "pendingQuestionCount": u64::from(session_id.contains("ASK")),
        "lifecycleState": "running",
        "createdAt": "2026-11-07T00:00:00.000Z",
        "updatedAt": "2026-11-07T00:00:00.000Z",
    })
}

fn spaces_document() -> SidebarSpacesState {
    let spaces: serde_json::Map<String, Value> = SPACES
        .iter()
        .map(|(space_id, name, project_id)| {
            (
                space_id.to_string(),
                json!({ "spaceId": space_id, "name": name, "memberProjectIds": [project_id] }),
            )
        })
        .collect();
    serde_json::from_value(json!({
        "order": SPACES.iter().map(|space| space.0).collect::<Vec<_>>(),
        "spaces": spaces,
    }))
    .expect("a Spaces document")
}

/// This computer alone, as the reporter had it: one gxserver, its Spaces document applied.
fn one_computer() -> Core {
    computer_with(&LOCAL_PROJECTS)
}

fn computer_with(projects: &[Project<'_>]) -> Core {
    let mut core = Core::new();
    core.handle_raw_frame(MachineId::Local, &frame("S9l", ORIGIN, projects), NOW_MS)
        .expect("the local frame parses");
    core.handle(
        Event::Intent(Intent::SetSideState {
            machine: MachineId::Local,
            update: Box::new(SideStateUpdate::Spaces(spaces_document())),
        }),
        NOW_MS,
    );
    core
}

fn tab(machine_id: &str) -> MachineTabInput {
    MachineTabInput {
        picked_short_name: None,
        machine_id: machine_id.to_string(),
        label: machine_id.to_string(),
        short_name: String::new(),
        state: MACHINE_STATE_CONNECTED.to_string(),
        message: None,
        fed: true,
        this_computer: false,
    }
}

/// The Project sidebar's own list with Separate by machine off (the default): the merged list.
fn inputs(machines: &[&str], space_id: Option<&str>) -> SidebarInputs {
    let mut inputs = SidebarInputs::default();
    inputs.host.machines = machines.iter().map(|machine| tab(machine)).collect();
    inputs.host.merge_machines = true;
    inputs.ui.selected_machine_id = "local".to_string();
    inputs.settings.sidebar_spaces_enabled = space_id.is_some();
    // The rows' order is not what these tests are about; Recent activity, the default before
    // 2026-12-22, keeps the order they were written against.
    inputs.settings.project_session_order = ghostex_gx_core::ProjectSessionOrder::Recent;
    inputs.settings.sort_mode = ghostex_gx_core::SessionSortMode::LastActivity;
    if let Some(space_id) = space_id {
        inputs
            .ui
            .collapse
            .selected_space_by_section
            .insert("local".to_string(), space_id.to_string());
    }
    inputs
}

/// Every drawn entry as (its project's id, the sessions listed in it as `machine/project/session`).
fn entries(view: &SidebarView) -> Vec<(String, Vec<String>)> {
    view.groups
        .iter()
        .map(|group| {
            let project_id = group
                .core
                .project_context
                .as_ref()
                .map(|project| project.project_id.clone())
                .unwrap_or_default();
            let sessions = group
                .core
                .sessions
                .iter()
                .filter_map(|row| row.row.key.as_ref())
                .map(|key| {
                    let machine = match &key.machine {
                        MachineId::Local => "local".to_string(),
                        MachineId::Remote(machine) => machine.clone(),
                    };
                    format!("{machine}/{}/{}", key.project_id, key.session_id)
                })
                .collect();
            (project_id, sessions)
        })
        .collect()
}

fn local(project_id: &str, sessions: &[&str]) -> (String, Vec<String>) {
    (
        project_id.to_string(),
        sessions
            .iter()
            .map(|session| format!("local/{project_id}/{session}"))
            .collect(),
    )
}

#[test]
fn folders_of_one_repository_on_one_computer_stay_separate_projects() {
    let core = one_computer();
    let view = SidebarViewModel::build_from_scratch(&core, &inputs(&["local"], None), NOW_MS);
    assert_eq!(
        entries(&view),
        vec![
            local("MONO", &["MONO1"]),
            local("PX", &["PX1", "PX2"]),
            local("TR", &["TR1"]),
            local("SUB", &["SUB1"]),
        ]
    );
    // None of them is "on several computers".
    assert!(view
        .groups
        .iter()
        .all(|group| group.core.machine_names.is_empty()));
}

/// Q1352: the same repository cloned twice on one computer, opened at the same folder of it, is
/// one entry; a different folder of either clone is not.
#[test]
fn two_clones_at_the_same_folder_on_one_computer_are_one_entry() {
    let projects: Vec<Project<'_>> = LOCAL_PROJECTS
        .iter()
        .chain(SECOND_CLONE.iter())
        .copied()
        .collect();
    let core = computer_with(&projects);
    let view = SidebarViewModel::build_from_scratch(&core, &inputs(&["local"], None), NOW_MS);
    assert_eq!(
        entries(&view),
        vec![
            (
                "MONO".to_string(),
                vec!["local/MONO/MONO1".to_string(), "local/CL/CL1".to_string()]
            ),
            local("PX", &["PX1", "PX2"]),
            (
                "TR".to_string(),
                vec!["local/TR/TR1".to_string(), "local/CL-TR/CT1".to_string()]
            ),
            local("SUB", &["SUB1"]),
        ]
    );
}

#[test]
fn each_space_draws_only_its_own_projects_sessions() {
    let core = one_computer();
    for (space_id, _, project_id) in SPACES {
        let view = SidebarViewModel::build_from_scratch(
            &core,
            &inputs(&["local"], Some(space_id)),
            NOW_MS,
        );
        let project = LOCAL_PROJECTS
            .iter()
            .find(|project| project.id == project_id)
            .expect("the Space's project");
        assert_eq!(
            entries(&view),
            vec![local(project_id, project.sessions)],
            "Space {space_id}"
        );
    }
}

#[test]
fn switching_to_a_space_restores_a_session_of_that_space() {
    let core = one_computer();
    let view = SidebarViewModel::build_from_scratch(
        &core,
        &inputs(&["local"], Some("space-trading")),
        NOW_MS,
    );
    // The memory the reporter found: two sessions of the Product Space's project on top.
    let remembered = [
        SessionKey::local("PX", "PX2").to_sidebar_session_id(),
        SessionKey::local("PX", "PX1").to_sidebar_session_id(),
        SessionKey::local("TR", "TR1").to_sidebar_session_id(),
    ];
    assert_eq!(
        plan_space_switch_restore(&view, &remembered),
        Some(SpaceSwitchFocus::Session {
            sidebar_session_id: SessionKey::local("TR", "TR1").to_sidebar_session_id(),
        })
    );
    // With only other Spaces' sessions remembered it opens on its own first row.
    assert_eq!(
        plan_space_switch_restore(&view, &remembered[..2]),
        Some(SpaceSwitchFocus::Session {
            sidebar_session_id: SessionKey::local("TR", "TR1").to_sidebar_session_id(),
        })
    );
}

/// The merge still does its job: the same folder of the repository on another computer joins this
/// computer's entry for it, and only that one.
#[test]
fn the_same_project_on_another_computer_still_merges_into_its_own_entry() {
    let mut core = one_computer();
    let remote_projects = [
        Project {
            id: "R-MONO",
            path: "/home/me/monorepo",
            root: "/home/me/monorepo",
            sessions: &["RM1"],
        },
        Project {
            id: "R-TR",
            path: "/home/me/monorepo/trading",
            root: "/home/me/monorepo",
            sessions: &["RT1"],
        },
        // A second clone of the repository there is the same project too (Q1352).
        Project {
            id: "R-CL",
            path: "/home/me/monorepo-copy",
            root: "/home/me/monorepo-copy",
            sessions: &["RC1"],
        },
        // A folder this computer does not have is its own entry.
        Project {
            id: "R-HEALTH",
            path: "/home/me/monorepo/health",
            root: "/home/me/monorepo",
            sessions: &["RH1"],
        },
    ];
    // The same repository, spelled the https way on that computer.
    core.handle_raw_frame(
        MachineId::Remote(REMOTE.to_string()),
        &frame("S4k", "https://github.com/me/monorepo", &remote_projects),
        NOW_MS,
    )
    .expect("the remote frame parses");
    let view =
        SidebarViewModel::build_from_scratch(&core, &inputs(&["local", REMOTE], None), NOW_MS);
    let remote = |project: &str, session: &str| format!("{REMOTE}/{project}/{session}");
    assert_eq!(
        entries(&view),
        vec![
            (
                "MONO".to_string(),
                vec![
                    "local/MONO/MONO1".to_string(),
                    remote("R-MONO", "RM1"),
                    remote("R-CL", "RC1"),
                ]
            ),
            local("PX", &["PX1", "PX2"]),
            (
                "TR".to_string(),
                vec!["local/TR/TR1".to_string(), remote("R-TR", "RT1")]
            ),
            local("SUB", &["SUB1"]),
            ("R-HEALTH".to_string(), vec![remote("R-HEALTH", "RH1")]),
        ]
    );
    let names = |project_id: &str| -> Vec<String> {
        view.groups
            .iter()
            .find(|group| {
                group
                    .core
                    .project_context
                    .as_ref()
                    .is_some_and(|project| project.project_id == project_id)
            })
            .map(|group| {
                group
                    .core
                    .machine_names
                    .iter()
                    .map(|chip| chip.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    };
    assert_eq!(names("TR"), vec!["local".to_string(), REMOTE.to_string()]);
    // With another computer in the list, a project only this one has names it too
    // (CDXC:RemoteMachines 2026-11-15).
    assert_eq!(names("PX"), vec!["local".to_string()]);
}

/// Unticking a computer in a merged project's ⋯ › Computers hides that computer's sessions in
/// that project only; its chip says so, and carries the most urgent wait among the rows it hides
/// (CDXC:RemoteMachines 2026-11-15 in sidebar_view/merged.rs).
#[test]
fn a_hidden_computer_leaves_its_sessions_out_of_that_project_only() {
    let mut core = one_computer();
    let remote_projects = [
        Project {
            id: "R-TR",
            path: "/home/me/monorepo/trading",
            root: "/home/me/monorepo",
            sessions: &["RT1", "RT-ASK"],
        },
        Project {
            id: "R-MONO",
            path: "/home/me/monorepo",
            root: "/home/me/monorepo",
            sessions: &["RM1"],
        },
    ];
    core.handle_raw_frame(
        MachineId::Remote(REMOTE.to_string()),
        &frame("S4k", ORIGIN, &remote_projects),
        NOW_MS,
    )
    .expect("the remote frame parses");
    let shown =
        SidebarViewModel::build_from_scratch(&core, &inputs(&["local", REMOTE], None), NOW_MS);
    let trading = |view: &SidebarView| {
        view.groups
            .iter()
            .find(|group| {
                group
                    .core
                    .project_context
                    .as_ref()
                    .is_some_and(|project| project.project_id == "TR")
            })
            .expect("the trading entry")
            .core
            .clone()
    };
    let group_id = trading(&shown).group_id.clone();
    assert!(trading(&shown)
        .machine_names
        .iter()
        .all(|chip| !chip.hidden));

    let mut hiding = inputs(&["local", REMOTE], None);
    hiding
        .ui
        .collapse
        .hidden_project_machines
        .insert(project_machine_key(&group_id, REMOTE));
    let view = SidebarViewModel::build_from_scratch(&core, &hiding, NOW_MS);
    let entry = entries(&view);
    assert_eq!(
        entry.iter().find(|(id, _)| id == "TR"),
        Some(&local("TR", &["TR1"]))
    );
    // The same computer still shows in every other project.
    assert!(entry
        .iter()
        .find(|(id, _)| id == "MONO")
        .is_some_and(|(_, sessions)| sessions.contains(&format!("{REMOTE}/R-MONO/RM1"))));
    let chips = trading(&view).machine_names.clone();
    let remote = chips.iter().find(|chip| chip.machine_id == REMOTE).unwrap();
    assert!(remote.hidden);
    assert_eq!(remote.hidden_needs_you, Some(NeedsYou::Question));
    let this = chips
        .iter()
        .find(|chip| chip.machine_id == "local")
        .unwrap();
    assert!(!this.hidden && this.hidden_needs_you.is_none());
}

/// Sort & Filter › Computers leaves a computer out of the whole sidebar: its sessions in shared
/// projects and the projects only it has, with the wait it hides kept for the line above the
/// projects (CDXC:RemoteMachines 2027-01-01 in sidebar_view/computers.rs).
#[test]
fn a_computer_left_out_of_the_sidebar_leaves_every_project() {
    let mut core = one_computer();
    let remote_projects = [
        Project {
            id: "R-TR",
            path: "/home/me/monorepo/trading",
            root: "/home/me/monorepo",
            sessions: &["RT1", "RT-ASK"],
        },
        Project {
            id: "R-HEALTH",
            path: "/home/me/monorepo/health",
            root: "/home/me/monorepo",
            sessions: &["RH1"],
        },
    ];
    core.handle_raw_frame(
        MachineId::Remote(REMOTE.to_string()),
        &frame("S4k", ORIGIN, &remote_projects),
        NOW_MS,
    )
    .expect("the remote frame parses");
    let build = |hidden: &[&str]| {
        let mut choosing = inputs(&["local", REMOTE], None);
        choosing.ui.collapse.hidden_machines = hidden.iter().map(|id| id.to_string()).collect();
        let view = SidebarViewModel::build_from_scratch(&core, &choosing, NOW_MS);
        (view, choosing)
    };
    let trading = |view: &SidebarView| {
        let mut groups = view.groups.iter();
        let found = groups.find(|group| group.core.title == "TR" || group.core.title == "trading");
        found.map(|group| group.core.clone())
    };
    let (all, _) = build(&[]);
    assert!(all.computers.iter().all(|computer| !computer.hidden));
    assert!(entries(&all).iter().any(|(id, _)| id == "R-HEALTH"));

    let (here, choosing) = build(&[REMOTE]);
    assert_eq!(
        entries(&here),
        vec![
            local("MONO", &["MONO1"]),
            local("PX", &["PX1", "PX2"]),
            local("TR", &["TR1"]),
            local("SUB", &["SUB1"]),
        ]
    );
    let away = here
        .computers
        .iter()
        .find(|computer| computer.machine_id == REMOTE);
    let away = away.expect("it is still offered");
    assert!(away.hidden);
    assert_eq!(away.hidden_needs_you, Some(NeedsYou::Question));
    // A drag is still planned against every project.
    assert_eq!(here.merged_project_rows, all.merged_project_rows);
    // Opening a chat of it brings the computer back.
    let chat = format!("combined-session:{REMOTE}:R-HEALTH:RH1");
    let chat = all
        .groups
        .iter()
        .flat_map(|group| &group.core.sessions)
        .map(|session| session.row.sidebar_session_id.clone())
        .find(|id| id.contains("RH1"))
        .unwrap_or(chat);
    let plan = ghostex_gx_core::reveal_plan(&core, &choosing, &here, &chat, NOW_MS)
        .expect("the chat can be shown");
    assert_eq!(plan.show_machine.as_deref(), Some(REMOTE));

    // This computer left out: the shared project stays, and a new chat in it starts over there.
    let (there, _) = build(&["local"]);
    let ids: Vec<String> = entries(&there).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, vec!["TR".to_string(), "R-HEALTH".to_string()]);
    let target = trading(&there).and_then(|core| core.action_target.clone());
    let target = target.expect("its own copy is on the computer left out");
    assert!(target
        .remote_machine
        .is_some_and(|remote| remote.machine_id == REMOTE));

    // So does New session from a chat of the copy left out, which is still open.
    let local_copy = ProjectKey::local("TR").to_sidebar_group_id();
    let remote_copy = ProjectKey::remote(REMOTE, "R-TR").to_sidebar_group_id();
    assert_eq!(there.shown_copy(&local_copy), remote_copy);
    assert_eq!(here.shown_copy(&remote_copy), local_copy);
    assert_eq!(all.shown_copy(&remote_copy), remote_copy);
    // A project only the hidden computer has keeps its own.
    let only_there = ProjectKey::remote(REMOTE, "R-HEALTH").to_sidebar_group_id();
    assert_eq!(here.shown_copy(&only_there), only_there);

    // None ticked: nothing is listed, and the empty list says why.
    let (none, _) = build(&["local", REMOTE]);
    assert!(none.groups.is_empty());
    assert_eq!(none.empty_state.copy, "No computer is picked.");
}

/// With one computer in the sidebar there is no choice, so an old one doesn't apply.
#[test]
fn a_lone_computer_is_never_left_out() {
    let core = one_computer();
    let mut choosing = inputs(&["local"], None);
    choosing
        .ui
        .collapse
        .hidden_machines
        .insert("local".to_string());
    let view = SidebarViewModel::build_from_scratch(&core, &choosing, NOW_MS);
    assert!(view.computers.is_empty());
    assert!(!view.groups.is_empty());
}

/// Hide sessions and projects from computers that aren't connected: a computer whose stream is
/// down leaves the one list (its sessions in shared projects, and a project only it has), and
/// comes back once live (CDXC:RemoteMachines 2026-11-15 in sidebar_view/merged.rs).
#[test]
fn a_disconnected_computer_leaves_the_list_while_the_setting_is_on() {
    let mut core = one_computer();
    let remote_projects = [
        Project {
            id: "R-TR",
            path: "/home/me/monorepo/trading",
            root: "/home/me/monorepo",
            sessions: &["RT1"],
        },
        Project {
            id: "R-HEALTH",
            path: "/home/me/monorepo/health",
            root: "/home/me/monorepo",
            sessions: &["RH1"],
        },
    ];
    let remote = MachineId::Remote(REMOTE.to_string());
    core.handle_raw_frame(
        remote.clone(),
        &frame("S4k", ORIGIN, &remote_projects),
        NOW_MS,
    )
    .expect("the remote frame parses");
    core.handle(
        Event::Connection {
            machine: remote.clone(),
            update: ConnectionUpdate::Lost { error: None },
        },
        NOW_MS,
    );
    let ids = |view: &SidebarView| -> Vec<String> {
        entries(view).into_iter().map(|(id, _)| id).collect()
    };
    // Off (the default): the computer's last rows stay, faded.
    let view =
        SidebarViewModel::build_from_scratch(&core, &inputs(&["local", REMOTE], None), NOW_MS);
    assert!(ids(&view).contains(&"R-HEALTH".to_string()));
    let mut hiding = inputs(&["local", REMOTE], None);
    hiding.settings.hide_disconnected_machines = true;
    let view = SidebarViewModel::build_from_scratch(&core, &hiding, NOW_MS);
    assert_eq!(
        entries(&view),
        vec![
            local("MONO", &["MONO1"]),
            local("PX", &["PX1", "PX2"]),
            local("TR", &["TR1"]),
            local("SUB", &["SUB1"]),
        ]
    );
    // With this computer alone in the list, no project names a computer.
    assert!(view
        .groups
        .iter()
        .all(|group| group.core.machine_names.is_empty()));
    core.handle(
        Event::Connection {
            machine: remote,
            update: ConnectionUpdate::Live,
        },
        NOW_MS,
    );
    let view = SidebarViewModel::build_from_scratch(&core, &hiding, NOW_MS);
    assert!(ids(&view).contains(&"R-HEALTH".to_string()));
}

#[test]
fn renaming_a_guest_subgroup_updates_merged_sidebar_incrementally() {
    use ghostex_gx_core::protocol::WorkspaceSessionGroupsState;
    use ghostex_gx_core::ProjectKey;

    let mut core = one_computer();
    let remote = MachineId::Remote(REMOTE.to_string());
    let remote_projects = [Project {
        id: "R-ONLY",
        path: "/home/me/other-app",
        root: "/home/me/other-app",
        sessions: &["RO1"],
    }];
    core.handle_raw_frame(
        remote.clone(),
        &frame("S4k", "git@github.com:me/other-app.git", &remote_projects),
        NOW_MS,
    )
    .expect("remote frame parses");

    let remote_project_key = ProjectKey {
        machine: remote,
        project_id: "R-ONLY".to_string(),
    }
    .to_workspace_project_id();
    let groups_state = |title: &str| {
        serde_json::from_value::<WorkspaceSessionGroupsState>(json!({
            "projectOrder": [],
            "projects": {
                remote_project_key.clone(): {
                    "groups": [{ "groupId": "g-1", "title": title, "sessionIds": ["RO1"] }],
                    "nextGroupNumber": 2,
                }
            }
        }))
        .expect("workspace groups state")
    };
    core.handle(
        Event::Intent(Intent::SetSideState {
            machine: MachineId::Local,
            update: Box::new(SideStateUpdate::WorkspaceGroups(groups_state("Old Group"))),
        }),
        NOW_MS,
    );

    let cfg = inputs(&["local", REMOTE], None);
    let mut model = SidebarViewModel::default();
    let initial_changes = ghostex_gx_core::ChangeSummary::default();
    model.update(&core, &cfg, &initial_changes, NOW_MS);

    let subgroup_title = |view: &SidebarView| -> Option<String> {
        view.groups
            .iter()
            .find(|group| group.core.group_id.contains("g-1"))
            .map(|group| group.core.title.clone())
    };
    assert_eq!(subgroup_title(model.view()).as_deref(), Some("Old Group"));

    // Renaming a guest subgroup sets `changes.side_state.workspace_groups = true` without
    // setting `session_order_changed`. Incremental `refresh_guest` must rebuild membership.
    let output = core.handle(
        Event::Intent(Intent::SetSideState {
            machine: MachineId::Local,
            update: Box::new(SideStateUpdate::WorkspaceGroups(groups_state(
                "Renamed Group",
            ))),
        }),
        NOW_MS + 1,
    );
    assert!(output.changes.side_state.workspace_groups);
    assert!(output.changes.session_order_changed.is_empty());
    assert!(model.update(&core, &cfg, &output.changes, NOW_MS + 1));
    assert_eq!(
        subgroup_title(model.view()).as_deref(),
        Some("Renamed Group")
    );
}

/// A mute reaches a project's copies on other computers with Separate by machine on too, where the
/// list has no merge to ask. It finds the same copies the merged list shows as one project.
#[test]
fn copies_on_other_computers_are_found_without_the_merged_list() {
    let mut core = one_computer();
    let remote = MachineId::Remote(REMOTE.to_string());
    let theirs = [
        Project {
            id: "R-MONO",
            path: "C:\\dev\\monorepo",
            root: "C:\\dev\\monorepo",
            sessions: &["R1"],
        },
        Project {
            id: "R-PX",
            path: "C:\\dev\\monorepo\\product-x",
            root: "C:\\dev\\monorepo",
            sessions: &["R2"],
        },
    ];
    core.handle_raw_frame(remote.clone(), &frame("S9r", ORIGIN, &theirs), NOW_MS)
        .expect("the remote frame parses");
    let key = |machine: &MachineId, id: &str| ghostex_gx_core::ProjectKey {
        machine: machine.clone(),
        project_id: id.to_string(),
    };
    let copies = |core: &Core, project| {
        ghostex_gx_core::copies_on_other_computers(core.presentation(), &project)
    };
    let mut connection = |core: &mut Core, update| {
        let machine = remote.clone();
        core.handle(Event::Connection { machine, update }, NOW_MS);
    };
    // Away: that computer can't be told.
    connection(&mut core, ConnectionUpdate::Lost { error: None });
    assert_eq!(copies(&core, key(&MachineId::Local, "PX")), vec![]);
    connection(&mut core, ConnectionUpdate::Live);
    for (mine, their) in [("MONO", "R-MONO"), ("PX", "R-PX")] {
        assert_eq!(
            copies(&core, key(&MachineId::Local, mine)),
            vec![key(&remote, their)]
        );
        assert_eq!(
            copies(&core, key(&remote, their)),
            vec![key(&MachineId::Local, mine)]
        );
    }
    assert_eq!(copies(&core, key(&MachineId::Local, "TR")), vec![]);
}

const SHOP: &str = "git@github.com:me/shop.git";

/// `machine` has the project SHOP with one chat, whose id is the computer's own.
fn give_shop(core: &mut Core, machine: &str) {
    let sessions = [machine];
    let shop = [Project {
        id: "SHOP",
        path: "/home/me/shop",
        root: "/home/me/shop",
        sessions: &sessions,
    }];
    core.handle_raw_frame(
        MachineId::Remote(machine.to_string()),
        &frame(&format!("S-{machine}"), SHOP, &shop),
        NOW_MS,
    )
    .expect("the frame parses");
}

/// The one SHOP entry: its id, whether its header is faded, each chat with whether it is, and the
/// computer a new chat goes to.
fn shop(
    core: &Core,
    inputs: &SidebarInputs,
    view: &SidebarView,
) -> (String, bool, Vec<(String, bool)>, MachineId) {
    let mut entries = view
        .groups
        .iter()
        .filter(|group| group.core.title == "SHOP");
    let group = entries.next().expect("the project");
    assert!(entries.next().is_none(), "one entry");
    let core_of = &group.core;
    let mut chats: Vec<(String, bool)> = core_of
        .sessions
        .iter()
        .filter_map(|session| {
            let key = session.row.key.as_ref()?;
            let faded = session.row.is_out_of_reach.unwrap_or(core_of.is_stale);
            Some((key.session_id.clone(), faded))
        })
        .collect();
    chats.sort();
    let host = ghostex_gx_core::MenuHost::default();
    let menus = ghostex_gx_core::SidebarMenus::new(core, view, inputs, &host, NOW_MS);
    let target = menus.action_menu_group(group);
    let new_chat = ghostex_gx_core::ProjectKey::parse_sidebar_group_id(target.group_id)
        .expect("a project")
        .machine;
    (core_of.group_id.clone(), core_of.is_stale, chats, new_chat)
}

/// A project of several computers is faded only while none of them can be reached, whichever of
/// them comes first in the list, each chat only while its own can't, and a new chat goes to one
/// that can (CDXC:RemoteMachines 2026-12-28 in sidebar_view/merged.rs).
#[test]
fn a_shared_project_is_faded_only_while_none_of_its_computers_can_be_reached() {
    let computers = ["remote-a", "remote-b", "remote-c"];
    // Every state from every other one, one computer at a time.
    let presses = [0, 1, 0, 2, 0, 1, 0, 2, 1, 0, 2, 0, 1, 2, 0];
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
        let mut core = one_computer();
        for index in order {
            give_shop(&mut core, computers[index]);
        }
        let tabs: Vec<&str> = std::iter::once("local")
            .chain(order.map(|index| computers[index]))
            .collect();
        let cfg = inputs(&tabs, None);
        let mut model = SidebarViewModel::default();
        model.update(
            &core,
            &cfg,
            &ghostex_gx_core::ChangeSummary::default(),
            NOW_MS,
        );
        let (first_id, ..) = shop(&core, &cfg, model.view());
        let mut away = [false; 3];
        for index in presses {
            away[index] = !away[index];
            let updates = if away[index] {
                // Trying again is still away: no flicker between the two.
                vec![
                    ConnectionUpdate::Lost { error: None },
                    ConnectionUpdate::Connecting { attempt: 1 },
                ]
            } else {
                vec![ConnectionUpdate::Live]
            };
            for update in updates {
                let output = core.handle(
                    Event::Connection {
                        machine: MachineId::Remote(computers[index].to_string()),
                        update,
                    },
                    NOW_MS,
                );
                model.update(&core, &cfg, &output.changes, NOW_MS);
                let (id, faded, chats, new_chat) = shop(&core, &cfg, model.view());
                let state = format!("order {order:?}, away {away:?}");
                assert_eq!(id, first_id, "{state}");
                assert_eq!(faded, away == [true; 3], "{state}");
                let expected: Vec<(String, bool)> = (0..3)
                    .map(|index| (computers[index].to_string(), away[index]))
                    .collect();
                assert_eq!(chats, expected, "{state}");
                let takes_it = (0..3).any(|index| {
                    new_chat == MachineId::Remote(computers[index].to_string()) && !away[index]
                });
                assert!(takes_it || faded, "{state}: a new chat on {new_chat:?}");
                let fresh = SidebarViewModel::build_from_scratch(&core, &cfg, NOW_MS);
                assert_eq!(shop(&core, &cfg, &fresh).2, chats, "{state}");
            }
        }
    }
}

/// This computer's copy is never faded, and a new chat stays here while the other one is away.
#[test]
fn a_project_this_computer_has_too_is_never_faded() {
    let mut core = Core::new();
    let here = [Project {
        id: "SHOP",
        path: "/Users/me/shop",
        root: "/Users/me/shop",
        sessions: &["here"],
    }];
    core.handle_raw_frame(MachineId::Local, &frame("S9l", SHOP, &here), NOW_MS)
        .expect("the local frame parses");
    give_shop(&mut core, REMOTE);
    core.handle(
        Event::Connection {
            machine: MachineId::Remote(REMOTE.to_string()),
            update: ConnectionUpdate::Lost { error: None },
        },
        NOW_MS,
    );
    let cfg = inputs(&["local", REMOTE], None);
    let view = SidebarViewModel::build_from_scratch(&core, &cfg, NOW_MS);
    let (_, faded, chats, new_chat) = shop(&core, &cfg, &view);
    assert!(!faded);
    assert_eq!(
        chats,
        vec![("here".to_string(), false), (REMOTE.to_string(), true)]
    );
    assert_eq!(new_chat, MachineId::Local);
}
