//! Ghostex AI is one row and every other chat without a project is in Chats
//! (sidebar_view/chief.rs `one_ghostex_ai_row`). A chat this rule loses is nowhere in the sidebar,
//! so every chat here is checked to stand in exactly one place.

use ghostex_gx_core::{
    foldable_project_ids, ChangeSummary, ConnectionUpdate, Core, Event, Intent, MachineId,
    MachineTabInput, SessionKey, SidebarInputs, SidebarUiIntent, SidebarUiStore, SidebarView,
    SidebarViewModel, TileStatus, ToggleAllProjectsInput, MACHINE_STATE_CONNECTED,
};
use serde_json::{json, Value};

const NOW_MS: u64 = 1_790_000_000_000;

fn session(project: &str, id: &str, state: &str, flags: Value) -> Value {
    let mut row = json!({
        "sessionId": id,
        "projectId": project,
        "groupId": format!("{project}:active"),
        "kind": "agent",
        "surface": "workspace",
        "zmxName": format!("S-{id}"),
        "sortKey": format!("000000000000:0:1:{id}"),
        "visibleInSidebarByDefault": true,
        "alias": format!("Session {id}"),
        "title": format!("Session {id}"),
        "activity": "idle",
        "pendingQuestionCount": 0,
        "lifecycleState": state,
        "createdAt": "2026-12-28T00:00:00.000Z",
        "updatedAt": "2026-12-28T00:00:00.000Z",
    });
    for (key, value) in flags.as_object().expect("flags") {
        row[key] = value.clone();
    }
    row
}

/// One computer with a home project (Ghostex AI's chat, a sleeping and a running earlier chat), a
/// help chat, a project and, unless `old`, Chats with one chat. Ids carry `tag`.
fn computer(tag: &str, main: Option<&str>, old: bool) -> (Vec<Value>, Vec<Value>) {
    let mut projects = Vec::new();
    let mut add = |id: &str, path: &str, flag: Option<&str>| {
        let mut row = json!({
            "projectId": format!("{id}{tag}"),
            "title": format!("{id}{tag}"),
            "path": path,
            "pathState": "available",
            "groupIds": [format!("{id}{tag}:active")],
            "sortKey": format!("{}:{id}", projects.len()),
            "createdAt": "2026-10-01T00:00:00.000Z",
            "updatedAt": "2026-12-28T00:00:00.000Z",
        });
        if let Some(flag) = flag {
            row[flag] = json!(true);
        }
        if let (Some("isHome"), Some(main)) = (flag, main) {
            row["mainComputerId"] = json!(main);
        }
        projects.push(row);
    };
    add("HOME", "/Users/me", Some("isHome"));
    add("HELP", "/Users/me/.config/ghostex", Some("isHelpHome"));
    add("P", &format!("/Users/me/dev/p{tag}"), None);
    if !old {
        add("NONE", "/Users/me/.ghostex/no-project", Some("isNoProject"));
    }
    let id = |name: &str| format!("{name}{tag}");
    let mut sessions = vec![
        session(
            &id("HOME"),
            &id("AI"),
            "running",
            json!({ "isChief": true }),
        ),
        session(
            &id("HOME"),
            &id("OLDER"),
            "sleeping",
            json!({ "chiefEarlier": true }),
        ),
        session(
            &id("HOME"),
            &id("AWAKE"),
            "running",
            json!({ "chiefEarlier": true }),
        ),
        session(&id("HELP"), &id("ASK"), "running", json!({})),
        session(&id("P"), &id("WORK"), "running", json!({})),
    ];
    if !old {
        sessions.push(session(&id("NONE"), &id("LOOSE"), "running", json!({})));
    }
    (projects, sessions)
}

fn feed(
    core: &mut Core,
    machine: MachineId,
    server: &str,
    rows: (Vec<Value>, Vec<Value>),
) -> ChangeSummary {
    let (projects, sessions) = rows;
    let groups: Vec<Value> = projects
        .iter()
        .map(|project| {
            let id = project["projectId"].as_str().expect("id");
            let ids: Vec<&Value> = sessions
                .iter()
                .filter(|session| session["projectId"] == id)
                .map(|session| &session["sessionId"])
                .collect();
            json!({ "groupId": format!("{id}:active"), "projectId": id, "title": "Active", "sessionIds": ids, "sortKey": project["sortKey"] })
        })
        .collect();
    let frame = json!({
        "type": "presentationSnapshot",
        "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
        "serverId": server,
        "revision": 1,
        "snapshot": {
            "revision": 1,
            "generatedAt": "2026-12-28T00:00:00.000Z",
            "projects": projects,
            "groups": groups,
            "sessions": sessions,
        },
    });
    core.handle_raw_frame(machine, &frame.to_string(), NOW_MS)
        .expect("the frame parses")
        .changes
}

fn inputs(remote_state: Option<&str>) -> SidebarInputs {
    let tab = |id: &str, state: &str| MachineTabInput {
        picked_short_name: None,
        machine_id: id.to_string(),
        label: id.to_string(),
        short_name: String::new(),
        state: state.to_string(),
        message: None,
        fed: true,
        this_computer: false,
    };
    let mut inputs = SidebarInputs::default();
    inputs.host.machines = vec![tab("local", MACHINE_STATE_CONNECTED)];
    if let Some(state) = remote_state {
        inputs.host.machines.push(tab("m2", state));
    }
    inputs.host.merge_machines = true;
    inputs.ui.selected_machine_id = "local".to_string();
    inputs
}

fn two_computers(main: Option<&str>) -> Core {
    let mut core = Core::new();
    feed(
        &mut core,
        MachineId::Local,
        "S1",
        computer("1", main, false),
    );
    let other = MachineId::Remote("m2".to_string());
    feed(&mut core, other, "S2", computer("2", main, false));
    core
}

fn build(core: &Core, inputs: &SidebarInputs) -> SidebarView {
    SidebarViewModel::build_from_scratch(core, inputs, NOW_MS)
}

/// The chats of the one group `pick` chooses, sorted.
fn listed(view: &SidebarView, title: &str) -> Vec<String> {
    let mut ids: Vec<String> = view
        .groups
        .iter()
        .filter(|group| {
            let home = group
                .core
                .project_context
                .as_ref()
                .is_some_and(|p| p.is_home);
            match title {
                "Ghostex AI" => home,
                _ => !home && group.core.title == title,
            }
        })
        .flat_map(|group| group.core.sessions.iter())
        .filter_map(|row| row.row.key.as_ref())
        .map(|key| key.session_id.clone())
        .collect();
    ids.sort();
    ids
}

#[test]
fn everything_but_the_one_row_is_in_chats() {
    let mut core = Core::new();
    feed(
        &mut core,
        MachineId::Local,
        "S1",
        computer("1", None, false),
    );
    let view = build(&core, &inputs(None));
    assert_eq!(listed(&view, "Ghostex AI"), ["AI1"]);
    // The sleeping earlier chat is in the row's Earlier Chats alone.
    assert_eq!(listed(&view, "Chats"), ["ASK1", "AWAKE1", "LOOSE1"]);
    assert_eq!(listed(&view, "P1"), ["WORK1"]);
}

#[test]
fn chats_holds_what_moved_there_when_it_had_no_chat_of_its_own() {
    let mut core = Core::new();
    let (projects, mut sessions) = computer("1", None, false);
    sessions.retain(|session| session["sessionId"] != "LOOSE1");
    feed(&mut core, MachineId::Local, "S1", (projects, sessions));
    let view = build(&core, &inputs(None));
    assert_eq!(listed(&view, "Chats"), ["ASK1", "AWAKE1"]);
}

#[test]
fn a_computer_without_chats_keeps_its_chats_under_the_row() {
    let mut core = Core::new();
    feed(&mut core, MachineId::Local, "S1", computer("1", None, true));
    let view = build(&core, &inputs(None));
    assert_eq!(listed(&view, "Ghostex AI"), ["AI1", "ASK1", "AWAKE1"]);
}

#[test]
fn combined_computers_have_one_row_the_main_computers() {
    let chats = ["ASK1", "ASK2", "AWAKE1", "AWAKE2", "LOOSE1", "LOOSE2"];
    let connected = inputs(Some(MACHINE_STATE_CONNECTED));
    for (main, row, machine) in [
        (None, "AI1", "local"),
        (Some("S1"), "AI1", "local"),
        (Some("S2"), "AI2", "m2"),
        (Some("GONE"), "AI1", "local"),
    ] {
        let view = build(&two_computers(main), &connected);
        assert_eq!(listed(&view, "Ghostex AI"), [row], "main {main:?}");
        assert_eq!(listed(&view, "Chats"), chats, "main {main:?}");
        assert_eq!(view.home_headers.len(), 1);
        assert_eq!(view.home_headers[0].machine_id, machine);
        assert_eq!(view.chiefs.len(), 2);
    }
}

#[test]
fn this_computers_row_stands_in_while_the_main_computer_is_away() {
    let view = build(&two_computers(Some("S2")), &inputs(Some("disconnected")));
    assert_eq!(listed(&view, "Ghostex AI"), ["AI1"]);
}

#[test]
fn a_computer_hidden_with_the_old_icons_does_not_hide_the_row() {
    let core = two_computers(Some("S2"));
    let mut inputs = inputs(Some(MACHINE_STATE_CONNECTED));
    let group = build(&core, &inputs).home_headers[0].group_id.clone();
    let hidden = ghostex_gx_core::project_machine_key(&group, "m2");
    inputs.ui.collapse.hidden_project_machines.insert(hidden);
    assert_eq!(listed(&build(&core, &inputs), "Ghostex AI"), ["AI2"]);
}

#[test]
fn a_hidden_chats_shows_again() {
    let mut core = Core::new();
    feed(
        &mut core,
        MachineId::Local,
        "S1",
        computer("1", None, false),
    );
    let mut inputs = inputs(None);
    let shown = build(&core, &inputs);
    let chats = shown
        .groups
        .iter()
        .find(|group| group.core.title == "Chats");
    let id = chats.expect("Chats").core.group_id.clone();
    inputs.ui.hidden_items.group_ids.push(id);
    assert_eq!(listed(&build(&core, &inputs), "Chats").len(), 3);
}

#[test]
fn a_parked_ghostex_ai_is_still_the_row() {
    let mut core = Core::new();
    let (projects, mut sessions) = computer("1", None, false);
    sessions[0]["parkedAt"] = json!("2026-12-27T00:00:00.000Z");
    sessions[0]["isParked"] = json!(true);
    feed(&mut core, MachineId::Local, "S1", (projects, sessions));
    let view = build(&core, &inputs(None));
    let home = view.groups.iter().find(|group| {
        let project = group.core.project_context.as_ref();
        project.is_some_and(|project| project.is_home)
    });
    let sections = &home.expect("Ghostex AI").core.sections;
    assert_eq!(sections.len(), 1);
    assert_eq!(format!("{:?}", sections[0].id), "Pinned");
}

#[test]
fn another_computers_ghostex_ai_is_the_row_while_it_is_open() {
    let mut core = two_computers(Some("S1"));
    let session = SessionKey::remote("m2", "HOME2", "AI2");
    core.handle(
        Event::Intent(Intent::FocusSession {
            session,
            visible: None,
        }),
        NOW_MS + 1_000,
    );
    let view = build(&core, &inputs(Some(MACHINE_STATE_CONNECTED)));
    assert_eq!(listed(&view, "Ghostex AI"), ["AI2"]);
    // The header has it too, so a main computer without one doesn't add its "Ask anything" row.
    assert_eq!(view.home_headers[0].machine_id, "m2");
}

/// Hide disconnected computers takes that computer's rows out of the list, so the row is this
/// computer's again, although the other one's chat is still open or that one is the main computer.
#[test]
fn a_hidden_computer_that_dropped_out_does_not_take_the_row_along() {
    for main in ["S1", "S2"] {
        let mut core = two_computers(Some(main));
        let session = SessionKey::remote("m2", "HOME2", "AI2");
        core.handle(
            Event::Intent(Intent::FocusSession {
                session,
                visible: None,
            }),
            NOW_MS + 1_000,
        );
        let mut inputs = inputs(Some(MACHINE_STATE_CONNECTED));
        inputs.settings.hide_disconnected_machines = true;
        assert_eq!(listed(&build(&core, &inputs), "Ghostex AI"), ["AI2"]);
        core.handle(
            Event::Connection {
                machine: MachineId::Remote("m2".to_string()),
                update: ConnectionUpdate::Lost { error: None },
            },
            NOW_MS + 2_000,
        );
        let view = build(&core, &inputs);
        assert_eq!(listed(&view, "Ghostex AI"), ["AI1"], "main {main}");
        assert_eq!(view.home_headers[0].machine_id, "local");
        // Without the setting its faded row stays.
        inputs.settings.hide_disconnected_machines = false;
        assert_eq!(listed(&build(&core, &inputs), "Ghostex AI"), ["AI2"]);
    }
}

/// This computer and `m2`, whose Ghostex AI has `flags`.
fn other_wants(flags: Value) -> Core {
    let mut core = Core::new();
    let local = computer("1", Some("S1"), false);
    feed(&mut core, MachineId::Local, "S1", local);
    let (projects, mut sessions) = computer("2", Some("S1"), false);
    for (key, value) in flags.as_object().expect("flags") {
        sessions[0][key] = value.clone();
    }
    let other = MachineId::Remote("m2".to_string());
    feed(&mut core, other, "S2", (projects, sessions));
    core
}

fn row_dot(view: &SidebarView) -> Option<TileStatus> {
    let mut rows = view.groups.iter().flat_map(|group| &group.core.sessions);
    let row = rows.find(|row| row.row.is_chief).expect("Ghostex AI");
    row.row.elsewhere_dot(row.nesting.team_status)
}

#[test]
fn the_row_shows_what_another_computers_ghostex_ai_wants() {
    let connected = inputs(Some(MACHINE_STATE_CONNECTED));
    for (flags, dot) in [
        (json!({}), None),
        (json!({ "activity": "working" }), None),
        (
            json!({ "activity": "attention" }),
            Some(TileStatus::Attention),
        ),
        (
            json!({ "activity": "attention", "pendingQuestionCount": 1 }),
            Some(TileStatus::Question),
        ),
        (
            json!({ "awaitingApproval": true, "pendingQuestionCount": 1 }),
            Some(TileStatus::Approval),
        ),
    ] {
        let view = build(&other_wants(flags.clone()), &connected);
        assert_eq!(listed(&view, "Ghostex AI"), ["AI1"]);
        assert_eq!(row_dot(&view), dot, "{flags}");
    }
}

/// A worker nobody but the user can help is red on the row, although the row's own chat is idle: a
/// finished chat or a question on the other computer does not take that dot's place.
#[test]
fn a_dot_from_elsewhere_never_hides_the_red_one_of_a_worker() {
    let connected = inputs(Some(MACHINE_STATE_CONNECTED));
    for (theirs, over_idle) in [
        (json!({ "activity": "attention" }), TileStatus::Attention),
        (json!({ "pendingQuestionCount": 1 }), TileStatus::Question),
    ] {
        for stuck in [false, true] {
            let mut core = other_wants(theirs.clone());
            let (projects, mut sessions) = computer("1", Some("S1"), false);
            let mut worker =
                json!({ "coordinatorProjectId": "HOME1", "coordinatorSessionId": "AI1" });
            if stuck {
                worker["stuckSince"] = json!("2026-12-28T00:00:00.000Z");
            }
            sessions.push(session("P1", "WORKER1", "running", worker));
            feed(&mut core, MachineId::Local, "S1", (projects, sessions));
            let view = build(&core, &connected);
            let mut rows = view.groups.iter().flat_map(|group| &group.core.sessions);
            let row = rows.find(|row| row.row.is_chief).expect("Ghostex AI");
            assert_eq!(row.nesting.team_status.approval, stuck, "{theirs}");
            assert_eq!(row_dot(&view), (!stuck).then_some(over_idle), "{theirs}");
        }
    }
}

/// The sidebar keeps what it built; the row's own session does not move when the other one asks.
#[test]
fn the_dot_comes_and_goes_with_the_other_computer() {
    let connected = inputs(Some(MACHINE_STATE_CONNECTED));
    let other = || MachineId::Remote("m2".to_string());
    let mut core = other_wants(json!({}));
    let mut model = SidebarViewModel::new();
    model.update(&core, &connected, &Default::default(), NOW_MS);
    assert_eq!(row_dot(model.view()), None);
    let (projects, mut sessions) = computer("2", Some("S1"), false);
    sessions[0]["pendingQuestionCount"] = json!(1);
    let changes = feed(&mut core, other(), "S2", (projects, sessions));
    model.update(&core, &connected, &changes, NOW_MS + 1);
    assert_eq!(row_dot(model.view()), Some(TileStatus::Question));
    // A computer that dropped out shows no old dot.
    let lost = Event::Connection {
        machine: other(),
        update: ConnectionUpdate::Lost { error: None },
    };
    let changes = core.handle(lost, NOW_MS + 2).changes;
    model.update(&core, &connected, &changes, NOW_MS + 2);
    assert_eq!(row_dot(model.view()), None);
}

/// Its finished answer shows no blue while a thread under it still works, as on its own computer
/// (issue #3128); a question shows at once.
#[test]
fn another_computers_finished_answer_waits_for_its_threads() {
    let connected = inputs(Some(MACHINE_STATE_CONNECTED));
    let finished = json!({ "activity": "attention" });
    let asks = json!({ "activity": "attention", "pendingQuestionCount": 1 });
    for (theirs, thread, dot) in [
        (&finished, "working", None),
        (&finished, "done", Some(TileStatus::Attention)),
        (&asks, "working", Some(TileStatus::Question)),
    ] {
        let mut core = Core::new();
        let local = computer("1", Some("S1"), false);
        feed(&mut core, MachineId::Local, "S1", local);
        let (projects, mut sessions) = computer("2", Some("S1"), false);
        for (key, value) in theirs.as_object().expect("flags") {
            sessions[0][key] = value.clone();
        }
        sessions.push(session(
            "P2",
            "WORKER2",
            "running",
            json!({
                "coordinatorProjectId": "HOME2",
                "coordinatorSessionId": "AI2",
                "coordinatorThreadState": thread,
            }),
        ));
        let other = MachineId::Remote("m2".to_string());
        feed(&mut core, other, "S2", (projects, sessions));
        assert_eq!(row_dot(&build(&core, &connected)), dot, "{theirs} {thread}");
    }
}

/// Presses Collapse All on what is on screen; returns the projects that fold with it, and which
/// of them are folded after the press.
fn press_collapse_all(
    core: &Core,
    inputs: &mut SidebarInputs,
    store: &mut SidebarUiStore,
) -> (Vec<String>, Vec<String>) {
    let ids = foldable_project_ids(build(core, inputs).groups.iter());
    store.apply(SidebarUiIntent::ToggleAllProjects(ToggleAllProjectsInput {
        machine_id: "local".to_string(),
        group_ids: ids.clone(),
    }));
    inputs.ui.collapse = store.state().collapse.clone();
    let folded = ids
        .iter()
        .filter(|id| inputs.ui.collapse.collapsed_groups.contains(*id))
        .cloned()
        .collect();
    (ids, folded)
}

/// Ghostex AI's row never folds. Counted as an open project, it took the press for itself, and
/// projects folded by hand never opened again.
#[test]
fn collapse_all_opens_the_projects_folded_by_hand() {
    let mut core = Core::new();
    feed(
        &mut core,
        MachineId::Local,
        "S1",
        computer("1", None, false),
    );
    let mut inputs = inputs(None);
    let mut store = SidebarUiStore::new();
    let view = build(&core, &inputs);
    assert_eq!(listed(&view, "Ghostex AI"), ["AI1"]);
    let by_hand = foldable_project_ids(view.groups.iter());
    assert!(!by_hand.is_empty());
    for group_id in &by_hand {
        store.apply(SidebarUiIntent::ToggleGroupCollapsed {
            group_id: group_id.clone(),
        });
    }
    inputs.ui.collapse = store.state().collapse.clone();
    for group in &build(&core, &inputs).groups {
        let home = (group.core.project_context.as_ref()).is_some_and(|project| project.is_home);
        assert_eq!(group.core.collapsed, !home, "{}", group.core.title);
    }
    let (ids, folded) = press_collapse_all(&core, &mut inputs, &mut store);
    assert_eq!(ids, by_hand);
    assert!(folded.is_empty(), "the first press opens them: {folded:?}");
    let (_, folded) = press_collapse_all(&core, &mut inputs, &mut store);
    assert_eq!(folded, by_hand, "the second folds them");
    let (_, folded) = press_collapse_all(&core, &mut inputs, &mut store);
    assert!(folded.is_empty(), "the third opens them again: {folded:?}");
}

/// The button is faded there: nothing on screen folds.
#[test]
fn ghostex_ai_alone_has_nothing_to_collapse() {
    let mut core = Core::new();
    let (mut projects, mut sessions) = computer("1", None, true);
    projects.retain(|project| project["projectId"] == "HOME1");
    sessions.retain(|session| session["projectId"] == "HOME1");
    feed(&mut core, MachineId::Local, "S1", (projects, sessions));
    let view = build(&core, &inputs(None));
    assert_eq!(listed(&view, "Ghostex AI"), ["AI1", "AWAKE1"]);
    assert!(foldable_project_ids(view.groups.iter()).is_empty());
}
