//! Regression tests for sidebar icon Arc sharing, incremental local reuse,
//! `update_deferring_drops` off-thread drop contract, and `fold_cross_project_threads` caching.

use std::sync::Arc;

use ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION;
use ghostex_gx_core::{
    active_project_context_payload, ActiveGroup, ChangeSummary, Core, Event, FocusState, MachineId,
    ProjectKey, RetiredSidebarCache, SidebarInputs, SidebarSettings, SidebarViewModel,
};
use serde_json::{json, Value};

const NOW_MS: u64 = 1_766_800_000_000;
const ICON_A: &str = "data:image/png;base64,AAAA1111";
const ICON_B: &str = "data:image/png;base64,BBBB2222";
const DISCOVERED_ICON: &str = "data:image/png;base64,DDDD3333";

fn two_project_core_with_worktrees_and_threads() -> Core {
    let wt_meta = json!({
        "branch": "feat/wt-1",
        "name": "wt-1",
        "parentProjectId": "p1",
        "parentProjectName": "Project One",
        "parentProjectPath": "/dev/p1",
    });
    let snapshot = json!({
        "type": "presentationSnapshot",
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": "local",
        "revision": 1,
        "snapshot": {
            "revision": 1,
            "generatedAt": "2026-12-27T02:00:00.000Z",
            "iconsByRef": {
                "ref-1": DISCOVERED_ICON,
            },
            "projects": [
                {
                    "projectId": "p1",
                    "title": "Project One",
                    "path": "/dev/p1",
                    "pathState": "available",
                    "discoveredIconRef": "ref-1",
                    "groupIds": ["p1:active"],
                    "sortKey": "1:p1",
                    "createdAt": "2026-12-27T01:00:00.000Z",
                    "updatedAt": "2026-12-27T02:00:00.000Z",
                },
                {
                    "projectId": "p1-wt1",
                    "title": "WT 1",
                    "path": "/dev/p1-wt1",
                    "pathState": "available",
                    "discoveredIconRef": "ref-1",
                    "worktree": wt_meta,
                    "groupIds": ["p1-wt1:active"],
                    "sortKey": "2:p1-wt1",
                    "createdAt": "2026-12-27T01:00:00.000Z",
                    "updatedAt": "2026-12-27T02:00:00.000Z",
                },
                {
                    "projectId": "p2",
                    "title": "Project Two",
                    "path": "/dev/p2",
                    "pathState": "available",
                    "discoveredIconRef": "ref-1",
                    "groupIds": ["p2:active"],
                    "sortKey": "3:p2",
                    "createdAt": "2026-12-27T01:00:00.000Z",
                    "updatedAt": "2026-12-27T02:00:00.000Z",
                },
            ],
            "groups": [
                { "projectId": "p1", "groupId": "p1:active", "sessionIds": ["coord-1"] },
                { "projectId": "p1-wt1", "groupId": "p1-wt1:active", "sessionIds": ["wt-s1"] },
                { "projectId": "p2", "groupId": "p2:active", "sessionIds": ["thread-1", "plain-2"] },
            ],
            "sessions": [
                {
                    "sessionId": "coord-1",
                    "projectId": "p1",
                    "groupId": "p1:active",
                    "kind": "agent",
                    "surface": "workspace",
                    "title": "Coordinator",
                    "activity": "idle",
                    "lifecycleState": "running",
                    "coordinatorRole": "coordinator",
                    "sortKey": "1:coord-1",
                    "visibleInSidebarByDefault": true,
                    "createdAt": "2026-12-27T01:00:00.000Z",
                    "updatedAt": "2026-12-27T02:00:00.000Z",
                },
                {
                    "sessionId": "wt-s1",
                    "projectId": "p1-wt1",
                    "groupId": "p1-wt1:active",
                    "kind": "agent",
                    "surface": "workspace",
                    "title": "Worktree Session",
                    "activity": "idle",
                    "lifecycleState": "running",
                    "sortKey": "1:wt-s1",
                    "visibleInSidebarByDefault": true,
                    "createdAt": "2026-12-27T01:00:00.000Z",
                    "updatedAt": "2026-12-27T02:00:00.000Z",
                },
                {
                    "sessionId": "thread-1",
                    "projectId": "p2",
                    "groupId": "p2:active",
                    "kind": "agent",
                    "surface": "workspace",
                    "title": "Cross Project Thread",
                    "activity": "working",
                    "lifecycleState": "running",
                    "coordinatorProjectId": "p1",
                    "coordinatorSessionId": "coord-1",
                    "startedByCoordinator": true,
                    "threadState": "working",
                    "sortKey": "1:thread-1",
                    "visibleInSidebarByDefault": true,
                    "createdAt": "2026-12-27T01:00:00.000Z",
                    "updatedAt": "2026-12-27T02:00:00.000Z",
                },
                {
                    "sessionId": "plain-2",
                    "projectId": "p2",
                    "groupId": "p2:active",
                    "kind": "agent",
                    "surface": "workspace",
                    "title": "Plain P2 Session",
                    "activity": "idle",
                    "lifecycleState": "running",
                    "sortKey": "2:plain-2",
                    "visibleInSidebarByDefault": true,
                    "createdAt": "2026-12-27T01:00:00.000Z",
                    "updatedAt": "2026-12-27T02:00:00.000Z",
                },
            ],
        }
    });
    let mut core = Core::new();
    core.handle_raw_frame(MachineId::Local, &snapshot.to_string(), NOW_MS)
        .expect("snapshot parses");
    core.handle(
        Event::DomainProjectsRead {
            machine: MachineId::Local,
            projects: vec![
                json!({
                    "projectId": "p1",
                    "name": "Project One",
                    "path": "/dev/p1",
                    "identityIcon": { "icon": { "kind": "image", "dataUrl": ICON_A } },
                }),
                json!({
                    "projectId": "p1-wt1",
                    "name": "WT 1",
                    "path": "/dev/p1-wt1",
                    "worktree": wt_meta,
                }),
                json!({
                    "projectId": "p2",
                    "name": "Project Two",
                    "path": "/dev/p2",
                }),
            ],
        },
        NOW_MS,
    );
    core
}

#[test]
fn parent_and_worktree_share_icon_arc_and_update_on_icon_change() {
    let mut core = two_project_core_with_worktrees_and_threads();
    let mut inputs = SidebarInputs::default();
    inputs.settings = SidebarSettings {
        worktree_sessions_in_project: true,
        ..SidebarSettings::default()
    };

    let mut model = SidebarViewModel::new();
    model.update(&core, &inputs, &ChangeSummary::default(), NOW_MS);

    let p1_gid = ProjectKey::local("p1").to_sidebar_group_id();
    let p2_gid = ProjectKey::local("p2").to_sidebar_group_id();
    let p1 = model.view().group(&p1_gid).expect("p1 group");
    let p2 = model.view().group(&p2_gid).expect("p2 group");
    let p1_ctx = p1.core.project_context.as_ref().expect("p1 ctx");
    let p2_ctx = p2.core.project_context.as_ref().expect("p2 ctx");
    let folded_ctx = &p1.core.folded_worktrees[0].project_context;

    // Parent and folded worktree share the exact same Arc<str> allocation for custom icon.
    let p1_icon = p1_ctx.icon_data_url.as_ref().expect("p1 icon");
    let wt_icon = folded_ctx.icon_data_url.as_ref().expect("wt icon");
    assert_eq!(p1_icon.as_ref(), ICON_A);
    assert!(Arc::ptr_eq(p1_icon, wt_icon));

    // All three share the exact same Arc<str> allocation for discoveredIconRef.
    let p1_disc = p1_ctx.discovered_icon_data_url.as_ref().expect("p1 disc");
    let wt_disc = folded_ctx
        .discovered_icon_data_url
        .as_ref()
        .expect("wt disc");
    let p2_disc = p2_ctx.discovered_icon_data_url.as_ref().expect("p2 disc");
    assert_eq!(p1_disc.as_ref(), DISCOVERED_ICON);
    assert!(Arc::ptr_eq(p1_disc, wt_disc));
    assert!(Arc::ptr_eq(p1_disc, p2_disc));

    // Updating p1's custom icon updates both p1 and its worktree and keeps p2 untouched.
    let p2_core_before = Arc::clone(&p2.core);
    let wt_meta = json!({
        "branch": "feat/wt-1",
        "name": "wt-1",
        "parentProjectId": "p1",
        "parentProjectName": "Project One",
        "parentProjectPath": "/dev/p1",
    });
    let out = core.handle(
        Event::DomainProjectsRead {
            machine: MachineId::Local,
            projects: vec![
                json!({
                    "projectId": "p1",
                    "name": "Project One",
                    "path": "/dev/p1",
                    "identityIcon": { "icon": { "kind": "image", "dataUrl": ICON_B } },
                }),
                json!({
                    "projectId": "p1-wt1",
                    "name": "WT 1",
                    "path": "/dev/p1-wt1",
                    "worktree": wt_meta,
                }),
                json!({
                    "projectId": "p2",
                    "name": "Project Two",
                    "path": "/dev/p2",
                }),
            ],
        },
        NOW_MS + 1,
    );
    let (changed, retired) = model.update_deferring_drops(&core, &inputs, &out.changes, NOW_MS + 1);
    assert!(changed);
    assert!(!retired.is_empty());
    // Only p1 was rebuilt; untouched p2 reused its exact GroupCore Arc!
    assert_eq!(model.last_work().groups_built, 1);
    assert!(Arc::ptr_eq(
        &p2_core_before,
        &model.view().group(&p2_gid).unwrap().core
    ));

    let p1_after = model.view().group(&p1_gid).unwrap();
    let p1_icon_after = p1_after
        .core
        .project_context
        .as_ref()
        .unwrap()
        .icon_data_url
        .as_ref()
        .unwrap();
    let wt_icon_after = p1_after.core.folded_worktrees[0]
        .project_context
        .icon_data_url
        .as_ref()
        .unwrap();
    assert_eq!(p1_icon_after.as_ref(), ICON_B);
    assert!(Arc::ptr_eq(p1_icon_after, wt_icon_after));

    // Incremental view matches from-scratch build identically.
    let fresh = SidebarViewModel::build_from_scratch(&core, &inputs, NOW_MS + 1);
    assert_eq!(model.view(), &fresh);

    // Confirm RetiredSidebarCache can be sent across threads and dropped off-thread.
    let handle = std::thread::spawn(move || {
        let _: RetiredSidebarCache = retired;
        drop(retired);
    });
    handle.join().expect("background drop thread panicked");
}

#[test]
fn cross_project_thread_reuses_marked_row_arc_and_updates_on_project_rename() {
    let mut core = two_project_core_with_worktrees_and_threads();
    let mut inputs = SidebarInputs::default();
    inputs.settings = SidebarSettings {
        worktree_sessions_in_project: true,
        ..SidebarSettings::default()
    };
    inputs
        .ui
        .collapse
        .expanded_coordinators
        .insert("combined-session:p1:coord-1".into());

    let mut model = SidebarViewModel::new();
    model.update(&core, &inputs, &ChangeSummary::default(), NOW_MS);

    let p1_gid = ProjectKey::local("p1").to_sidebar_group_id();
    let thread_row_before = model
        .view()
        .group(&p1_gid)
        .unwrap()
        .core
        .sessions
        .iter()
        .find(|s| s.row.sidebar_session_id == "combined-session:p2:thread-1")
        .expect("thread folded under p1 coordinator")
        .row
        .clone();
    assert_eq!(
        thread_row_before.thread_project.as_deref(),
        Some("Project Two")
    );

    // An unrelated session delta on p2 must NOT re-clone the moved thread's SessionRow.
    let mut unrelated = ChangeSummary::default();
    unrelated
        .sessions_changed
        .push(ghostex_gx_core::SessionKey {
            machine: MachineId::Local,
            project_id: "p2".into(),
            session_id: "plain-2".into(),
        });
    let (_, retired) = model.update_deferring_drops(&core, &inputs, &unrelated, NOW_MS + 1);
    assert!(!retired.is_empty());
    let thread_row_after = model
        .view()
        .group(&p1_gid)
        .unwrap()
        .core
        .sessions
        .iter()
        .find(|s| s.row.sidebar_session_id == "combined-session:p2:thread-1")
        .unwrap()
        .row
        .clone();
    assert!(Arc::ptr_eq(&thread_row_before, &thread_row_after));

    // Renaming p2 updates the moved thread's `thread_project` label and matches scratch.
    let out = core.handle(
        Event::Intent(ghostex_gx_core::Intent::RenameProject {
            project: ProjectKey::local("p2"),
            title: "Project Two Renamed".into(),
        }),
        NOW_MS + 2,
    );
    model.update(&core, &inputs, &out.changes, NOW_MS + 2);
    let thread_row_renamed = model
        .view()
        .group(&p1_gid)
        .unwrap()
        .core
        .sessions
        .iter()
        .find(|s| s.row.sidebar_session_id == "combined-session:p2:thread-1")
        .unwrap()
        .row
        .clone();
    assert_eq!(
        thread_row_renamed.thread_project.as_deref(),
        Some("Project Two Renamed")
    );
    let fresh = SidebarViewModel::build_from_scratch(&core, &inputs, NOW_MS + 2);
    assert_eq!(model.view(), &fresh);
}

#[test]
fn active_project_context_resolves_parent_icon_for_worktree() {
    let core = two_project_core_with_worktrees_and_threads();
    let mut focus = FocusState::default();
    focus.active_project = Some(ProjectKey::local("p1-wt1"));
    focus.active_group = Some(ActiveGroup::Project(ProjectKey::local("p1-wt1")));
    let payload: Value = active_project_context_payload(core.presentation(), &focus, false);
    assert_eq!(
        payload["activeProject"]["projectIconDataUrl"].as_str(),
        Some(ICON_A)
    );
    assert_eq!(
        payload["activeProject"]["selectionOwnerProjectId"].as_str(),
        Some("p1")
    );
}
