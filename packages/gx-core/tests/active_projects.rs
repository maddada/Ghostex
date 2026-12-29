//! Active projects lists only the projects the user works on (the 2026-12-30 decision in
//! sidebar_view/active_projects.rs): no project without a chat to open, none for a chat an agent
//! started for a coordinator elsewhere, and no agents' folder the user wrote nothing in. The phone
//! has the same cases in apps/mobile/app/src/spaces/activeProjects.test.ts.

use ghostex_gx_core::indicators::neutral_indicator_inputs;
use ghostex_gx_core::protocol::SidebarSpacesState;
use ghostex_gx_core::unified_sidebar::{
    build_unified_sidebar_scoped, UnifiedFilter, UnifiedMachineInput, UnifiedSettings,
    UnifiedSpaceScope,
};
use ghostex_gx_core::{
    Core, Event, Intent, MachineId, MachineTabInput, SideStateUpdate, SidebarInputs,
    SidebarViewModel, ACTIVE_SPACE_ID, MACHINE_STATE_CONNECTED,
};
use serde_json::{json, Value};

/// 2026-12-30T00:38:00Z.
const NOW_MS: u64 = 1798591080000;
const OTHER: &str = "remote-air";
const WORK: &str = "/home/me/.local/share/agent-work/Shop/release";
const AN_HOUR_AGO: &str = "2026-12-29T23:38:00.000Z";
const DAYS_AGO: &str = "2026-12-20T00:00:00.000Z";

/// A chat of project `project` used an hour ago, with `extra` on top.
fn chat(project: &str, id: &str, extra: Value) -> Value {
    let mut chat = json!({
        "sessionId": id,
        "projectId": project,
        "groupId": format!("{project}:active"),
        "kind": "agent",
        "surface": "workspace",
        "zmxName": format!("S-{id}"),
        "sortKey": format!("000000000000:0:1:{id}"),
        "visibleInSidebarByDefault": true,
        "alias": id,
        "title": id,
        "activity": "idle",
        "pendingQuestionCount": 0,
        "lifecycleState": "running",
        "createdAt": DAYS_AGO,
        "updatedAt": AN_HOUR_AGO,
        "meaningfulActivityAt": AN_HOUR_AGO,
    });
    let object = chat.as_object_mut().expect("an object");
    object.extend(extra.as_object().expect("an object").clone());
    chat
}

/// A thread of the coordinator in `shop`.
fn thread(project: &str, id: &str, extra: Value) -> Value {
    let mut thread = chat(
        project,
        id,
        json!({
            "coordinatorRole": "thread",
            "startedByCoordinator": true,
            "coordinatorProjectId": "shop",
            "coordinatorSessionId": "lead",
        }),
    );
    let object = thread.as_object_mut().expect("an object");
    object.extend(extra.as_object().expect("an object").clone());
    thread
}

fn lead(extra: Value) -> Value {
    let mut lead = chat("shop", "lead", json!({ "coordinatorRole": "coordinator" }));
    let object = lead.as_object_mut().expect("an object");
    object.extend(extra.as_object().expect("an object").clone());
    lead
}

fn frame(server_id: &str, projects: &[(&str, &str)], chats: &[Value]) -> String {
    let rows = projects.iter().map(|(id, path)| {
        json!({
            "projectId": id,
            "title": id,
            "path": path,
            "pathState": "available",
            "groupIds": [format!("{id}:active")],
            "sortKey": format!("1:{id}"),
            "createdAt": DAYS_AGO,
            "updatedAt": DAYS_AGO,
        })
    });
    let groups = projects.iter().map(|(id, _)| {
        let of_project = chats.iter().filter(|chat| chat["projectId"] == *id);
        json!({
            "groupId": format!("{id}:active"),
            "projectId": id,
            "title": "Active",
            "sessionIds": of_project.map(|chat| chat["sessionId"].clone()).collect::<Vec<_>>(),
            "sortKey": format!("1:{id}:active"),
        })
    });
    json!({
        "type": "presentationSnapshot",
        "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
        "serverId": server_id,
        "revision": 1,
        "snapshot": {
            "revision": 1,
            "generatedAt": AN_HOUR_AGO,
            "projects": rows.collect::<Vec<_>>(),
            "groups": groups.collect::<Vec<_>>(),
            "sessions": chats,
        },
    })
    .to_string()
}

fn spaces() -> SidebarSpacesState {
    serde_json::from_value(json!({
        "order": ["work"],
        "spaces": { "work": { "spaceId": "work", "name": "Work", "memberProjectIds": ["shop"] } },
    }))
    .expect("a Spaces document")
}

fn core(here: (&[(&str, &str)], &[Value]), there: (&[(&str, &str)], &[Value])) -> Core {
    let mut core = Core::new();
    let other = MachineId::Remote(OTHER.to_string());
    for (machine, server, (projects, chats)) in
        [(MachineId::Local, "S1h", here), (other, "S2t", there)]
    {
        core.handle_raw_frame(machine, &frame(server, projects, chats), NOW_MS)
            .expect("the frame parses");
    }
    core.handle(
        Event::Intent(Intent::SetSideState {
            machine: MachineId::Local,
            update: Box::new(SideStateUpdate::Spaces(spaces())),
        }),
        NOW_MS,
    );
    core
}

fn inputs() -> SidebarInputs {
    let mut inputs = SidebarInputs::default();
    inputs.host.machines = ["local", OTHER]
        .into_iter()
        .map(|machine_id| MachineTabInput {
            picked_short_name: None,
            machine_id: machine_id.to_string(),
            label: machine_id.to_string(),
            short_name: String::new(),
            state: MACHINE_STATE_CONNECTED.to_string(),
            message: None,
            fed: true,
            this_computer: false,
        })
        .collect();
    inputs.host.merge_machines = true;
    inputs.ui.selected_machine_id = "local".to_string();
    inputs.settings.sidebar_spaces_enabled = true;
    let picked = &mut inputs.ui.collapse.selected_space_by_section;
    picked.insert("local".to_string(), ACTIVE_SPACE_ID.to_string());
    inputs
}

/// The projects the Project sidebar's Active projects lists, each with its chats.
fn listed(core: &Core) -> Vec<(String, Vec<String>)> {
    let view = SidebarViewModel::build_from_scratch(core, &inputs(), NOW_MS);
    let groups = view.groups.iter().map(|group| {
        let rows = group.core.sessions.iter();
        let mut chats: Vec<String> = rows.map(|chat| chat.row.alias.clone()).collect();
        chats.sort();
        (group.core.title.clone(), chats)
    });
    groups.collect()
}

fn names(core: &Core) -> Vec<String> {
    let mut names: Vec<String> = listed(core).into_iter().map(|(name, _)| name).collect();
    names.sort();
    names
}

fn alone(projects: &[(&str, &str)], chats: &[Value]) -> Vec<String> {
    names(&core((projects, chats), (&[], &[])))
}

/// The four projects of the user's picture under made-up names, beside the one they work on.
fn as_reported() -> Core {
    core(
        (
            &[
                ("shop", "/home/me/shop"),
                ("release", WORK),
                ("shop-old", "/home/me/.local/share/ghostex/i/shop-old"),
            ],
            &[
                lead(json!({ "coordinatorRemoteThreads": [
                    { "serverId": "S2t", "projectId": "code", "sessionId": "helper",
                      "threadState": "finished", "isSubworker": true, "startedByCoordinator": true },
                    { "serverId": "S2t", "projectId": "release2", "sessionId": "build",
                      "threadState": "finished", "startedByCoordinator": true },
                ] })),
                thread("release", "rebuild", json!({})),
                chat(
                    "release",
                    "sleeper",
                    json!({ "meaningfulActivityAt": DAYS_AGO }),
                ),
                chat("shop-old", "start.sh", json!({ "kind": "terminal" })),
            ],
        ),
        (
            &[
                ("code", "/Users/me/code"),
                ("release2", "/Users/me/.local/share/agent-work/Shop/release"),
            ],
            &[
                chat(
                    "code",
                    "helper",
                    json!({ "isSubworker": true, "startedByCoordinator": true, "activity": "attention" }),
                ),
                chat("release2", "build", json!({ "startedByCoordinator": true })),
            ],
        ),
    )
}

#[test]
fn only_the_project_the_user_works_on_is_listed_with_its_coordinators_threads() {
    let chats = ["build", "helper", "lead", "rebuild"].map(str::to_string);
    assert_eq!(
        listed(&as_reported()),
        [("shop".to_string(), chats.to_vec())]
    );
}

#[test]
fn the_unified_sidebar_lists_the_same_and_keeps_the_threads_under_the_coordinators_card() {
    let core = as_reported();
    let lanes: Vec<(MachineId, SidebarViewModel)> =
        [MachineId::Local, MachineId::Remote(OTHER.to_string())]
            .into_iter()
            .map(|machine| {
                let mut model = SidebarViewModel::new();
                let inputs = neutral_indicator_inputs(&inputs(), &machine);
                model.update(&core, &inputs, &Default::default(), NOW_MS);
                (machine, model)
            })
            .collect();
    let machines: Vec<UnifiedMachineInput<'_>> = lanes
        .iter()
        .map(|(machine, model)| UnifiedMachineInput {
            machine: machine.clone(),
            label: machine.remote_id().unwrap_or("local").to_string(),
            view: model.view(),
            spaces: None,
        })
        .collect();
    let scope = UnifiedSpaceScope {
        machine: MachineId::Local,
        space_id: ACTIVE_SPACE_ID.to_string(),
        label: "Active projects".to_string(),
        every_machine: true,
        hide_project_icons: false,
    };
    let view = build_unified_sidebar_scoped(
        &machines,
        UnifiedSettings::default(),
        &UnifiedFilter::default(),
        Some(&scope),
        NOW_MS,
    );
    let shelves = [&view.drafts, &view.pinned, &view.active, &view.working];
    let cards: Vec<_> = shelves.into_iter().flatten().collect();
    assert_eq!(cards.len(), 1, "one card, the coordinator's");
    assert_eq!(cards[0].session.row.alias, "lead");
    let mut threads: Vec<&str> = cards[0]
        .threads
        .iter()
        .map(|thread| thread.session.row.alias.as_str())
        .collect();
    threads.sort_unstable();
    assert_eq!(threads, ["build", "helper", "rebuild"]);
}

#[test]
fn a_project_another_projects_coordinator_works_in_stays_only_while_the_thread_works() {
    let projects = [("shop", "/home/me/shop"), ("site", "/home/me/site")];
    let own = chat("site", "own", json!({ "meaningfulActivityAt": DAYS_AGO }));
    let working = thread("site", "T", json!({ "activity": "working" }));
    let lead = lead(json!({}));
    let chats = [lead.clone(), working.clone(), own.clone()];
    assert_eq!(alone(&projects, &chats), ["shop", "site"]);
    // Nothing of its own to open.
    assert_eq!(alone(&projects, &[lead.clone(), working]), ["shop"]);
    let rests = thread("site", "T", json!({}));
    let chats = [lead.clone(), rests, own.clone()];
    assert_eq!(alone(&projects, &chats), ["shop"]);
    // The user wrote in the thread: it counts like their own chats.
    let wrote = thread("site", "T", json!({ "lastUserMessageAt": AN_HOUR_AGO }));
    assert_eq!(alone(&projects, &[lead, wrote, own]), ["shop", "site"]);
}

#[test]
fn an_agents_folder_counts_once_the_user_wrote_in_it() {
    let projects = [("release", WORK), ("site", "/home/me/site")];
    let terminal = chat("site", "terminal", json!({ "kind": "terminal" }));
    let agents = chat("release", "C", json!({ "activity": "working" }));
    assert_eq!(alone(&projects, &[terminal.clone(), agents]), ["site"]);
    let wrote = chat("release", "C", json!({ "lastUserMessageAt": AN_HOUR_AGO }));
    assert_eq!(alone(&projects, &[terminal, wrote]), ["release", "site"]);
}
