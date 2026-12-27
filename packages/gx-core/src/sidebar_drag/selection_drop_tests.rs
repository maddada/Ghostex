//! Several selected rows dropped at once (CDXC:Sidebar 2026-12-27 in selection_drop.rs).

use serde_json::{json, Value};

use super::{plan_selection_drop, SelectionDrop, SelectionStay};
use crate::change::ChangeSummary;
use crate::core::{Core, Event, Intent};
use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::sidebar_actions::session_press;
use crate::sidebar_view::{SidebarInputs, SidebarViewModel};

fn session(id: &str, pinned: Option<i64>, extra: Value) -> Value {
    let mut session = json!({
        "sessionId": id,
        "projectId": "web",
        "groupId": "web:active",
        "kind": "agent",
        "surface": "workspace",
        "zmxName": format!("S90-web-{id}"),
        "title": id,
        "activity": "idle",
        "lifecycleState": "running",
        "agentId": "claude",
        "agentSessionId": format!("conversation-{id}"),
        "sortKey": format!("1:{id}"),
        "sidebarOrder": pinned.unwrap_or(0),
        "isPinned": pinned.is_some(),
        "visibleInSidebarByDefault": true,
        "createdAt": "2026-10-27T01:00:00.000Z",
        "updatedAt": "2026-10-27T01:00:00.000Z",
    });
    let fields = extra.as_object().unwrap().clone();
    session.as_object_mut().unwrap().extend(fields);
    session
}

/// `a` to `d` are pinned; `x`, `y` and `z` are not; `t` is `y`'s thread.
fn sessions() -> Vec<Value> {
    let thread = json!({ "coordinatorProjectId": "web", "coordinatorSessionId": "y" });
    vec![
        session("a", Some(1000), json!({})),
        session("b", Some(2000), json!({})),
        session("c", Some(3000), json!({})),
        session("d", Some(4000), json!({})),
        session("x", None, json!({})),
        session("y", None, json!({})),
        session("z", None, json!({})),
        session("t", None, thread),
    ]
}

fn frame(machine: &MachineId, revision: i64, sessions: Vec<Value>) -> (MachineId, String) {
    let snapshot = json!({
        "type": "presentationSnapshot",
        "protocolVersion": crate::protocol::GXSERVER_PROTOCOL_VERSION,
        "serverId": "server",
        "revision": revision,
        "snapshot": {
            "revision": revision,
            "generatedAt": "2026-10-27T01:00:00.000Z",
            "projects": [{
                "projectId": "web",
                "title": "web",
                "path": "/Users/me/web",
                "pathState": "available",
                "groupIds": [],
                "sortKey": "1:web",
                "createdAt": "2026-10-27T01:00:00.000Z",
                "updatedAt": "2026-10-27T01:00:00.000Z",
            }],
            "groups": [],
            "sessions": sessions,
        }
    });
    (machine.clone(), snapshot.to_string())
}

fn seeded(machine: &MachineId) -> Core {
    let mut core = Core::new();
    let (machine, frame) = frame(machine, 1, sessions());
    core.handle_raw_frame(machine, &frame, 0).expect("a frame");
    core
}

fn model(core: &Core) -> SidebarViewModel {
    let mut model = SidebarViewModel::new();
    let inputs = SidebarInputs::default();
    model.update(core, &inputs, &ChangeSummary::default(), 0);
    model
}

fn key(machine: &MachineId, session: &str) -> SessionKey {
    SessionKey {
        machine: machine.clone(),
        project_id: "web".into(),
        session_id: session.into(),
    }
}

fn id(session: &str) -> String {
    key(&MachineId::Local, session).to_sidebar_session_id()
}

fn group() -> String {
    ProjectKey::local("web".to_string()).to_sidebar_group_id()
}

/// Each row's own drop among the pinned rows, as the renderer asks for it.
fn into_pinned(rows: &[&str], pinned: &[&str], target: &str, position: &str) -> Vec<Value> {
    let command = |row: &&str| {
        let mut command = json!({
            "type": "moveSession",
            "sessionId": id(row),
            "groupId": group(),
            "targetSessionId": id(target),
            "position": position,
        });
        if !pinned.contains(row) {
            command["type"] = json!("moveSessionToSection");
            command["from"] = json!("sessions");
            command["section"] = json!("pinned");
        }
        command
    };
    rows.iter().map(command).collect()
}

fn plan(core: &Core, commands: &[Value]) -> Option<SelectionDrop> {
    let inputs = SidebarInputs::default();
    plan_selection_drop(core, &inputs, &model(core), commands, 0)
}

/// The pinned rows in the order the messages leave them in.
fn order_after(drop: &SelectionDrop) -> Vec<String> {
    let old = [("a", 1000), ("b", 2000), ("c", 3000), ("d", 4000)];
    let mut rows: Vec<(String, i64)> = old.iter().map(|(row, at)| (id(row), *at)).collect();
    for message in &drop.messages {
        let row = message["sessionId"].as_str().unwrap().to_string();
        rows.retain(|(known, _)| *known != row);
        if message["pinned"] == true {
            rows.push((row, message["sidebarOrder"].as_i64().unwrap()));
        }
    }
    rows.sort_by_key(|(_, at)| *at);
    rows.into_iter().map(|(row, _)| row).collect()
}

fn ids(rows: &[&str]) -> Vec<String> {
    rows.iter().map(|row| id(row)).collect()
}

#[test]
fn pinned_rows_apart_from_each_other_land_together_in_their_order() {
    let core = seeded(&MachineId::Local);
    let commands = into_pinned(&["a", "c"], &["a", "c"], "d", "after");
    let drop = plan(&core, &commands).expect("a drop");
    assert_eq!(order_after(&drop), ids(&["b", "d", "a", "c"]));
    let landing = drop.landing.expect("a line");
    assert_eq!(landing.after_session_id, Some(id("d")));
    assert_eq!(landing.before_session_id, None);
    assert_eq!(drop.says.as_deref(), Some("Moved 2 chats"));
}

#[test]
fn a_row_already_beside_the_place_keeps_its_turn() {
    let core = seeded(&MachineId::Local);
    let commands = into_pinned(&["a", "b", "x", "z"], &["a", "b"], "b", "after");
    let drop = plan(&core, &commands).expect("a drop");
    assert_eq!(order_after(&drop), ids(&["a", "b", "x", "z", "c", "d"]));
    assert_eq!(
        drop.landing.expect("a line").before_session_id,
        Some(id("c"))
    );
}

#[test]
fn a_coordinators_thread_stays_and_is_named() {
    let core = seeded(&MachineId::Local);
    let commands = into_pinned(&["x", "t"], &[], "a", "before");
    let drop = plan(&core, &commands).expect("a drop");
    assert_eq!(order_after(&drop), ids(&["x", "a", "b", "c", "d"]));
    assert_eq!(
        drop.stays,
        vec![("∗ t".to_string(), SelectionStay::Coordinator)]
    );
    // With its coordinator it simply goes along.
    let commands = into_pinned(&["y", "t"], &[], "a", "before");
    assert_eq!(plan(&core, &commands).expect("a drop").stays, vec![]);
}

/// Seen in the app: "Moved 2 chats" when only one did, since a pinned coordinator's threads are
/// listed in Pinned with it.
#[test]
fn a_thread_of_a_pinned_coordinator_stays_too() {
    let mut rows = sessions();
    let coordinator = json!({ "coordinatorRole": "coordinator" });
    rows[1] = session("b", Some(2000), coordinator);
    // A working thread is listed, an idle one may be folded away.
    let thread = json!({
        "coordinatorProjectId": "web",
        "coordinatorSessionId": "b",
        "activity": "working",
        "coordinatorThreadState": "working",
    });
    rows[7] = session("t", None, thread);
    let mut core = Core::new();
    let (machine, frame) = frame(&MachineId::Local, 1, rows);
    core.handle_raw_frame(machine, &frame, 0).expect("a frame");
    let commands = into_pinned(&["a", "t"], &["a", "t"], "d", "after");
    let mut inputs = SidebarInputs::default();
    inputs.ui.collapse.expanded_coordinators.insert(id("b"));
    let mut model = SidebarViewModel::new();
    model.update(&core, &inputs, &ChangeSummary::default(), 0);
    let drop = plan_selection_drop(&core, &inputs, &model, &commands, 0).expect("a drop");
    assert_eq!(drop.moved, ids(&["a"]));
    assert_eq!(order_after(&drop), ids(&["b", "c", "d", "a"]));
    assert_eq!(drop.stays.len(), 1);
}

#[test]
fn out_of_pinned_is_one_notice_and_one_undo() {
    let core = seeded(&MachineId::Local);
    let unpin = |row: &&str| json!({"type": "moveSessionToSection", "sessionId": id(row), "groupId": group(), "from": "pinned", "section": "sessions"});
    let commands: Vec<Value> = ["a", "b", "c"].iter().map(unpin).collect();
    let drop = plan(&core, &commands).expect("a drop");
    assert_eq!(drop.messages.len(), 3);
    assert_eq!(order_after(&drop), ids(&["d"]));
    assert_eq!(drop.says.as_deref(), Some("Unpinned 3 chats"));
    let back: Vec<&Value> = drop.undo.iter().flat_map(|step| &step.reverse).collect();
    assert_eq!(back.len(), 3);
    assert_eq!(back[1]["sidebarOrder"], json!(2000));
}

/// The rows' places stay as dropped while their computer answers one call after the other.
#[test]
fn a_list_read_between_two_answers_moves_no_row_back() {
    let machine = MachineId::Remote("far".into());
    let mut core = seeded(&machine);
    for (row, order) in [("a", 4000), ("d", 1000)] {
        let row = key(&machine, row).to_sidebar_session_id();
        let message = json!({"type": "setSessionPinned", "sessionId": row, "pinned": true, "sidebarOrder": order});
        let press = session_press(&message, 0).expect("shown at once");
        let intent = Intent::PatchSession {
            session: press.session,
            patch: press.patch,
        };
        core.handle(Event::Intent(intent), 0);
    }
    let shown = |core: &Core, row: &str| {
        let session = core.presentation().session(&key(&machine, row));
        session.and_then(|session| session.sidebar_order)
    };
    let mut rows = sessions();
    rows[0]["sidebarOrder"] = json!(4000);
    let (from, first) = frame(&machine, 2, rows.clone());
    core.handle_raw_frame(from, &first, 0).expect("a frame");
    assert_eq!(shown(&core, "a"), Some(4000.0));
    assert_eq!(shown(&core, "d"), Some(1000.0));
    // What someone else does after that shows.
    rows[3]["sidebarOrder"] = json!(7000);
    let (from, second) = frame(&machine, 3, rows);
    core.handle_raw_frame(from, &second, 0).expect("a frame");
    assert_eq!(shown(&core, "d"), Some(7000.0));
}
