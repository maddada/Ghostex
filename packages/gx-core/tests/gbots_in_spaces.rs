//! Where a GBot stands in the sidebar (the 2026-12-30 decision in sidebar_view/gbots.rs): in the
//! one Space that names it, at Home while none does, among the projects in the user's order, and
//! under the star after the user wrote to it. The phone has the same cases in
//! apps/mobile/app/src/spaces/gbotPlaces.test.ts.

use ghostex_gx_core::flow_lanes::{flow_list, FlowCopies, FlowDocument, FlowNewChats};
use ghostex_gx_core::protocol::SidebarSpacesState;
use ghostex_gx_core::unified_sidebar::unified_lane_inputs;
use ghostex_gx_core::{
    merged_projects_as_drawn, plan_merged_project_move, plan_project_move,
    plan_project_order_write, plan_project_step, CollectionsDocument, Core, Event, Intent,
    MachineId, MachineTabInput, OrderWrite, ProjectStepDirection, ProjectWrite, SideStateUpdate,
    SidebarInputs, SidebarView, SidebarViewModel, SpacesDocument, WorkspaceGroupsDocument,
    ACTIVE_SPACE_ID, HOME_SPACE_ID, MACHINE_STATE_CONNECTED, OTHER_SPACE_ID,
};
use serde_json::{json, Value};

/// 2026-12-30T12:00:00Z.
const NOW_MS: u64 = 1798632000000;
const AN_HOUR_AGO: &str = "2026-12-30T11:00:00.000Z";
const TWO_HOURS_AGO: &str = "2026-12-30T10:00:00.000Z";
const DAYS_AGO: &str = "2026-12-20T00:00:00.000Z";
const WORK: &str = "work";

/// A bot's row, `extra` on top of its look.
fn bot(id: &str, extra: Value) -> Value {
    let mut look = json!({ "id": id, "name": id, "face": "ghost:eyes", "color": "blue" });
    let object = look.as_object_mut().expect("an object");
    object.extend(extra.as_object().expect("an object").clone());
    look
}

/// The main chat of a bot, or a chat of a project, last used an hour ago.
fn chat(project: &str, extra: Value) -> Value {
    let mut chat = json!({
        "sessionId": format!("{project}-chat"),
        "projectId": project,
        "groupId": format!("{project}:active"),
        "kind": "agent",
        "surface": "workspace",
        "zmxName": format!("S-{project}"),
        "sortKey": format!("1:{project}"),
        "visibleInSidebarByDefault": true,
        "alias": project,
        "title": project,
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

struct Setup {
    /// Id, when it was made, and its look when it is a bot's.
    projects: Vec<(&'static str, &'static str, Option<Value>)>,
    chats: Vec<Value>,
    spaces: Value,
    order: Vec<&'static str>,
    collections: Value,
}

impl Default for Setup {
    /// Two projects in Work, one in no Space, and two bots nobody placed.
    fn default() -> Self {
        Self {
            projects: vec![
                ("shop", DAYS_AGO, None),
                ("site", DAYS_AGO, None),
                ("loose", DAYS_AGO, None),
                ("ada", DAYS_AGO, Some(bot("ada", json!({})))),
                ("bo", AN_HOUR_AGO, Some(bot("bo", json!({})))),
            ],
            chats: ["shop", "site", "loose", "ada", "bo"]
                .map(|id| chat(id, json!({})))
                .to_vec(),
            spaces: spaces(&["shop", "site"]),
            order: Vec::new(),
            collections: json!({ "collections": {}, "order": [] }),
        }
    }
}

fn spaces(in_work: &[&str]) -> Value {
    json!({
        "order": [WORK, "play"],
        "spaces": {
            WORK: { "spaceId": WORK, "name": "Work", "memberProjectIds": in_work },
            "play": { "spaceId": "play", "name": "Play", "memberProjectIds": [] },
        },
    })
}

impl Setup {
    /// What a computer with these projects and chats sends.
    fn frame(&self, server_id: &str) -> String {
        let rows = self.projects.iter().map(|(id, made, bot)| {
            json!({
                "projectId": id,
                "title": id,
                "path": format!("/home/me/{id}"),
                "pathState": "available",
                "groupIds": [format!("{id}:active")],
                "sortKey": format!("1:{id}"),
                "createdAt": made,
                "updatedAt": DAYS_AGO,
                "gbotsProject": bot.is_some(),
                "gbotsBot": bot,
            })
        });
        let groups = self.projects.iter().map(|(id, _, _)| {
            let of_project = self.chats.iter().filter(|chat| chat["projectId"] == *id);
            json!({
                "groupId": format!("{id}:active"),
                "projectId": id,
                "title": "Active",
                "sessionIds": of_project.map(|chat| chat["sessionId"].clone()).collect::<Vec<_>>(),
                "sortKey": format!("1:{id}:active"),
            })
        });
        let frame = json!({
            "type": "presentationSnapshot",
            "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
            "serverId": server_id,
            "revision": 1,
            "snapshot": {
                "revision": 1,
                "generatedAt": AN_HOUR_AGO,
                "projects": rows.collect::<Vec<_>>(),
                "groups": groups.collect::<Vec<_>>(),
                "sessions": self.chats,
            },
        });
        frame.to_string()
    }

    fn core(&self) -> Core {
        let mut core = Core::new();
        core.handle_raw_frame(MachineId::Local, &self.frame("S1h"), NOW_MS)
            .expect("the frame parses");
        let read = |value: &Value| value.clone();
        for update in [
            SideStateUpdate::Spaces(
                serde_json::from_value::<SidebarSpacesState>(read(&self.spaces)).expect("Spaces"),
            ),
            SideStateUpdate::ProjectCollections(
                serde_json::from_value(read(&self.collections)).expect("collections"),
            ),
            SideStateUpdate::WorkspaceGroups(
                serde_json::from_value(json!({ "projectOrder": self.order, "projects": {} }))
                    .expect("an order"),
            ),
        ] {
            let intent = Intent::SetSideState {
                machine: MachineId::Local,
                update: Box::new(update),
            };
            core.handle(Event::Intent(intent), NOW_MS);
        }
        core
    }

    /// The projects the Space draws, in order.
    fn drawn(&self, space: &str) -> Vec<String> {
        let view = SidebarViewModel::build_from_scratch(&self.core(), &inputs(space), NOW_MS);
        names_drawn(&view)
    }

    fn spaces_shown(&self) -> Vec<String> {
        let view = SidebarViewModel::build_from_scratch(&self.core(), &inputs(WORK), NOW_MS);
        view.spaces.iter().map(|space| space.id.clone()).collect()
    }
}

/// The projects of a list from top to bottom, folders opened up.
fn names_drawn(view: &SidebarView) -> Vec<String> {
    let of = |id: &str| id.rsplit(':').next().unwrap_or(id).to_string();
    let items = view.order.iter().flat_map(|item| {
        let mut folders = view.collections.iter();
        match folders.find(|it| it.collection_id == item.id) {
            Some(folder) => folder.group_ids.iter().map(|id| of(id)).collect(),
            None => vec![of(&item.id)],
        }
    });
    items.collect()
}

fn inputs(space: &str) -> SidebarInputs {
    let mut inputs = SidebarInputs::default();
    inputs.host.machines = vec![MachineTabInput {
        picked_short_name: None,
        machine_id: "local".to_string(),
        label: "local".to_string(),
        short_name: String::new(),
        state: MACHINE_STATE_CONNECTED.to_string(),
        message: None,
        fed: true,
        this_computer: false,
    }];
    inputs.host.merge_machines = true;
    inputs.ui.selected_machine_id = "local".to_string();
    inputs.settings.sidebar_spaces_enabled = true;
    inputs.settings.gbots_enabled = true;
    let picked = &mut inputs.ui.collapse.selected_space_by_section;
    picked.insert("local".to_string(), space.to_string());
    inputs
}

#[test]
fn a_bot_nobody_placed_is_at_home_and_nowhere_else() {
    let setup = Setup::default();
    // The newest first.
    assert_eq!(setup.drawn(HOME_SPACE_ID), ["bo", "ada"]);
    assert_eq!(setup.drawn(WORK), ["shop", "site"]);
    assert_eq!(setup.drawn(OTHER_SPACE_ID), ["loose"]);
}

/// Another computer sends its bots whether GBots are on here or not.
#[test]
fn no_list_has_a_bot_while_gbots_are_off_here() {
    let core = Setup {
        spaces: spaces(&["shop", "ada"]),
        ..Setup::default()
    }
    .core();
    for space in [HOME_SPACE_ID, WORK, OTHER_SPACE_ID] {
        let mut inputs = inputs(space);
        inputs.settings.gbots_enabled = false;
        let view = SidebarViewModel::build_from_scratch(&core, &inputs, NOW_MS);
        let bots = view
            .order
            .iter()
            .filter(|item| item.id.ends_with(":ada") || item.id.ends_with(":bo"));
        assert_eq!(bots.count(), 0, "{space}");
    }
}

#[test]
fn a_placed_bot_is_in_its_space_alone_and_home_again_once_that_is_gone() {
    let mut setup = Setup {
        spaces: spaces(&["shop", "site", "ada"]),
        ..Setup::default()
    };
    assert_eq!(setup.drawn(HOME_SPACE_ID), ["bo"]);
    assert_eq!(setup.drawn(WORK), ["ada", "shop", "site"]);
    setup.spaces = json!({ "order": [], "spaces": {} });
    assert_eq!(setup.drawn(HOME_SPACE_ID), ["bo", "ada"]);
    assert_eq!(setup.drawn(OTHER_SPACE_ID), ["loose", "shop", "site"]);
}

#[test]
fn a_space_that_holds_only_a_bot_stays() {
    let setup = Setup {
        spaces: spaces(&["ada"]),
        ..Setup::default()
    };
    assert!(setup.spaces_shown().contains(&WORK.to_string()));
    assert_eq!(setup.drawn(WORK), ["ada"]);
}

#[test]
fn a_bot_in_a_folder_of_projects_is_in_the_folders_space() {
    let mut in_work = spaces(&["shop"]);
    in_work["spaces"][WORK]["memberCollectionIds"] = json!(["c1"]);
    let setup = Setup {
        spaces: in_work,
        collections: json!({
            "collections": {
                "c1": { "collectionId": "c1", "title": "Folder", "projectIds": ["site", "ada"], "color": "#3f8fc7" },
            },
            "order": ["c1"],
        }),
        ..Setup::default()
    };
    assert_eq!(setup.drawn(HOME_SPACE_ID), ["bo"]);
    let mut work = setup.drawn(WORK);
    work.sort();
    assert_eq!(work, ["ada", "shop", "site"]);
}

#[test]
fn a_bot_stands_where_it_was_dropped_and_what_an_older_version_saved_says_nothing() {
    let mut setup = Setup {
        spaces: spaces(&["shop", "site", "ada", "bo"]),
        // What a drag of a project saved before bots stood among them.
        order: vec!["site", "shop", "loose", "ada", "bo"],
        ..Setup::default()
    };
    assert_eq!(setup.drawn(WORK), ["bo", "ada", "site", "shop"]);
    setup.order = vec!["site", "gbot:ada", "shop", "loose", "ada", "bo"];
    assert_eq!(setup.drawn(WORK), ["bo", "site", "ada", "shop"]);
    setup.order = vec!["site", "shop", "gbot:bo", "gbot:ada"];
    assert_eq!(setup.drawn(WORK), ["site", "shop", "bo", "ada"]);
}

#[test]
fn the_star_has_a_bot_the_user_wrote_to_and_none_that_ran_by_itself() {
    let wrote = |at: &str| json!({ "lastUserMessageAt": at });
    let with = |look: Value, extra: Value| Setup {
        projects: vec![("ada", DAYS_AGO, Some(bot("ada", look)))],
        chats: vec![chat("ada", extra)],
        ..Setup::default()
    };
    let listed = |look: Value, extra: Value| !with(look, extra).drawn(ACTIVE_SPACE_ID).is_empty();
    assert!(listed(json!({}), wrote(AN_HOUR_AGO)));
    assert!(!listed(json!({}), json!({})));
    assert!(!listed(json!({}), json!({ "activity": "working" })));
    assert!(!listed(json!({}), wrote(DAYS_AGO)));
    assert!(listed(json!({ "pinned": true }), json!({})));
    // Taken out, and back with the next message.
    assert!(!listed(
        json!({ "leftActiveAt": AN_HOUR_AGO }),
        wrote(TWO_HOURS_AGO)
    ));
    assert!(listed(
        json!({ "leftActiveAt": TWO_HOURS_AGO }),
        wrote(AN_HOUR_AGO)
    ));
}

/// The project order a drag saves.
fn order_of(core: &Core, inputs: &SidebarInputs, write: &ProjectWrite) -> Option<Vec<String>> {
    let ProjectWrite::GroupOrder { group_ids, placed } = write else {
        return None;
    };
    let message = json!({
        "type": "syncGroupOrder",
        "groupIds": group_ids,
        "placedGroupIds": placed,
    });
    let saved = WorkspaceGroupsDocument::default();
    let plan = plan_project_order_write(core, inputs, &saved, &message)?;
    plan.writes.into_iter().find_map(|write| match write {
        OrderWrite::EditDocument { document } => Some(document.project_order),
        _ => None,
    })
}

/// The order after `project` was dropped above or below `target`: in this computer's own list, and
/// in the one of every computer.
fn order_after(setup: &Setup, project: &str, position: &str, target: &str) -> Vec<String> {
    let core = setup.core();
    let inputs = inputs(HOME_SPACE_ID);
    let command = json!({
        "type": "moveGroup",
        "groupId": format!("combined-project:{project}"),
        "targetGroupId": format!("combined-project:{target}"),
        "position": position,
    });
    let none = CollectionsDocument::empty();
    let plan = plan_project_move(&core, &inputs, &none, None, &command, 1).expect("a plan");
    let own = plan
        .writes
        .iter()
        .find_map(|write| order_of(&core, &inputs, write));
    let view = SidebarViewModel::build_from_scratch(&core, &inputs, NOW_MS);
    let rows = &view.merged_project_rows;
    if !rows.is_empty() {
        let plan = plan_merged_project_move(&core, &inputs, rows, &none, None, &command, 1);
        let merged = plan
            .expect("a plan")
            .writes
            .into_iter()
            .find_map(|write| match write {
                ProjectWrite::MergedGroupOrder { project_ids, .. } => Some(project_ids),
                _ => None,
            });
        assert_eq!(merged, own);
    }
    own.expect("an order")
}

/// Pinning a new bot brings it to the top; one with a place stays there.
#[test]
fn a_drag_gives_no_place_to_the_new_bots_above_it() {
    let mut setup = Setup {
        order: vec!["shop", "site", "loose"],
        ..Setup::default()
    };
    assert_eq!(
        order_after(&setup, "site", "before", "shop"),
        ["bo", "ada", "site", "shop", "loose"]
    );
    assert_eq!(
        order_after(&setup, "ada", "after", "shop"),
        ["bo", "shop", "gbot:ada", "site", "loose"]
    );
    // Dropped above a new bot it stays there only when that one has a place too.
    assert_eq!(
        order_after(&setup, "ada", "before", "bo"),
        ["gbot:ada", "gbot:bo", "shop", "site", "loose"]
    );
    setup.order = vec!["shop", "gbot:ada", "site", "loose"];
    assert_eq!(
        order_after(&setup, "loose", "before", "shop"),
        ["bo", "loose", "shop", "gbot:ada", "site"]
    );
}

/// In the one list another computer's bot is named by its computer, and gets its place by the same
/// rule.
#[test]
fn another_computers_bot_gets_a_place_only_by_its_own_drag() {
    let setup = Setup::default();
    let mut core = setup.core();
    let studio = Setup {
        projects: vec![
            ("depot", DAYS_AGO, None),
            ("otto", DAYS_AGO, Some(bot("otto", json!({})))),
        ],
        chats: vec![chat("depot", json!({})), chat("otto", json!({}))],
        ..Setup::default()
    };
    let machine = MachineId::Remote("studio".to_string());
    core.handle_raw_frame(machine, &studio.frame("S2h"), NOW_MS)
        .expect("the frame parses");
    let mut inputs = inputs(HOME_SPACE_ID);
    let mut tab = inputs.host.machines[0].clone();
    tab.machine_id = "studio".to_string();
    inputs.host.machines.push(tab);
    let view = SidebarViewModel::build_from_scratch(&core, &inputs, NOW_MS);
    let rows = &view.merged_project_rows;
    let group = |id: &str| {
        let row = rows.iter().find(|row| row.project_ids[0].ends_with(id));
        row.expect("a row").group_id.clone()
    };
    let order = |project: &str, target: &str| {
        let command = json!({
            "type": "moveGroup",
            "groupId": group(project),
            "targetGroupId": group(target),
            "position": "before",
        });
        let none = CollectionsDocument::empty();
        let plan = plan_merged_project_move(&core, &inputs, rows, &none, None, &command, 1);
        let writes = plan.expect("a plan").writes.into_iter();
        let mut orders = writes.filter_map(|write| match write {
            ProjectWrite::MergedGroupOrder { project_ids, .. } => Some(project_ids),
            _ => None,
        });
        orders.next().expect("an order")
    };
    let after_a_project = order("site", "shop");
    let (new, placed) = (
        "remote:studio:project:otto",
        "gbot:remote:studio:project:otto",
    );
    assert!(
        after_a_project.iter().any(|id| id == new),
        "{after_a_project:?}"
    );
    let after_the_bot = order("otto", "site");
    let at = |id: &str| after_the_bot.iter().position(|known| known == id);
    assert_eq!(at(placed).map(|at| at + 1), at("site"), "{after_the_bot:?}");
}

/// The strips of Ghostex Flow, and so its overview, are in the order of the one list of all
/// computers: another computer's bot nobody placed is on top, its projects stand where they were
/// dragged, and a folder's projects are together.
#[test]
fn the_strips_of_flow_are_in_the_order_of_the_one_list() {
    let folder = json!({
        "collections": {
            "c1": { "collectionId": "c1", "title": "Folder", "projectIds": ["shop", "loose"], "color": "#3f8fc7" },
        },
        "order": ["c1"],
    });
    let studio = Setup {
        projects: vec![
            ("depot", DAYS_AGO, None),
            ("otto", DAYS_AGO, Some(bot("otto", json!({})))),
        ],
        chats: vec![chat("depot", json!({})), chat("otto", json!({}))],
        ..Setup::default()
    };
    let depot = "remote:studio:project:depot";
    let otto = "gbot:remote:studio:project:otto";
    let none = json!({ "collections": {}, "order": [] });
    for (order, collections, expected) in [
        // Nothing dragged: only the new bots lead.
        (
            vec![],
            &none,
            ["bo", "ada", "otto", "loose", "shop", "site", "depot"],
        ),
        (
            vec!["shop", depot, "gbot:ada", "site", otto, "loose"],
            &none,
            ["bo", "shop", "depot", "ada", "site", "otto", "loose"],
        ),
        (
            vec!["shop", depot, "gbot:ada", "site", otto, "loose"],
            &folder,
            ["bo", "shop", "loose", "depot", "ada", "site", "otto"],
        ),
    ] {
        let setup = Setup {
            order,
            collections: collections.clone(),
            spaces: json!({ "order": [], "spaces": {} }),
            ..Setup::default()
        };
        let mut core = setup.core();
        let machine = MachineId::Remote("studio".to_string());
        core.handle_raw_frame(machine.clone(), &studio.frame("S2h"), NOW_MS)
            .expect("the frame parses");
        let mut inputs = inputs(HOME_SPACE_ID);
        inputs.settings.sidebar_spaces_enabled = false;
        let mut tab = inputs.host.machines[0].clone();
        tab.machine_id = "studio".to_string();
        inputs.host.machines.push(tab);

        let view = SidebarViewModel::build_from_scratch(&core, &inputs, NOW_MS);
        assert_eq!(names_drawn(&view), expected, "the sidebar");

        let views = [MachineId::Local, machine].map(|machine| {
            let lane = unified_lane_inputs(&inputs, &machine);
            let view = SidebarViewModel::build_from_scratch(&core, &lane, NOW_MS);
            (machine, view)
        });
        let rows = &view.merged_project_rows;
        let store = core.presentation();
        let list = flow_list(
            store,
            &inputs,
            &merged_projects_as_drawn(store, &inputs, rows, false),
            views.iter().map(|(machine, view)| (machine, view, None)),
            &FlowDocument::default(),
            &FlowNewChats::default(),
            FlowCopies::Together,
            NOW_MS,
        );
        let strips: Vec<&str> = list.lanes().map(|lane| lane.name.as_str()).collect();
        assert_eq!(strips, expected, "the strips");
    }
}

/// What is dropped on a Space goes to its top (the 2026-09-08 decision in project_move.rs), above
/// the new bots there. Those at Home stay new.
#[test]
fn a_project_dropped_on_a_space_stands_above_its_new_bots() {
    let mut setup = Setup {
        spaces: spaces(&["shop", "site", "ada"]),
        ..Setup::default()
    };
    let (spaces, order) = dropped(&setup, "loose", WORK).expect("Work takes it");
    assert!(order.contains(&"gbot:ada".to_string()), "{order:?}");
    assert!(order.contains(&"bo".to_string()), "{order:?}");
    setup.spaces = spaces;
    setup.order = order.into_iter().map(|name| &*name.leak()).collect();
    assert_eq!(setup.drawn(WORK), ["loose", "ada", "shop", "site"]);
    assert_eq!(setup.drawn(HOME_SPACE_ID), ["bo"]);
}

/// Move Project Up and Down never step over a bot, which can be in another Space.
#[test]
fn a_project_steps_over_projects_only() {
    let setup = Setup {
        order: vec!["shop", "gbot:ada", "site", "loose"],
        ..Setup::default()
    };
    let (core, inputs) = (setup.core(), inputs(WORK));
    let step = |project| plan_project_step(&core, &inputs, project, ProjectStepDirection::Up);
    let over = step("site").expect("a plan").expect("a step");
    assert_eq!(over.target_group_id, "combined-project:shop");
    assert_eq!(step("shop"), Ok(None));
}

/// What dropping `project` on the tile of `space` writes; `None` when it takes no such drop.
fn dropped(setup: &Setup, project: &str, space: &str) -> Option<(Value, Vec<String>)> {
    let core = setup.core();
    let inputs = inputs(WORK);
    let command = json!({
        "type": "moveToSpace",
        "sourceKind": "group",
        "sourceId": format!("combined-project:{project}"),
        "spaceId": space,
    });
    let (collections, spaces) = (
        CollectionsDocument::empty(),
        SpacesDocument::from_echo_json(&setup.spaces).expect("Spaces"),
    );
    let plan = plan_project_move(&core, &inputs, &collections, Some(&spaces), &command, 1)?;
    if plan.refusal.is_some() {
        return None;
    }
    let mut document = None;
    let mut order = Vec::new();
    for write in plan.writes {
        match &write {
            ProjectWrite::EditSpaces { document: spaces } => document = Some(spaces.to_wire_json()),
            ProjectWrite::GroupOrder { .. } => order = order_of(&core, &inputs, &write)?,
            _ => {}
        }
    }
    Some((document?, order))
}

#[test]
fn a_drop_on_a_space_moves_the_bot_there_and_one_on_home_takes_it_back() {
    let setup = Setup::default();
    let (spaces, order) = dropped(&setup, "ada", WORK).expect("Work takes it");
    let members = &spaces["spaces"][WORK]["memberProjectIds"];
    assert_eq!(*members, json!(["ada", "shop", "site"]));
    assert_eq!(order.first().map(String::as_str), Some("gbot:ada"));
    let placed = Setup {
        spaces,
        ..Setup::default()
    };
    let (spaces, _) = dropped(&placed, "ada", HOME_SPACE_ID).expect("Home takes it back");
    let members = &spaces["spaces"][WORK]["memberProjectIds"];
    assert_eq!(*members, json!(["shop", "site"]));
    // Other is what no Space has, which is Home's for a bot; Home takes no project.
    assert!(dropped(&placed, "ada", OTHER_SPACE_ID).is_none());
    assert!(dropped(&placed, "shop", HOME_SPACE_ID).is_none());
}
