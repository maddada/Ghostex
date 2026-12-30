//! Delete in a chat's menu: where it is, what it asks and which rows have none (delete_chat.rs).

use serde_json::{json, Value};

use super::group::MenuGroup;
use super::item::MenuItem;
use super::layout::{session_menu_layout, LayoutNode, SessionMenuSpot};
use super::session::{session_menu, session_menu_places, SessionMenuInput};
use super::AgentChoicePlace;
use crate::core::Core;
use crate::keys::{MachineId, SessionKey};
use crate::sidebar_view::tags::TagCatalog;
use crate::sidebar_view::view::SessionRow;
use crate::{CloseConfirmMode, SidebarSettings};

use super::delete_chat::{delete_offer, STOPS_WORK, STOPS_WORK_THREADS_STAY, THREADS_STAY};

const NOW_MS: u64 = 1_790_000_000_000;

fn session(id: &str, extra: Value) -> Value {
    let mut session = json!({
        "sessionId": id, "projectId": "P1", "groupId": "P1:active", "kind": "agent",
        "surface": "workspace", "zmxName": id, "sortKey": id,
        "visibleInSidebarByDefault": true, "alias": id, "activity": "idle",
        "pendingQuestionCount": 0, "lifecycleState": "running",
        "createdAt": "2026-12-01T00:00:00.000Z", "updatedAt": "2026-12-01T00:00:00.000Z",
    });
    for (key, value) in extra.as_object().into_iter().flatten() {
        session[key] = value.clone();
    }
    session
}

/// This computer's list, from a gxserver that has `/api/deleteSession` or, without `can`, an older
/// one.
fn core(can: bool, sessions: Vec<Value>) -> Core {
    let ids: Vec<Value> = sessions.iter().map(|s| s["sessionId"].clone()).collect();
    let mut snapshot = json!({
        "revision": 1,
        "generatedAt": "2026-12-01T00:00:00.000Z",
        "projects": [{
            "projectId": "P1", "title": "Garden", "path": "/garden", "pathState": "available",
            "groupIds": ["P1:active"], "sortKey": "1",
            "createdAt": "2026-12-01T00:00:00.000Z", "updatedAt": "2026-12-01T00:00:00.000Z",
        }],
        "groups": [{
            "groupId": "P1:active", "projectId": "P1", "title": "Active", "sessionIds": ids,
            "sortKey": "1",
        }],
        "sessions": sessions,
    });
    if can {
        snapshot["capabilities"] = json!({ "deleteSession": true });
    }
    let frame = json!({
        "type": "presentationSnapshot",
        "protocolVersion": crate::protocol::GXSERVER_PROTOCOL_VERSION,
        "serverId": "server",
        "revision": 1,
        "snapshot": snapshot,
    });
    let mut core = Core::new();
    core.handle_raw_frame(MachineId::Local, &frame.to_string(), NOW_MS)
        .expect("the frame parses");
    core
}

fn row() -> SessionRow {
    SessionRow {
        sidebar_session_id: "P1:s1".to_string(),
        key: Some(SessionKey {
            machine: MachineId::Local,
            project_id: "P1".to_string(),
            session_id: "s1".to_string(),
        }),
        activity: "idle".to_string(),
        lifecycle_state: "running".to_string(),
        ..SessionRow::default()
    }
}

fn group(is_stale: bool) -> MenuGroup<'static> {
    MenuGroup {
        group_id: "P1",
        storage_id: "P1",
        title: "Garden",
        is_remote: false,
        remote_machine_name: None,
        is_stale,
        can_create_session_group: false,
        can_focus_mode: false,
        project: None,
        can_remove_project: false,
        git_remote_origin_url: None,
        server_id: None,
        agent_place: AgentChoicePlace::default(),
    }
}

/// The row's menu, as the sidebar and as the chat box fill it.
fn menus(core: &Core, row: &SessionRow, stale: bool) -> (Vec<MenuItem>, Vec<MenuItem>) {
    let group = group(stale);
    let settings = SidebarSettings::from_settings_json(&json!({}), Default::default());
    let catalog = TagCatalog::default();
    let input = SessionMenuInput {
        row,
        group: &group,
        settings: &settings,
        catalog: &catalog,
        below: &[],
        has_inactive_threads: false,
        has_other_computers: false,
        grok_accounts: false,
        now_ms: 0,
        group_moves: None,
        delete: delete_offer(core, row, &group),
    };
    let places = session_menu_places(&input);
    let places = places.into_iter().flat_map(|(_, items)| items).collect();
    (session_menu(&input), places)
}

fn delete_row(items: &[MenuItem]) -> Option<&MenuItem> {
    items
        .iter()
        .find(|item| item.label.as_deref() == Some("Delete"))
}

fn offers(core: &Core, row: &SessionRow) -> bool {
    let (sidebar, chat_box) = menus(core, row, false);
    assert_eq!(
        delete_row(&sidebar).is_some(),
        delete_row(&chat_box).is_some()
    );
    delete_row(&sidebar).is_some()
}

#[test]
fn delete_is_the_last_row_and_always_asks_first() {
    let core = core(true, vec![session("s1", json!({}))]);
    let (menu, _) = menus(&core, &row(), false);
    // Under Close, which this menu leaves out while the row itself has a button for it.
    let places = [LayoutNode::Row("close"), LayoutNode::Row("delete")];
    assert!(session_menu_layout(SessionMenuSpot::Sidebar).ends_with(&places));
    assert!(session_menu_layout(SessionMenuSpot::ChatBox).ends_with(&places));
    let [.., line, last] = menu.as_slice() else {
        panic!("a menu of one row");
    };
    assert!(line.separator);
    assert_eq!(last.label.as_deref(), Some("Delete"));
    let delete = delete_row(&menu).unwrap().to_json();
    assert_eq!(delete["confirm"], true);
    assert_eq!(crate::confirm_in_place::question(&delete), "Are you sure?");
    assert_eq!(delete["command"]["message"]["type"], "deleteSession");
    for mode in [CloseConfirmMode::Never, CloseConfirmMode::Always] {
        assert!(crate::menu_row_asks_first(&delete["command"], mode));
    }
}

#[test]
fn the_question_says_what_else_happens() {
    let thread = session(
        "s2",
        json!({
            "coordinatorRole": "thread", "coordinatorSessionId": "s1",
            "coordinatorProjectId": "P1", "coordinatorThreadState": "sleeping",
        }),
    );
    let core = core(
        true,
        vec![
            session("s1", json!({ "coordinatorRole": "coordinator" })),
            thread,
        ],
    );
    let asks = |row: SessionRow| {
        let (menu, _) = menus(&core, &row, false);
        let delete = delete_row(&menu).unwrap().to_json();
        crate::confirm_in_place::question(&delete).to_string()
    };
    let working = |row: SessionRow| SessionRow {
        activity: "working".to_string(),
        ..row
    };
    let leads = SessionRow {
        is_coordinator: true,
        ..row()
    };
    assert_eq!(asks(working(row())), STOPS_WORK);
    assert_eq!(asks(leads.clone()), THREADS_STAY);
    assert_eq!(asks(working(leads)), STOPS_WORK_THREADS_STAY);
}

#[test]
fn a_computer_that_can_not_bring_a_chat_back_offers_no_delete() {
    let sessions = || vec![session("s1", json!({}))];
    assert!(offers(&core(true, sessions()), &row()));
    assert!(!offers(&core(false, sessions()), &row()));
    let away = SessionRow {
        is_out_of_reach: Some(true),
        ..row()
    };
    assert!(!offers(&core(true, sessions()), &away));
    let (menu, _) = menus(&core(true, sessions()), &row(), true);
    assert!(delete_row(&menu).is_none());
}

#[test]
fn a_chat_ghostex_goes_on_with_offers_no_delete() {
    let plain = core(true, vec![session("s1", json!({}))]);
    let kept: [fn(&mut SessionRow); 6] = [
        |row| row.is_chief = true,
        |row| row.is_main_coordinator = true,
        |row| row.is_autopilot_supervisor = true,
        |row| row.is_draft = true,
        |row| row.is_plain_terminal = true,
        |row| row.menu_facts.is_side_chat = true,
    ];
    for keep in kept {
        let mut row = row();
        keep(&mut row);
        assert!(!offers(&plain, &row));
    }
    let flow = core(true, vec![session("s1", json!({ "isFlowChat": true }))]);
    assert!(!offers(&flow, &row()));
}

#[test]
fn the_phone_menus_have_no_delete() {
    for spot in SessionMenuSpot::ALL {
        let has = session_menu_layout(spot).contains(&LayoutNode::Row("delete"));
        let desktop = matches!(spot, SessionMenuSpot::Sidebar | SessionMenuSpot::ChatBox);
        assert_eq!(has, desktop, "{}", spot.as_str());
    }
}
