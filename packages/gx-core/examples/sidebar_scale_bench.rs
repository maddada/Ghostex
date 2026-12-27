//! Synthetic 600-project / 2,300-session sidebar benchmark (m7-arch scale).
//!
//! Run in release mode:
//!   cargo run --release --example sidebar_scale_bench

use std::collections::BTreeMap;
use std::time::Instant;

use ghostex_gx_core::indicators::{
    indicator_candidates, neutral_indicator_inputs, status_indicators_payload,
};
use ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION;
use ghostex_gx_core::{
    active_project_context_payload, ChangeSummary, Core, Event, MachineId, MachineTabInput,
    ProjectDiffStats, ProjectKey, SidebarHostInputs, SidebarInputs, SidebarSettings,
    SidebarUiState, SidebarViewModel, LOCAL_MACHINE_ID, MACHINE_STATE_CONNECTED,
};
use serde_json::{json, Value};

const NOW_MS: u64 = 1_766_800_000_000;

fn fake_icon_data_url(seed: usize, approx_bytes: usize) -> String {
    let prefix = format!("data:image/png;base64,ICON{seed:04}");
    let mut s = String::with_capacity(approx_bytes + prefix.len());
    s.push_str(&prefix);
    while s.len() < approx_bytes {
        s.push_str("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/");
    }
    s.truncate(approx_bytes);
    s
}

fn build_machine_fixture(
    server_id: &str,
    parent_count: usize,
    worktrees_per_parent: usize,
    sessions_per_parent: usize,
    sessions_per_worktree: usize,
    cross_project_threads: usize,
    icon_bytes: usize,
) -> (String, Vec<Value>) {
    let mut icons_by_ref = serde_json::Map::new();
    let mut projects = Vec::new();
    let mut groups = Vec::new();
    let mut sessions = Vec::new();
    let mut domain_projects = Vec::new();
    let mut cross_threads_made = 0usize;

    for p in 0..parent_count {
        let project_id = format!("{server_id}-parent-{p:03}");
        let path = format!("/home/madda/dev/{project_id}");
        let icon_ref = format!("ref-{server_id}-{p:03}");
        icons_by_ref.insert(
            icon_ref.clone(),
            Value::String(fake_icon_data_url(p, icon_bytes)),
        );
        let custom_icon = fake_icon_data_url(1000 + p, icon_bytes);
        let default_group = format!("{project_id}:active");
        let mut session_ids = Vec::new();

        for s in 0..sessions_per_parent {
            let sid = format!("{project_id}-s{s:03}");
            session_ids.push(sid.clone());
            let is_coord = s == 0;
            sessions.push(json!({
                "sessionId": sid,
                "projectId": project_id,
                "groupId": default_group,
                "kind": "agent",
                "surface": "workspace",
                "title": if is_coord { format!("Coordinator {p}") } else { format!("Session {p}-{s}") },
                "activity": if s % 7 == 0 { "working" } else if s % 11 == 0 { "attention" } else { "idle" },
                "lifecycleState": "running",
                "isPinned": s == 0,
                "coordinatorRole": if is_coord { Value::String("coordinator".into()) } else { Value::Null },
                "sortKey": format!("1:{sid}"),
                "visibleInSidebarByDefault": true,
                "createdAt": "2026-12-27T01:00:00.000Z",
                "updatedAt": "2026-12-27T02:00:00.000Z",
                "lastInteractionAt": "2026-12-27T02:00:00.000Z",
            }));
        }

        projects.push(json!({
            "projectId": project_id,
            "title": format!("Parent Project {p:03}"),
            "path": path,
            "pathState": "available",
            "gitRemoteOriginUrl": format!("git@github.com:maddada/{project_id}.git"),
            "gitRepositoryRootPath": path,
            "discoveredIconRef": icon_ref,
            "groupIds": [default_group],
            "sortKey": format!("1:{project_id}"),
            "createdAt": "2026-12-27T01:00:00.000Z",
            "updatedAt": "2026-12-27T02:00:00.000Z",
        }));
        groups.push(json!({
            "projectId": project_id,
            "groupId": default_group,
            "sessionIds": session_ids,
        }));
        domain_projects.push(json!({
            "projectId": project_id,
            "name": format!("Parent Project {p:03}"),
            "path": path,
            "identityIcon": {
                "icon": {
                    "kind": "image",
                    "dataUrl": custom_icon,
                }
            }
        }));

        for w in 0..worktrees_per_parent {
            let wt_id = format!("{project_id}-wt-{w:02}");
            let wt_path = format!("/home/madda/dev/{wt_id}");
            let wt_group = format!("{wt_id}:active");
            let mut wt_sids = Vec::new();
            let wt_meta = json!({
                "branch": format!("feat/branch-{p}-{w}"),
                "name": format!("wt-{w:02}"),
                "parentProjectId": project_id,
                "parentProjectName": format!("Parent Project {p:03}"),
                "parentProjectPath": path,
            });
            for s in 0..sessions_per_worktree {
                let sid = format!("{wt_id}-s{s:02}");
                wt_sids.push(sid.clone());
                // Make cross-project threads pointing to a DIFFERENT parent project's coordinator
                // so `fold_cross_project_threads` actually moves them across groups!
                let (coord_proj, coord_sess) = if cross_threads_made < cross_project_threads {
                    cross_threads_made += 1;
                    let target_parent = (p + 1) % parent_count;
                    let target_pid = format!("{server_id}-parent-{target_parent:03}");
                    let target_sid = format!("{target_pid}-s000");
                    (Some(target_pid), Some(target_sid))
                } else {
                    (None, None)
                };
                sessions.push(json!({
                    "sessionId": sid,
                    "projectId": wt_id,
                    "groupId": wt_group,
                    "kind": "agent",
                    "surface": "workspace",
                    "title": format!("WT Session {p}-{w}-{s}"),
                    "activity": if (p + w + s) % 9 == 0 { "working" } else { "idle" },
                    "lifecycleState": "running",
                    "coordinatorProjectId": coord_proj,
                    "coordinatorSessionId": coord_sess,
                    "startedByCoordinator": coord_sess.is_some(),
                    "threadState": if coord_sess.is_some() { Value::String("waiting".into()) } else { Value::Null },
                    "sortKey": format!("1:{sid}"),
                    "visibleInSidebarByDefault": true,
                    "createdAt": "2026-12-27T01:00:00.000Z",
                    "updatedAt": "2026-12-27T02:00:00.000Z",
                    "lastInteractionAt": "2026-12-27T02:00:00.000Z",
                }));
            }
            projects.push(json!({
                "projectId": wt_id,
                "title": format!("WT {p:03}-{w:02}"),
                "path": wt_path,
                "pathState": "available",
                "gitRemoteOriginUrl": format!("git@github.com:maddada/{project_id}.git"),
                "gitRepositoryRootPath": wt_path,
                "discoveredIconRef": icon_ref,
                "worktree": wt_meta,
                "groupIds": [wt_group],
                "sortKey": format!("2:{wt_id}"),
                "createdAt": "2026-12-27T01:00:00.000Z",
                "updatedAt": "2026-12-27T02:00:00.000Z",
            }));
            groups.push(json!({
                "projectId": wt_id,
                "groupId": wt_group,
                "sessionIds": wt_sids,
            }));
            domain_projects.push(json!({
                "projectId": wt_id,
                "name": format!("WT {p:03}-{w:02}"),
                "path": wt_path,
                "worktree": wt_meta,
            }));
        }
    }

    let snapshot = json!({
        "type": "presentationSnapshot",
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": server_id,
        "revision": 1,
        "snapshot": {
            "revision": 1,
            "generatedAt": "2026-12-27T02:00:00.000Z",
            "iconsByRef": icons_by_ref,
            "projects": projects,
            "groups": groups,
            "sessions": sessions,
        }
    });
    (snapshot.to_string(), domain_projects)
}

fn measure_us<F: FnMut()>(iters: usize, mut f: F) -> (u64, u64) {
    let mut samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let start = Instant::now();
        f();
        samples.push(start.elapsed().as_micros() as u64);
    }
    samples.sort_unstable();
    let median = samples[samples.len() / 2];
    let mean = samples.iter().sum::<u64>() / samples.len() as u64;
    (median, mean)
}

fn main() {
    // 50 parents + 550 worktrees = 600 local projects; 50*13 + 550*3 = 2,300 local sessions.
    // 200 cross-project threads moving across parent coordinators.
    // 24 KB base64 icon per parent (~14 MB if copied across all 600 projects!).
    let (local_frame, local_domain) = build_machine_fixture("local", 50, 11, 13, 3, 200, 24 * 1024);
    // Remote machine: 15 parents + 135 worktrees = 150 remote projects; 15*8 + 135*2 = 390 sessions.
    let (remote_frame, remote_domain) = build_machine_fixture("rem1", 15, 9, 8, 2, 40, 24 * 1024);

    let remote_id = MachineId::Remote("rem1".into());
    let mut core = Core::new();
    core.handle_raw_frame(MachineId::Local, &local_frame, NOW_MS)
        .expect("local snapshot");
    core.handle(
        Event::DomainProjectsRead {
            machine: MachineId::Local,
            projects: local_domain,
        },
        NOW_MS,
    );
    core.handle_raw_frame(remote_id.clone(), &remote_frame, NOW_MS)
        .expect("remote snapshot");
    core.handle(
        Event::DomainProjectsRead {
            machine: remote_id.clone(),
            projects: remote_domain,
        },
        NOW_MS,
    );

    let mut inputs = SidebarInputs::default();
    inputs.ui = SidebarUiState::default();
    inputs.settings = SidebarSettings {
        worktree_sessions_in_project: true,
        separate_by_machine: false,
        ..SidebarSettings::default()
    };
    inputs.host = SidebarHostInputs {
        merge_machines: true,
        machines: vec![
            MachineTabInput {
                machine_id: LOCAL_MACHINE_ID.into(),
                label: "m7-arch".into(),
                short_name: "m7".into(),
                picked_short_name: None,
                state: MACHINE_STATE_CONNECTED.into(),
                message: None,
                fed: true,
                this_computer: false,
            },
            MachineTabInput {
                machine_id: "rem1".into(),
                label: "mac-studio".into(),
                short_name: "MS".into(),
                picked_short_name: None,
                state: MACHINE_STATE_CONNECTED.into(),
                message: None,
                fed: true,
                this_computer: false,
            },
        ],
        ..SidebarHostInputs::default()
    };

    let local_loaded = core.presentation().loaded(&MachineId::Local).unwrap();
    let remote_loaded = core.presentation().loaded(&remote_id).unwrap();
    println!(
        "Fixture: local={} projects / {} sessions, remote={} projects / {} sessions",
        local_loaded.projects().len(),
        local_loaded.session_count(),
        remote_loaded.projects().len(),
        remote_loaded.session_count()
    );

    // 1. Cold full SidebarViewModel::update (includes build_project_meta + merge_overlay + worktree_fold + merged + fold_cross_project_threads)
    let (med, mean) = measure_us(10, || {
        let mut model = SidebarViewModel::new();
        model.update(&core, &inputs, &ChangeSummary::default(), NOW_MS);
        std::hint::black_box(model.view().groups.len());
    });
    println!("1. cold_full_update (with drop):      median={med:>7} us  mean={mean:>7} us");

    // Measure cold update vs drop separately
    let mut cold_update_samples = Vec::new();
    let mut cold_drop_samples = Vec::new();
    for _ in 0..10 {
        let mut model = SidebarViewModel::new();
        let t0 = Instant::now();
        model.update(&core, &inputs, &ChangeSummary::default(), NOW_MS);
        cold_update_samples.push(t0.elapsed().as_micros() as u64);
        std::hint::black_box(model.view().groups.len());
        let t1 = Instant::now();
        drop(model);
        cold_drop_samples.push(t1.elapsed().as_micros() as u64);
    }
    cold_update_samples.sort_unstable();
    cold_drop_samples.sort_unstable();
    println!(
        "   - cold_full_update (update only):  median={:>7} us",
        cold_update_samples[5]
    );
    println!(
        "   - cold_full_update (drop only):    median={:>7} us",
        cold_drop_samples[5]
    );

    // 2. Warm single-project delta (1 project in projects_changed -> meta_dirty!)
    let mut warm_model = SidebarViewModel::new();
    warm_model.update(&core, &inputs, &ChangeSummary::default(), NOW_MS);
    let mut proj_delta = ChangeSummary::default();
    proj_delta.projects_changed.push(ProjectKey {
        machine: MachineId::Local,
        project_id: "local-parent-000".into(),
    });
    let mut proj_delta_groups_built = 0;
    let (med, mean) = measure_us(20, || {
        warm_model.update(&core, &inputs, &proj_delta, NOW_MS + 10);
        proj_delta_groups_built = warm_model.last_work().groups_built;
    });
    println!(
        "2. single_project_delta_update:       median={med:>7} us  mean={mean:>7} us  (groups_built={proj_delta_groups_built})"
    );

    // 3. Warm single-session delta (1 session changed -> worktree_fold + merged + fold_cross_project_threads)
    let mut sess_delta = ChangeSummary::default();
    sess_delta
        .sessions_changed
        .push(ghostex_gx_core::SessionKey {
            machine: MachineId::Local,
            project_id: "local-parent-000".into(),
            session_id: "local-parent-000-s001".into(),
        });
    let mut sess_delta_groups_built = 0;
    let (med, mean) = measure_us(20, || {
        warm_model.update(&core, &inputs, &sess_delta, NOW_MS + 20);
        sess_delta_groups_built = warm_model.last_work().groups_built;
    });
    println!(
        "3. single_session_delta_update:       median={med:>7} us  mean={mean:>7} us  (groups_built={sess_delta_groups_built})"
    );

    // 4. Indicators (groups_only across local + remote): cold, project delta, diff_stats poll, reload
    let machines = vec![MachineId::Local, remote_id.clone()];
    let (med, mean) = measure_us(10, || {
        let mut models: BTreeMap<MachineId, SidebarViewModel> = BTreeMap::new();
        for m in &machines {
            let ind_inputs = neutral_indicator_inputs(&inputs, m);
            models
                .entry(m.clone())
                .or_insert_with(SidebarViewModel::groups_only)
                .update(&core, &ind_inputs, &ChangeSummary::default(), NOW_MS);
        }
        let refs: Vec<(MachineId, &SidebarViewModel)> =
            machines.iter().map(|m| (m.clone(), &models[m])).collect();
        let cands = indicator_candidates(&core, &refs);
        let payload = status_indicators_payload(&cands, false);
        std::hint::black_box(payload);
    });
    println!("4. indicators_cold_full (with drop):  median={med:>7} us  mean={mean:>7} us");

    let mut ind_models: BTreeMap<MachineId, SidebarViewModel> = BTreeMap::new();
    for m in &machines {
        let ind_inputs = neutral_indicator_inputs(&inputs, m);
        ind_models
            .entry(m.clone())
            .or_insert_with(SidebarViewModel::groups_only)
            .update(&core, &ind_inputs, &ChangeSummary::default(), NOW_MS);
    }
    let mut ind_proj_groups = 0;
    let (med, mean) = measure_us(20, || {
        for m in &machines {
            let ind_inputs = neutral_indicator_inputs(&inputs, m);
            let mc = proj_delta.for_machine(m);
            ind_models
                .get_mut(m)
                .unwrap()
                .update(&core, &ind_inputs, &mc, NOW_MS + 30);
        }
        ind_proj_groups = ind_models[&MachineId::Local].last_work().groups_built;
    });
    println!(
        "5. indicators_single_project_delta:   median={med:>7} us  mean={mean:>7} us  (local groups_built={ind_proj_groups})"
    );

    let mut reload_delta = ChangeSummary::default();
    reload_delta.machines_reloaded.push(MachineId::Local);
    let (med, mean) = measure_us(10, || {
        let ind_inputs = neutral_indicator_inputs(&inputs, &MachineId::Local);
        ind_models.get_mut(&MachineId::Local).unwrap().update(
            &core,
            &ind_inputs,
            &reload_delta,
            NOW_MS + 40,
        );
    });
    println!("6. indicators_reload (update+drop):   median={med:>7} us  mean={mean:>7} us");

    let mut reload_main_samples = Vec::new();
    let mut reload_bg_drop_samples = Vec::new();
    for _ in 0..10 {
        let ind_inputs = neutral_indicator_inputs(&inputs, &MachineId::Local);
        let t0 = Instant::now();
        let (_, retired) = ind_models
            .get_mut(&MachineId::Local)
            .unwrap()
            .update_deferring_drops(&core, &ind_inputs, &reload_delta, NOW_MS + 41);
        reload_main_samples.push(t0.elapsed().as_micros() as u64);
        let t1 = Instant::now();
        drop(retired);
        reload_bg_drop_samples.push(t1.elapsed().as_micros() as u64);
    }
    reload_main_samples.sort_unstable();
    reload_bg_drop_samples.sort_unstable();
    println!(
        "   - indicators_reload (main thread): median={:>7} us",
        reload_main_samples[5]
    );
    println!(
        "   - indicators_reload (bg drop):     median={:>7} us",
        reload_bg_drop_samples[5]
    );

    // 7. Indicators when only project_diff_stats changes on local (mirroring indicators/host.rs)
    let mut diff_inputs = inputs.clone();
    let mut toggle = 0i64;
    let (med, mean) = measure_us(20, || {
        toggle += 1;
        diff_inputs.host.project_diff_stats.insert(
            "local-parent-000".into(),
            ProjectDiffStats {
                additions: toggle,
                deletions: 1,
                files: 1,
                is_loading: false,
                is_repo: true,
            },
        );
        for m in &machines {
            let mut ind_inputs = neutral_indicator_inputs(&diff_inputs, m);
            ind_inputs.host.project_diff_stats.clear();
            let (_, retired) = ind_models.get_mut(m).unwrap().update_deferring_drops(
                &core,
                &ind_inputs,
                &ChangeSummary::default(),
                NOW_MS + 50,
            );
            std::hint::black_box(retired.is_empty());
        }
    });
    println!("7. indicators_diff_stats_poll:        median={med:>7} us  mean={mean:>7} us");

    // 8. active_project_context_payload (calls build_project_meta directly)
    let mut focus = ghostex_gx_core::FocusState::default();
    focus.active_project = Some(ProjectKey::local("local-parent-000"));
    focus.active_group = Some(ghostex_gx_core::ActiveGroup::Project(ProjectKey::local(
        "local-parent-000",
    )));
    let (med, mean) = measure_us(20, || {
        let v = active_project_context_payload(core.presentation(), &focus, false);
        std::hint::black_box(v);
    });
    println!("8. active_project_context_payload:    median={med:>7} us  mean={mean:>7} us");
}
