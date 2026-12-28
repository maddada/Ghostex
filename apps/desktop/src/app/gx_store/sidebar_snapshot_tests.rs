use super::*;
use ghostex_gx_core::protocol::{GXSERVER_PROTOCOL_VERSION, PresentationSnapshot};
use ghostex_gx_core::{
    AgentChoiceScope, ChangeSummary, Core, LauncherAgent, MACHINE_STATE_CONNECTED, MachineId,
    MachineTabInput, ProjectKey, SidebarHostInputs, SidebarInputs, SidebarViewModel,
};

const T0: u64 = 1_766_800_000_000;

fn make_snapshot_json(
    rev: u64,
    p1_activity: &str,
    p1_pinned: bool,
    p1_sleeping: bool,
    p1_tag: Option<&str>,
    p1_snoozed_until: Option<&str>,
    p2_muted: bool,
) -> Value {
    let s1_life = if p1_sleeping { "sleeping" } else { "running" };
    json!({
        "revision": rev,
        "generatedAt": "2026-12-27T02:00:00.000Z",
        "projects": [
            {
                "projectId": "p1", "title": "Alpha", "path": "/s/p1",
                "pathState": "available", "groupIds": ["p1:active"], "sortKey": "a",
                "gitRemoteOriginUrl": "https://github.com/org/alpha.git",
                "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
            },
            {
                "projectId": "p2", "title": "Beta", "path": "/s/p2",
                "pathState": "available", "groupIds": ["p2:active"], "sortKey": "b",
                "muted": p2_muted,
                "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
            },
        ],
        "groups": [
            { "projectId": "p1", "groupId": "p1:active", "sessionIds": ["s1"] },
            { "projectId": "p2", "groupId": "p2:active", "sessionIds": ["s2"] },
        ],
        "sessions": [
            {
                "sessionId": "s1", "projectId": "p1", "groupId": "p1:active",
                "kind": "agent", "surface": "workspace", "title": "S1",
                "activity": p1_activity, "lifecycleState": s1_life,
                "isPinned": p1_pinned, "sessionTag": p1_tag,
                "snoozedUntil": p1_snoozed_until, "sortKey": "s1",
                "visibleInSidebarByDefault": true,
                "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
                "lastInteractionAt": "2026-12-27T02:00:00.000Z",
            },
            {
                "sessionId": "s2", "projectId": "p2", "groupId": "p2:active",
                "kind": "agent", "surface": "workspace", "title": "S2",
                "activity": "idle", "lifecycleState": "running", "sortKey": "s2",
                "visibleInSidebarByDefault": true,
                "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
                "lastInteractionAt": "2026-12-27T02:00:00.000Z",
            },
        ],
    })
}

fn remote_snapshot_frame(rev: u64, mutes: bool) -> String {
    json!({
        "type": "presentationSnapshot",
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": "Srem1",
        "revision": rev,
        "capabilities": { "mutes": mutes },
        "snapshot": {
            "revision": rev,
            "generatedAt": "2026-12-27T02:00:00.000Z",
            "projects": [{
                "projectId": "rp1", "title": "Remote Gamma", "path": "/r/rp1",
                "pathState": "available", "groupIds": ["rp1:active"], "sortKey": "r",
                "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
            }],
            "groups": [{ "projectId": "rp1", "groupId": "rp1:active", "sessionIds": ["rs1"] }],
            "sessions": [{
                "sessionId": "rs1", "projectId": "rp1", "groupId": "rp1:active",
                "kind": "agent", "surface": "workspace", "title": "RS1",
                "activity": "idle", "lifecycleState": "running", "sortKey": "rs1",
                "visibleInSidebarByDefault": true,
                "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
                "lastInteractionAt": "2026-12-27T02:00:00.000Z",
            }],
        },
    })
    .to_string()
}

fn row_fingerprint(row: &NativeSidebarSession) -> Value {
    json!({
        "id": row.session_id,
        "title": row.display_title,
        "activity": row.activity,
        "pinned": row.is_pinned,
        "lifecycle": row.lifecycle_state,
        "focused": row.is_focused,
        "visible": row.is_visible,
        "details": row.details,
    })
}

fn assert_parity(
    step: &str,
    core: &Core,
    model: &mut SidebarViewModel,
    inputs: &SidebarInputs,
    host: &MenuHost,
    changes: &ChangeSummary,
    now_ms: u64,
    cache: &mut SnapshotCache,
) -> InstallPhases {
    model.update(core, inputs, changes, now_ms);
    let view = model.view();
    let menus = SidebarMenus::new(core, view, inputs, host, now_ms);
    let hud = Arc::new(Value::Null);
    let input = SnapshotInput {
        menus: &menus,
        hud: &hud,
        rename_request: None,
        reveal_request: None,
        search_shortcut: None,
        commands_shortcut: None,
        settings: &inputs.settings,
        hidden_items: &inputs.ui.hidden_items,
        host,
        collapsed_groups: &inputs.ui.collapse.collapsed_groups,
        show_hidden: inputs.ui.show_hidden,
        selected_tag_filters: &inputs.ui.selected_tag_filters,
        now_ms,
    };
    let (cached_snap, _) = snapshot_from_view(view, &input, cache);
    let phases = cache.phases;
    let mut fresh_cache = SnapshotCache::default();
    let (fresh_snap, _) = snapshot_from_view(view, &input, &mut fresh_cache);

    assert_eq!(
        cached_snap.more_menu, fresh_snap.more_menu,
        "{step}: more_menu"
    );
    assert_eq!(
        cached_snap.groups.len(),
        fresh_snap.groups.len(),
        "{step}: group len"
    );
    for (idx, (cg, fg)) in cached_snap
        .groups
        .iter()
        .zip(&fresh_snap.groups)
        .enumerate()
    {
        assert_eq!(cg.group_id, fg.group_id, "{step}: group_id[{idx}]");
        assert_eq!(cg.menu, fg.menu, "{step}: group menu {}", cg.group_id);
        assert_eq!(
            cg.header_actions, fg.header_actions,
            "{step}: header_actions {}",
            cg.group_id
        );
        // Verify single-build header_actions matches SidebarMenus::header_actions directly.
        let direct_header: Vec<Value> = menus
            .header_actions(&view.groups[idx])
            .iter()
            .map(ghostex_gx_core::MenuItem::to_json)
            .collect();
        assert_eq!(
            *cg.header_actions, direct_header,
            "{step}: direct header_actions {}",
            cg.group_id
        );
        let c_sec: Vec<_> = cg.sections.iter().map(|s| (&s.id, &s.menu)).collect();
        let f_sec: Vec<_> = fg.sections.iter().map(|s| (&s.id, &s.menu)).collect();
        assert_eq!(c_sec, f_sec, "{step}: section menus {}", cg.group_id);
        let c_rows: Vec<Value> = cg.sessions.iter().map(|s| row_fingerprint(s)).collect();
        let f_rows: Vec<Value> = fg.sessions.iter().map(|s| row_fingerprint(s)).collect();
        assert_eq!(c_rows, f_rows, "{step}: rows {}", cg.group_id);
    }
    let c_cols: Vec<_> = cached_snap
        .collections
        .iter()
        .map(|c| (&c.collection_id, &c.menu))
        .collect();
    let f_cols: Vec<_> = fresh_snap
        .collections
        .iter()
        .map(|c| (&c.collection_id, &c.menu))
        .collect();
    assert_eq!(c_cols, f_cols, "{step}: collections");
    phases
}

#[test]
fn cached_snapshot_matches_uncached_after_every_change_kind() {
    let mut core = Core::new();
    let mut model = SidebarViewModel::new();
    let mut cache = SnapshotCache::default();
    let remote = MachineId::Remote("rem1".into());

    // Seed local lastSeen + collection.
    let snap0 = make_snapshot_json(
        1,
        "idle",
        false,
        false,
        None,
        Some("2026-12-27T02:10:00.000Z"),
        false,
    );
    let parsed: PresentationSnapshot = serde_json::from_value(snap0).unwrap();
    let ch = core
        .seed_last_seen_presentation(&MachineId::Local, parsed)
        .changes;
    let tab = |id: &str, state: &str| MachineTabInput {
        machine_id: id.into(),
        label: id.into(),
        short_name: id.into(),
        picked_short_name: None,
        state: state.into(),
        message: None,
        fed: true,
        this_computer: false,
    };
    let mut inputs = SidebarInputs::default();
    inputs.settings.separate_by_machine = false;
    inputs.settings.session_tags_enabled = true;
    inputs.host = SidebarHostInputs {
        merge_machines: true,
        machines: vec![
            tab(LOCAL_MACHINE_ID, MACHINE_STATE_CONNECTED),
            tab("rem1", MACHINE_STATE_CONNECTED),
        ],
        stored_project_collections: Some(json!({
            "collections": [{ "id": "col1", "name": "Group 1", "color": "#4f5663", "projectIds": ["p1"] }],
            "order": ["col1"],
        })),
        ..SidebarHostInputs::default()
    };
    let mut host = MenuHost {
        agents: vec![LauncherAgent {
            agent_id: "claude".into(),
            name: "Claude".into(),
            ..LauncherAgent::default()
        }],
        default_agent_id: Some("claude".into()),
        ..MenuHost::default()
    };
    assert_parity(
        "initial", &core, &mut model, &inputs, &host, &ch, T0, &mut cache,
    );

    // 1. Local connects (lastSeen -> live, serverId arrives): row and group cache keys stay intact.
    let live1 = json!({
        "type": "presentationSnapshot",
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": "Sloc1",
        "revision": 2,
        "snapshot": make_snapshot_json(2, "idle", false, false, None, Some("2026-12-27T02:10:00.000Z"), false),
    })
    .to_string();
    let ch = core
        .handle_raw_frame(MachineId::Local, &live1, T0)
        .unwrap()
        .changes;
    let p = assert_parity(
        "connect-live",
        &core,
        &mut model,
        &inputs,
        &host,
        &ch,
        T0,
        &mut cache,
    );
    assert!(
        p.key_reused,
        "local connect / serverId arrival must keep row and group cache keys intact"
    );

    // 2. Remote machine connects with its own serverId: all local rows and group menus stay cached.
    let ch = core
        .handle_raw_frame(remote.clone(), &remote_snapshot_frame(1, false), T0)
        .unwrap()
        .changes;
    let p = assert_parity(
        "remote-connect",
        &core,
        &mut model,
        &inputs,
        &host,
        &ch,
        T0,
        &mut cache,
    );
    assert!(p.key_reused, "remote serverId must not evict cache keys");
    assert!(
        p.rows_reused >= 2 && p.groups_reused >= 2,
        "local rows and group menus must stay cached when a remote machine connects (got rows_reused={}, groups_reused={})",
        p.rows_reused,
        p.groups_reused,
    );

    // 3. Remote launcher HUD arrives: 0 rows rebuilt, local groups reused.
    host.remote_launchers.insert(
        "rem1".into(),
        MachineLauncher {
            agents: vec![LauncherAgent {
                agent_id: "codex".into(),
                name: "Codex".into(),
                ..LauncherAgent::default()
            }],
            default_agent_id: Some("codex".into()),
        },
    );
    let p = assert_parity(
        "remote-hud",
        &core,
        &mut model,
        &inputs,
        &host,
        &ChangeSummary::default(),
        T0,
        &mut cache,
    );
    assert_eq!(p.rows_built, 0);
    assert!(
        p.groups_reused >= 2,
        "local groups must stay cached when remote HUD arrives"
    );

    // 4. Live delta idle -> working on s1: untouched p2 + rem1 groups and rows stay cached.
    let work_delta = json!({
        "type": "presentationDelta",
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": "Sloc1",
        "revision": 3,
        "delta": {
            "type": "sessionPresentationChanged",
            "session": {
                "sessionId": "s1", "projectId": "p1", "groupId": "p1:active",
                "kind": "agent", "surface": "workspace", "title": "S1",
                "activity": "working", "lifecycleState": "running",
                "isPinned": false, "sessionTag": null,
                "snoozedUntil": "2026-12-27T02:10:00.000Z", "sortKey": "s1",
                "visibleInSidebarByDefault": true,
                "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
                "lastInteractionAt": "2026-12-27T02:00:00.000Z",
            },
        },
    })
    .to_string();
    let ch = core
        .handle_raw_frame(MachineId::Local, &work_delta, T0)
        .unwrap()
        .changes;
    let p = assert_parity(
        "idle-to-working",
        &core,
        &mut model,
        &inputs,
        &host,
        &ch,
        T0,
        &mut cache,
    );
    assert!(
        p.groups_reused >= 2 && p.rows_reused >= 2,
        "untouched groups and rows must stay cached on single-session delta (got groups_reused={}, rows_reused={})",
        p.groups_reused,
        p.rows_reused,
    );

    // 4. Pin, tag, mute, sleep, and remote capabilities.mutes toggle.
    let mutated = json!({
        "type": "presentationSnapshot",
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": "Sloc1",
        "revision": 4,
        "snapshot": make_snapshot_json(4, "idle", true, true, Some("custom-1"), Some("2026-12-27T02:10:00.000Z"), true),
    })
    .to_string();
    let mut ch = core
        .handle_raw_frame(MachineId::Local, &mutated, T0)
        .unwrap()
        .changes;
    ch.merge(
        core.handle_raw_frame(remote, &remote_snapshot_frame(2, true), T0)
            .unwrap()
            .changes,
    );
    assert_parity(
        "pin-tag-mute-sleep-cap",
        &core,
        &mut model,
        &inputs,
        &host,
        &ch,
        T0,
        &mut cache,
    );

    // 5. Snooze expiry (now_ms advances past snoozedUntil).
    let after_snooze = T0 + 20 * 60 * 1000;
    assert_parity(
        "snooze-expiry",
        &core,
        &mut model,
        &inputs,
        &host,
        &ChangeSummary::default(),
        after_snooze,
        &mut cache,
    );

    // 6. Hide group + collection (with show_hidden so both stay drawn with Unhide), toggle
    // clone_on connectivity, Space agent scope, and settings.
    inputs.ui.show_hidden = true;
    inputs.ui.hidden_items.group_ids.push(
        ProjectKey {
            machine: MachineId::Local,
            project_id: "p2".into(),
        }
        .to_sidebar_group_id(),
    );
    inputs
        .ui
        .hidden_items
        .collection_keys
        .push("local:col1".into());
    inputs.host.machines[1].state = "disconnected".into();
    host.agent_choices.scope = AgentChoiceScope::Space;
    assert_parity(
        "hide-clone-scope",
        &core,
        &mut model,
        &inputs,
        &host,
        &ChangeSummary::default(),
        after_snooze,
        &mut cache,
    );

    inputs.settings.session_tags_enabled = false;
    inputs.settings.hide_keep_awake_titlebar_control = true;
    inputs.settings.separate_by_machine = true;
    assert_parity(
        "settings",
        &core,
        &mut model,
        &inputs,
        &host,
        &ChangeSummary::default(),
        after_snooze,
        &mut cache,
    );
}
