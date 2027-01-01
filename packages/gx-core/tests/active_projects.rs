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
    Core, Event, Intent, MachineId, MachineTabInput, OpenedLast, ProjectKey, SessionKey,
    SideStateUpdate, SidebarInputs, SidebarViewModel, ACTIVE_SPACE_ID, MACHINE_STATE_CONNECTED,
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
        // Two clones of one repository.
        let origin = matches!(*id, "release" | "mine" | "worker-release")
            .then_some("https://github.com/me/release.git");
        json!({
            "projectId": id,
            "isHome": *id == "home",
            "isNoProject": *id == "chats",
            // A folder only an agent's worker made a project.
            "addedByAgent": id.starts_with("worker-"),
            "gitRemoteOriginUrl": origin,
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

/// The Unified sidebar's cards under Active projects, each with its threads.
fn unified(core: &Core) -> Vec<(String, Vec<String>)> {
    let other = MachineId::Remote(OTHER.to_string());
    cards(&[lane(core, MachineId::Local), lane(core, other)])
}

/// One computer's list as the Unified sidebar reads it.
fn lane(core: &Core, machine: MachineId) -> (MachineId, SidebarViewModel) {
    let mut model = SidebarViewModel::new();
    let inputs = neutral_indicator_inputs(&inputs(), &machine);
    model.update(core, &inputs, &Default::default(), NOW_MS);
    (machine, model)
}

fn cards(lanes: &[(MachineId, SidebarViewModel)]) -> Vec<(String, Vec<String>)> {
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
    let cards = shelves.into_iter().flatten().map(|card| {
        let threads = card.threads.iter();
        let mut threads: Vec<String> = threads
            .map(|thread| thread.session.row.alias.clone())
            .collect();
        threads.sort();
        (card.session.row.alias.clone(), threads)
    });
    let mut cards: Vec<_> = cards.collect();
    cards.sort();
    cards
}

#[test]
fn the_unified_sidebar_lists_the_same_and_keeps_the_threads_under_the_coordinators_card() {
    let threads = ["build", "helper", "rebuild"].map(str::to_string);
    assert_eq!(
        unified(&as_reported()),
        [("lead".to_string(), threads.to_vec())]
    );
}

/// Ghostex AI of a computer, last used days ago, with its chats on other computers.
fn ghostex_ai(remote_threads: Value) -> Value {
    chat(
        "home",
        "ai",
        json!({ "isChief": true, "meaningfulActivityAt": DAYS_AGO, "coordinatorRemoteThreads": remote_threads }),
    )
}

const HOME: (&str, &str) = ("home", "/home/me/.config/ghostex/home");
const SITE: (&str, &str) = ("site", "/Users/me/site");

const CHATS: (&str, &str) = ("chats", "/home/me/.config/ghostex/no-project");

/// The chat with a computer's Ghostex AI, last used at `used`.
fn talked(id: &str, used: &str, extra: Value) -> Value {
    let mut talked = chat("home", id, json!({ "meaningfulActivityAt": used }));
    let object = talked.as_object_mut().expect("an object");
    object.extend(extra.as_object().expect("an object").clone());
    talked
}

#[test]
fn chats_without_a_project_are_listed_while_one_of_them_is_recent() {
    let here = |used: &str| {
        let chats = [
            chat("chats", "note", json!({ "meaningfulActivityAt": used })),
            chat(
                "chats",
                "older",
                json!({ "meaningfulActivityAt": DAYS_AGO }),
            ),
            chat("shop", "till", json!({})),
        ];
        listed(&core(
            (&[CHATS, ("shop", "/home/me/shop")], &chats),
            (&[], &[]),
        ))
    };
    let of = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    let shop = ("shop".to_string(), of(&["till"]));
    // First, as in Home, with every chat of theirs.
    let chats = ("Chats".to_string(), of(&["note", "older"]));
    assert_eq!(here(AN_HOUR_AGO), [chats, shop.clone()]);
    assert_eq!(here(DAYS_AGO), [shop]);
}

#[test]
fn ghostex_ai_is_listed_while_a_chat_with_any_computers_is_recent() {
    let chief = json!({ "isChief": true });
    let earlier = json!({ "chiefEarlier": true, "lifecycleState": "sleeping" });
    let rows =
        |here: &[Value], there: &[Value]| listed(&core((&[HOME, CHATS], here), (&[HOME], there)));
    let old = talked("ai", DAYS_AGO, chief.clone());
    let recent = talked("ai", AN_HOUR_AGO, chief.clone());
    let row = [("home".to_string(), vec!["ai".to_string()])];
    assert_eq!(rows(&[old.clone()], &[old.clone()]), []);
    assert_eq!(rows(&[recent.clone()], &[old.clone()]), row);
    // Its one row stands for the other computer's too, and for the chat before New Chat.
    assert_eq!(rows(&[old.clone()], &[recent]), row);
    let before = talked("before", AN_HOUR_AGO, earlier.clone());
    assert_eq!(rows(&[old.clone(), before], &[]), row);
    let long_before = talked("before", DAYS_AGO, earlier);
    assert_eq!(rows(&[old, long_before], &[]), []);
}

#[test]
fn what_another_computers_ghostex_ai_started_keeps_its_project_once_it_is_done() {
    let asked = json!({ "coordinatorProjectId": "home", "coordinatorSessionId": "ai" });
    let core = core(
        (&[HOME], &[ghostex_ai(json!([]))]),
        (
            &[HOME, SITE],
            &[ghostex_ai(json!([])), thread("site", "asked", asked)],
        ),
    );
    assert!(names(&core).contains(&"site".to_string()));
    assert!(unified(&core).iter().any(|(card, _)| card == "asked"));
}

#[test]
fn what_ghostex_ai_here_started_on_another_computer_keeps_its_project_once_it_is_done() {
    let started = json!([
        { "serverId": "S2t", "projectId": "site", "sessionId": "asked",
          "threadState": "finished", "startedByCoordinator": true },
    ]);
    let asked = |id| chat("site", id, json!({ "startedByCoordinator": true }));
    let with = |id| {
        core(
            (&[HOME], &[ghostex_ai(started.clone())]),
            (&[SITE], &[asked(id)]),
        )
    };
    assert!(names(&with("asked")).contains(&"site".to_string()));
    assert!(unified(&with("asked"))
        .iter()
        .any(|(card, _)| card == "asked"));
    // The same chat, which no Ghostex AI names.
    assert!(!names(&with("other")).contains(&"site".to_string()));
    assert!(!unified(&with("other"))
        .iter()
        .any(|(card, _)| card == "other"));
}

#[test]
fn a_computer_that_loads_later_brings_what_its_ghostex_ai_asked_for_here() {
    let started = json!([
        { "serverId": "S1h", "projectId": "site", "sessionId": "asked",
          "threadState": "finished", "startedByCoordinator": true },
    ]);
    let asked = chat("site", "asked", json!({ "startedByCoordinator": true }));
    let asked = [asked];
    let here: (&[(&str, &str)], &[Value]) = (&[SITE], &asked);
    let before = core(here, (&[], &[]));
    let after = core(here, (&[HOME], &[ghostex_ai(started)]));
    // This computer's list is not worked out again when the other one loads.
    let other = MachineId::Remote(OTHER.to_string());
    let lanes = [lane(&before, MachineId::Local), lane(&after, other)];
    assert!(cards(&lanes).iter().any(|(card, _)| card == "asked"));
}

#[test]
fn agents_clone_listed_first_does_not_make_the_users_folder_an_agents_folder() {
    let mine = [("mine", "/Users/me/release")];
    let terminal = |project, used| {
        chat(
            project,
            "terminal",
            json!({ "kind": "terminal", "meaningfulActivityAt": used }),
        )
    };
    let used = |clone, folder| {
        listed(&core(
            (&[("release", WORK)], &[terminal("release", clone)]),
            (&mine, &[terminal("mine", folder)]),
        ))
    };
    let both = ["terminal", "terminal"].map(str::to_string).to_vec();
    // One entry, named after the first copy.
    assert_eq!(used(DAYS_AGO, AN_HOUR_AGO), [("release".to_string(), both)]);
    assert!(used(AN_HOUR_AGO, DAYS_AGO).is_empty());
}

#[test]
fn an_agents_chat_that_asks_the_user_keeps_its_project_when_no_coordinator_is_listed() {
    let projects = [("site", "/home/me/site")];
    let asks = thread("site", "T", json!({ "pendingQuestionCount": 1 }));
    assert_eq!(alone(&projects, &[asks]), ["site"]);
    let finished = thread("site", "T", json!({ "activity": "attention" }));
    assert_eq!(alone(&projects, &[finished]), Vec::<String>::new());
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

/// Every project the full list draws, each with its chats.
fn all_projects(core: &Core, change: impl Fn(&mut SidebarInputs)) -> Vec<(String, Vec<String>)> {
    let mut inputs = inputs();
    inputs.settings.sidebar_spaces_enabled = false;
    change(&mut inputs);
    let view = SidebarViewModel::build_from_scratch(core, &inputs, NOW_MS);
    let groups = view.groups.iter().map(|group| {
        let rows = group.core.sessions.iter();
        let mut chats: Vec<String> = rows.map(|chat| chat.row.alias.clone()).collect();
        chats.sort();
        (group.core.title.clone(), chats)
    });
    groups.collect()
}

/// The user's yes to Q3762 (`is_empty_worker_folder` in sidebar_view/assemble.rs).
#[test]
fn a_folder_only_a_worker_made_a_project_is_not_in_the_full_list() {
    let projects = [
        ("shop", "/home/me/shop"),
        ("worker-clock", "/home/me/clock"),
    ];
    let shop = |chats: &[&str]| {
        let chats = chats.iter().map(|chat| (*chat).to_string()).collect();
        ("shop".to_string(), chats)
    };
    let clock = |chat: &str| {
        let chats = Vec::from_iter((!chat.is_empty()).then(|| chat.to_string()));
        ("worker-clock".to_string(), chats)
    };
    let list = |chats: &[Value]| all_projects(&core((&projects, chats), (&[], &[])), |_| {});

    // The worker is under its coordinator, and stays there once it is done.
    let working = thread("worker-clock", "build", json!({ "activity": "working" }));
    let list_of_working = list(&[lead(json!({})), working]);
    assert_eq!(list_of_working, [shop(&["build", "lead"])]);
    assert_eq!(list(&[lead(json!({}))]), [shop(&["lead"])]);

    // A chat of its own, and a worker whose coordinator is gone, need the project.
    let own = chat("worker-clock", "mine", json!({}));
    assert_eq!(
        list(&[lead(json!({})), own]),
        [shop(&["lead"]), clock("mine")]
    );
    let left = thread("worker-clock", "build", json!({}));
    assert_eq!(list(&[left]), [shop(&[]), clock("build")]);

    // Neither row counts or brings it back but Show hidden.
    let alone = core((&projects, &[lead(json!({}))]), (&[], &[]));
    let all = |inputs: &mut SidebarInputs| {
        inputs.settings.hide_projects_without_sessions = true;
        inputs.ui.show_all_projects = true;
    };
    assert_eq!(all_projects(&alone, all), [shop(&["lead"])]);
    let hidden = |inputs: &mut SidebarInputs| inputs.ui.show_hidden = true;
    assert_eq!(all_projects(&alone, hidden), [shop(&["lead"]), clock("")]);
}

/// In Flow an open chat keeps its project in the list, but a worker is drawn under its coordinator.
#[test]
fn opening_a_worker_in_flow_does_not_bring_its_folder_back() {
    let projects = [
        ("shop", "/home/me/shop"),
        ("worker-clock", "/home/me/clock"),
    ];
    let core = core(
        (
            &projects,
            &[
                lead(json!({})),
                thread("worker-clock", "build", json!({ "activity": "working" })),
            ],
        ),
        (&[], &[]),
    );
    let opened = |inputs: &mut SidebarInputs| {
        let worker = SessionKey {
            machine: MachineId::Local,
            project_id: "worker-clock".to_string(),
            session_id: "build".to_string(),
        };
        let shop = ProjectKey {
            machine: MachineId::Local,
            project_id: "shop".to_string(),
        };
        inputs.ui.opened_last = OpenedLast::Flow {
            session: Some(worker),
            group: Some(shop.to_sidebar_group_id()),
        };
    };
    let names: Vec<String> = all_projects(&core, opened)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["shop"]);
}

#[test]
fn the_users_own_copy_of_a_workers_folder_keeps_the_project() {
    let mine = [("mine", "/Users/me/release")];
    let workers = [("worker-release", "/home/me/release")];
    let count = |there: &[(&str, &str)]| {
        let core = core((&workers, &[]), (there, &[]));
        all_projects(&core, |_| {}).len()
    };
    assert_eq!(count(&mine), 1);
    assert_eq!(count(&workers), 0);
    assert_eq!(count(&[]), 0);
}
