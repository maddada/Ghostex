use super::*;
use serde_json::json;
use std::collections::HashMap;

struct FakeProc {
    parent: Option<u32>,
    stem: String,
    path: Option<String>,
    args: Vec<String>,
    env: Vec<(String, String)>,
    alive: bool,
    proc_start: Option<String>,
}

struct FakeInspector {
    current: u32,
    procs: HashMap<u32, FakeProc>,
}

impl FakeInspector {
    fn new(current: u32) -> Self {
        Self {
            current,
            procs: HashMap::new(),
        }
    }

    fn add(&mut self, pid: u32, proc: FakeProc) {
        self.procs.insert(pid, proc);
    }
}

impl ProcessInspector for FakeInspector {
    fn current_pid(&self) -> u32 {
        self.current
    }
    fn parent(&self, pid: u32) -> Option<u32> {
        self.procs.get(&pid)?.parent
    }
    fn executable_stem(&self, pid: u32) -> Option<String> {
        Some(self.procs.get(&pid)?.stem.clone())
    }
    fn executable_path(&self, pid: u32) -> Option<String> {
        self.procs.get(&pid)?.path.clone()
    }
    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        let args = &self.procs.get(&pid)?.args;
        (!args.is_empty()).then(|| args.clone())
    }
    fn environment(&self, pid: u32) -> Option<Vec<(String, String)>> {
        Some(self.procs.get(&pid)?.env.clone())
    }
    fn is_alive(&self, pid: u32, proc_start: Option<&str>) -> bool {
        let Some(p) = self.procs.get(&pid) else {
            return false;
        };
        if !p.alive {
            return false;
        }
        match proc_start {
            Some(expected) => p.proc_start.as_deref() == Some(expected),
            None => true,
        }
    }
    fn claude_attach_candidates(&self) -> Vec<(u32, Vec<String>)> {
        self.procs
            .iter()
            .filter(|(_, p)| p.alive)
            .filter_map(|(&pid, p)| {
                let tail = claude_argv_tail(&p.args, p.path.as_deref())?;
                attach_target_from_args(tail)?;
                Some((pid, p.args.clone()))
            })
            .collect()
    }
}

fn temp_claude_dir(tag: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("gx-cd-{tag}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(dir.join("sessions")).unwrap();
    fs::create_dir_all(dir.join("jobs")).unwrap();
    dir
}

fn add_zmx_pane(inspector: &mut FakeInspector, zmx_pid: u32, shell_pid: u32, name: &str) {
    inspector.add(
        zmx_pid,
        FakeProc {
            parent: None,
            stem: "zmx".into(),
            path: None,
            args: vec!["zmx".into(), "run".into(), name.into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        shell_pid,
        FakeProc {
            parent: Some(zmx_pid),
            stem: "bash".into(),
            path: None,
            args: vec!["bash".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
}

#[test]
fn detects_daemon_from_job_dir_or_bg_kind_or_ancestor() {
    let cfg = temp_claude_dir("detect");
    let job_dir = cfg.join("jobs").join("abcd1234");
    let mut inspector = FakeInspector::new(500);
    assert_eq!(
        detect_hosted_context_in(&inspector, &[]),
        HostedContext::NotDaemonHosted
    );
    assert_eq!(
        detect_hosted_context_in(
            &inspector,
            &[("CLAUDE_JOB_DIR".into(), job_dir.display().to_string())]
        ),
        HostedContext::DaemonJob {
            config_dir: cfg.clone(),
            job: "abcd1234".into(),
        }
    );
    assert_eq!(
        detect_hosted_context_in(
            &inspector,
            &[("CLAUDE_CODE_SESSION_KIND".into(), "bg".into())]
        ),
        HostedContext::DaemonUnknownJob
    );
    inspector.add(
        500,
        FakeProc {
            parent: Some(400),
            stem: "ghostex-mcp".into(),
            path: None,
            args: vec!["ghostex-mcp".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        400,
        FakeProc {
            parent: Some(300),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "bg-pty-host".into()],
            env: vec![("CLAUDE_JOB_DIR".into(), job_dir.display().to_string())],
            alive: true,
            proc_start: None,
        },
    );
    assert_eq!(
        detect_hosted_context_in(&inspector, &[]),
        HostedContext::DaemonJob {
            config_dir: cfg.clone(),
            job: "abcd1234".into(),
        }
    );
    fs::remove_dir_all(&cfg).unwrap();
}

#[test]
fn resolves_claude_attach_to_second_chat_not_daemon_starter() {
    let cfg = temp_claude_dir("attach");
    fs::write(
        cfg.join("sessions/900.json"),
        json!({"pid": 900, "kind": "bg", "jobId": "job1"}).to_string(),
    )
    .unwrap();

    let mut inspector = FakeInspector::new(950);
    inspector.add(
        900,
        FakeProc {
            parent: None,
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "bg-spare".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    add_zmx_pane(&mut inspector, 10, 11, "S1-Pbeta-Gchat2");
    inspector.add(
        200,
        FakeProc {
            parent: Some(11),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "attach".into(), "job1".into()],
            env: vec![
                ("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string()),
                (
                    "GHOSTEX_GLOBAL_SESSION_REF".into(),
                    "S1:Pbeta:Gchat2".into(),
                ),
                ("GHOSTEX_SESSION_ID".into(), "S1-Pbeta-Gchat2".into()),
                ("GHOSTEX_SESSION_TOKEN".into(), "gxs_chat2".into()),
                (
                    "GHOSTEX_GXSERVER_BASE_URL".into(),
                    "http://127.0.0.1:58921".into(),
                ),
            ],
            alive: true,
            proc_start: None,
        },
    );

    let res = resolve_job_session_in(&inspector, &cfg, "job1");
    let DaemonResolution::Attached(att) = res else {
        panic!("expected Attached, got {res:?}");
    };
    assert_eq!(att.server_id, "S1");
    assert_eq!(att.project_id, "Pbeta");
    assert_eq!(att.session_id, "Gchat2");
    assert_eq!(att.session_token.as_deref(), Some("gxs_chat2"));
    assert_eq!(att.base_url.as_deref(), Some("http://127.0.0.1:58921"));
    fs::remove_dir_all(&cfg).unwrap();
}

#[test]
fn refuses_unwatched_spare_ambiguous_outside_and_mismatched_config_dir() {
    let cfg = temp_claude_dir("refusals");
    let other_cfg = temp_claude_dir("other");
    let mut inspector = FakeInspector::new(950);
    inspector.add(
        900,
        FakeProc {
            parent: None,
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "bg-spare".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    add_zmx_pane(&mut inspector, 10, 11, "S1-Palpha-Gchat1");
    add_zmx_pane(&mut inspector, 20, 21, "S1-Pbeta-Gchat2");

    fs::write(
        cfg.join("sessions/900.json"),
        json!({"pid": 900, "kind": "bg", "jobId": "job1", "spare": true}).to_string(),
    )
    .unwrap();
    assert!(matches!(
        resolve_job_session_in(&inspector, &cfg, "job1"),
        DaemonResolution::Unattached {
            watched_unknown_viewer: false,
            ..
        }
    ));

    fs::write(
        cfg.join("sessions/900.json"),
        json!({"pid": 900, "kind": "bg", "jobId": "job1", "unwatched": true}).to_string(),
    )
    .unwrap();
    fs::write(
        cfg.join("sessions/100.json"),
        json!({"pid": 100, "kind": "interactive", "parkedJobId": "job1"}).to_string(),
    )
    .unwrap();
    inspector.add(
        100,
        FakeProc {
            parent: Some(11),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into()],
            env: vec![("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string())],
            alive: true,
            proc_start: None,
        },
    );
    assert!(matches!(
        resolve_job_session_in(&inspector, &cfg, "job1"),
        DaemonResolution::Unattached {
            watched_unknown_viewer: false,
            ..
        }
    ));

    fs::remove_file(cfg.join("sessions/100.json")).unwrap();
    fs::write(
        cfg.join("sessions/900.json"),
        json!({"pid": 900, "kind": "bg", "jobId": "job1"}).to_string(),
    )
    .unwrap();
    assert!(matches!(
        resolve_job_session_in(&inspector, &cfg, "job1"),
        DaemonResolution::Unattached {
            watched_unknown_viewer: true,
            ..
        }
    ));

    inspector.add(
        300,
        FakeProc {
            parent: Some(21),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "attach".into(), "job1".into()],
            env: vec![("CLAUDE_CONFIG_DIR".into(), other_cfg.display().to_string())],
            alive: true,
            proc_start: None,
        },
    );
    assert!(matches!(
        resolve_job_session_in(&inspector, &cfg, "job1"),
        DaemonResolution::Unattached {
            watched_unknown_viewer: true,
            ..
        }
    ));

    inspector.add(
        400,
        FakeProc {
            parent: None,
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "attach".into(), "job1".into()],
            env: vec![("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string())],
            alive: true,
            proc_start: None,
        },
    );
    assert!(matches!(
        resolve_job_session_in(&inspector, &cfg, "job1"),
        DaemonResolution::OutsideGhostex { .. }
    ));

    inspector.add(
        401,
        FakeProc {
            parent: Some(11),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "attach".into(), "job1".into()],
            env: vec![("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string())],
            alive: true,
            proc_start: None,
        },
    );
    assert!(matches!(
        resolve_job_session_in(&inspector, &cfg, "job1"),
        DaemonResolution::Ambiguous {
            viewer_count: 2,
            ..
        }
    ));

    inspector.procs.remove(&400);
    inspector.add(
        402,
        FakeProc {
            parent: Some(21),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "attach".into(), "job1".into()],
            env: vec![("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string())],
            alive: true,
            proc_start: None,
        },
    );
    assert!(matches!(
        resolve_job_session_in(&inspector, &cfg, "job1"),
        DaemonResolution::Ambiguous {
            viewer_count: 2,
            ..
        }
    ));

    fs::remove_dir_all(&cfg).unwrap();
    fs::remove_dir_all(&other_cfg).unwrap();
}

#[test]
fn mismatched_viewer_env_token_is_ignored() {
    let cfg = temp_claude_dir("mismatch");
    let mut inspector = FakeInspector::new(950);
    add_zmx_pane(&mut inspector, 20, 21, "S1-Pbeta-Gchat2");
    inspector.add(
        402,
        FakeProc {
            parent: Some(21),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "attach".into(), "job1".into()],
            env: vec![
                ("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string()),
                (
                    "GHOSTEX_GLOBAL_SESSION_REF".into(),
                    "S1:Palpha:Gchat1".into(),
                ),
                ("GHOSTEX_SESSION_TOKEN".into(), "gxs_chat1".into()),
                (
                    "GHOSTEX_GXSERVER_BASE_URL".into(),
                    "http://127.0.0.1:58921".into(),
                ),
            ],
            alive: true,
            proc_start: None,
        },
    );
    let DaemonResolution::Attached(att) = resolve_job_session_in(&inspector, &cfg, "job1") else {
        panic!("expected Attached");
    };
    assert_eq!(att.project_id, "Pbeta");
    assert_eq!(att.session_id, "Gchat2");
    assert_eq!(att.session_token, None);
    assert_eq!(att.base_url, None);
    fs::remove_dir_all(&cfg).unwrap();
}

#[test]
fn parses_attach_args_and_rejects_print_mode() {
    let s = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    assert_eq!(
        attach_target(&s(&["claude", "attach", "abc12345"])).as_deref(),
        Some("abc12345")
    );
    assert_eq!(
        attach_target(&s(&[
            "/usr/bin/claude",
            "--dangerously-skip-permissions",
            "attach",
            "abc12345"
        ]))
        .as_deref(),
        Some("abc12345")
    );
    assert_eq!(
        attach_target(&s(&["claude", "--model", "opus", "attach", "my", "task"])).as_deref(),
        Some("my task")
    );
    assert_eq!(
        attach_target(&s(&["claude", "-p", "attach", "abc12345"])),
        None
    );
    assert_eq!(
        attach_target(&s(&["claude", "--resume", "attach", "abc12345"])),
        None
    );
    assert_eq!(attach_target(&s(&["claude", "attach"])), None);
}

#[test]
fn decodes_wmx_serve_encoded_session_name() {
    let encoded = "eyJuYW1lIjoiUzhnLVAydXdvLUc5OHU2In0=";
    let args = vec!["C:\\wmx.exe".into(), "serve-encoded".into(), encoded.into()];
    assert_eq!(
        wmx_host_session_name_from_args(&args).as_deref(),
        Some("S8g-P2uwo-G98u6")
    );
    assert_eq!(
        split_windows_command_line("\"C:\\Program Files\\claude.exe\" attach \"my job\""),
        vec!["C:\\Program Files\\claude.exe", "attach", "my job"]
    );
}

#[test]
fn parked_interactive_resolves_only_for_live_claude_and_ignores_recycled_pid() {
    let cfg = temp_claude_dir("parked");
    fs::write(
        cfg.join("sessions/900.json"),
        json!({"pid": 900, "kind": "bg", "jobId": "job9"}).to_string(),
    )
    .unwrap();
    fs::write(
        cfg.join("sessions/100.json"),
        json!({"pid": 100, "kind": "interactive", "parkedJobId": "job9"}).to_string(),
    )
    .unwrap();

    let mut inspector = FakeInspector::new(950);
    inspector.add(
        900,
        FakeProc {
            parent: None,
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "bg-spare".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    add_zmx_pane(&mut inspector, 10, 11, "S1-Palpha-Gchat1");

    inspector.add(
        100,
        FakeProc {
            parent: Some(11),
            stem: "vim".into(),
            path: None,
            args: vec!["vim".into(), "notes.md".into()],
            env: vec![("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string())],
            alive: true,
            proc_start: None,
        },
    );
    assert!(matches!(
        resolve_job_session_in(&inspector, &cfg, "job9"),
        DaemonResolution::Unattached {
            watched_unknown_viewer: true,
            ..
        }
    ));

    inspector.add(
        100,
        FakeProc {
            parent: Some(11),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into()],
            env: vec![
                ("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string()),
                ("GHOSTEX_SESSION_TOKEN".into(), "gxs_chat1".into()),
            ],
            alive: true,
            proc_start: None,
        },
    );
    let DaemonResolution::Attached(att) = resolve_job_session_in(&inspector, &cfg, "job9") else {
        panic!("expected Attached");
    };
    assert_eq!(att.project_id, "Palpha");
    assert_eq!(att.session_id, "Gchat1");
    assert_eq!(att.session_token.as_deref(), Some("gxs_chat1"));
    fs::remove_dir_all(&cfg).unwrap();
}

#[test]
fn attach_nested_below_another_agent_counts_as_outside_ghostex() {
    let cfg = temp_claude_dir("nested");
    let mut inspector = FakeInspector::new(950);
    add_zmx_pane(&mut inspector, 10, 11, "S1-Palpha-Gchat1");
    inspector.add(
        50,
        FakeProc {
            parent: Some(11),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        51,
        FakeProc {
            parent: Some(50),
            stem: "bash".into(),
            path: None,
            args: vec!["bash".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        52,
        FakeProc {
            parent: Some(51),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "attach".into(), "job1".into()],
            env: vec![("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string())],
            alive: true,
            proc_start: None,
        },
    );
    assert!(matches!(
        resolve_job_session_in(&inspector, &cfg, "job1"),
        DaemonResolution::OutsideGhostex { .. }
    ));
    fs::remove_dir_all(&cfg).unwrap();
}

#[test]
fn attach_resolves_session_id_prefix_and_unique_name_only() {
    let cfg = temp_claude_dir("targets");
    fs::create_dir_all(cfg.join("jobs/job1")).unwrap();
    fs::write(
        cfg.join("jobs/job1/state.json"),
        json!({"sessionId": "11112222-aaaa-bbbb-cccc-000000000001", "name": "alpha task"})
            .to_string(),
    )
    .unwrap();
    fs::create_dir_all(cfg.join("jobs/job2")).unwrap();
    fs::write(
        cfg.join("jobs/job2/state.json"),
        json!({"sessionId": "33334444-aaaa-bbbb-cccc-000000000002", "name": "beta task"})
            .to_string(),
    )
    .unwrap();
    let live: HashSet<String> = ["job1".to_string(), "job2".to_string()]
        .into_iter()
        .collect();
    assert_eq!(
        find_job_in_config_dir(&cfg, "11112222", &live).as_deref(),
        Some("job1")
    );
    assert_eq!(
        find_job_in_config_dir(&cfg, "beta task", &live).as_deref(),
        Some("job2")
    );
    assert_eq!(find_job_in_config_dir(&cfg, "task", &live), None);
    fs::remove_dir_all(&cfg).unwrap();
}

#[test]
fn security_json_lookup_reads_only_matching_session_gxs_token_never_owner_token() {
    let dir = env::temp_dir().join(format!("gx-sec-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let owner_token_file = dir.join("token");
    fs::write(&owner_token_file, "owner_secret_do_not_read").unwrap();
    fs::write(
        dir.join("security.json"),
        json!({
            "sessionTokens": [
                {"projectId": "P1", "sessionId": "G1", "token": "gxs_chat1"},
                {"projectId": "P2", "sessionId": "G2", "token": "gxs_chat2"},
                {"projectId": "P3", "sessionId": "G3", "token": "not_a_gxs_token"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        read_session_token_from_security_json(&owner_token_file, "P2", "G2").as_deref(),
        Some("gxs_chat2")
    );
    assert_eq!(
        read_session_token_from_security_json(&owner_token_file, "P3", "G3"),
        None
    );
    assert_eq!(
        read_session_token_from_security_json(&owner_token_file, "P9", "G9"),
        None
    );
    fs::remove_dir_all(&dir).unwrap();
}
