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
    started_at_ms: HashMap<u32, i64>,
}

impl FakeInspector {
    fn new(current: u32) -> Self {
        Self {
            current,
            procs: HashMap::new(),
            started_at_ms: HashMap::new(),
        }
    }

    fn add(&mut self, pid: u32, proc: FakeProc) {
        self.procs.insert(pid, proc);
    }

    fn set_started_at_ms(&mut self, pid: u32, ms: i64) {
        self.started_at_ms.insert(pid, ms);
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
    fn process_started_at_ms(&self, pid: u32) -> Option<i64> {
        self.started_at_ms.get(&pid).copied()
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

#[test]
fn npm_claude_code_cli_js_is_accepted_but_other_cli_js_is_not() {
    let npm_attach = vec![
        "node".to_string(),
        "/usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js".to_string(),
        "attach".to_string(),
        "job-npm".to_string(),
    ];
    assert_eq!(attach_target(&npm_attach).as_deref(), Some("job-npm"));

    let win_npm_attach = vec![
        "node.exe".to_string(),
        "C:\\Users\\u\\AppData\\Roaming\\npm\\node_modules\\@anthropic-ai\\claude-code\\cli.js"
            .to_string(),
        "attach".to_string(),
        "job-win".to_string(),
    ];
    assert_eq!(attach_target(&win_npm_attach).as_deref(), Some("job-win"));

    let other_cli = vec![
        "node".to_string(),
        "/opt/other-tool/cli.js".to_string(),
        "attach".to_string(),
        "job-other".to_string(),
    ];
    assert_eq!(attach_target(&other_cli), None);

    // Parked interactive npm cli.js resolves as a Claude viewer.
    let cfg = temp_claude_dir("npm-parked");
    fs::write(
        cfg.join("sessions/500.json"),
        json!({"pid": 500, "kind": "interactive", "parkedJobId": "job-npm"}).to_string(),
    )
    .unwrap();
    let mut inspector = FakeInspector::new(900);
    add_zmx_pane(&mut inspector, 10, 11, "S1-P1-G1");
    inspector.add(
        500,
        FakeProc {
            parent: Some(11),
            stem: "node".into(),
            path: Some("/usr/bin/node".into()),
            args: vec![
                "node".into(),
                "/usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js".into(),
            ],
            env: vec![
                ("GHOSTEX_GLOBAL_SESSION_REF".into(), "S1:P1:G1".into()),
                ("GHOSTEX_SESSION_TOKEN".into(), "gxs_npm".into()),
            ],
            alive: true,
            proc_start: None,
        },
    );
    match resolve_job_session_in(&inspector, &cfg, "job-npm") {
        DaemonResolution::Attached(s) => {
            assert_eq!(s.global_ref(), "S1:P1:G1");
            assert_eq!(s.session_token.as_deref(), Some("gxs_npm"));
        }
        other => panic!("expected Attached for npm cli.js viewer, got {other:?}"),
    }
    fs::remove_dir_all(&cfg).unwrap();
}

#[test]
fn stale_unix_record_whose_pid_was_reused_by_newer_claude_is_ignored() {
    // Regression guard: an old parked record whose PID now belongs to a newer Claude in another
    // chat must not turn a single valid attachment into Ambiguous.
    let cfg = temp_claude_dir("unix-reuse");
    let stale_started_at_ms: i64 = 1_790_829_608_184;
    let newer_process_start_ms: i64 = 1_793_881_104_000;
    let live_process_start_ms: i64 = 1_793_888_859_000;

    // Stale record in chat B (reused PID 300 started much later than record's startedAt).
    fs::write(
        cfg.join("sessions/300.json"),
        json!({
            "pid": 300,
            "kind": "interactive",
            "parkedJobId": "job1",
            "startedAt": stale_started_at_ms
        })
        .to_string(),
    )
    .unwrap();
    // Genuine live record in chat A (startedAt is ~1.9s after process start).
    fs::write(
        cfg.join("sessions/301.json"),
        json!({
            "pid": 301,
            "kind": "interactive",
            "parkedJobId": "job1",
            "startedAt": 1_793_888_860_922_i64
        })
        .to_string(),
    )
    .unwrap();

    let mut inspector = FakeInspector::new(900);
    add_zmx_pane(&mut inspector, 10, 11, "S1-P1-G1");
    add_zmx_pane(&mut inspector, 20, 21, "S1-P2-G2");
    inspector.add(
        300,
        FakeProc {
            parent: Some(21),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    inspector.set_started_at_ms(300, newer_process_start_ms);
    inspector.add(
        301,
        FakeProc {
            parent: Some(11),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into()],
            env: vec![
                ("GHOSTEX_GLOBAL_SESSION_REF".into(), "S1:P1:G1".into()),
                ("GHOSTEX_SESSION_TOKEN".into(), "gxs_chat1".into()),
            ],
            alive: true,
            proc_start: None,
        },
    );
    inspector.set_started_at_ms(301, live_process_start_ms);

    match resolve_job_session_in(&inspector, &cfg, "job1") {
        DaemonResolution::Attached(s) => assert_eq!(s.global_ref(), "S1:P1:G1"),
        other => panic!("expected Attached to chat 1, got {other:?}"),
    }

    // Also verify procStart UTC lstart fallback without startedAt.
    assert!(record_matches_process_start(
        Some(1_793_888_859_000),
        None,
        Some("Thu Nov  5 14:27:39 2026"),
    ));
    assert!(!record_matches_process_start(
        Some(1_793_881_104_000),
        None,
        Some("Thu Oct  1 04:40:07 2026"),
    ));
    fs::remove_dir_all(&cfg).unwrap();
}

#[test]
fn parent_is_ghostex_tools_mcp_matches_only_direct_tools_mcp_parent() {
    let mut from_mcp = FakeInspector::new(50);
    from_mcp.add(
        40,
        FakeProc {
            parent: Some(10),
            stem: "ghostex-mcp".into(),
            path: None,
            args: vec![
                "ghostex-mcp".into(),
                "tools".into(),
                "mcp".into(),
                "--cli".into(),
                "/bin/ghostex".into(),
            ],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    from_mcp.add(
        50,
        FakeProc {
            parent: Some(40),
            stem: "ghostex".into(),
            path: None,
            args: vec!["ghostex".into(), "work".into(), "item".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    assert!(parent_is_ghostex_tools_mcp_in(&from_mcp));

    // Windows / fallback install where parent stays `ghostex.exe tools mcp`.
    let mut from_cli_mcp = FakeInspector::new(50);
    from_cli_mcp.add(
        40,
        FakeProc {
            parent: Some(10),
            stem: "ghostex.exe".into(),
            path: None,
            args: vec!["ghostex.exe".into(), "tools".into(), "mcp".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    from_cli_mcp.add(
        50,
        FakeProc {
            parent: Some(40),
            stem: "ghostex.exe".into(),
            path: None,
            args: vec!["ghostex.exe".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    assert!(parent_is_ghostex_tools_mcp_in(&from_cli_mcp));

    // A Bash child trying to impersonate a pre-bound target has `bash` as parent -> rejected.
    let mut from_bash = FakeInspector::new(50);
    from_bash.add(
        40,
        FakeProc {
            parent: Some(10),
            stem: "bash".into(),
            path: None,
            args: vec!["bash".into(), "-c".into(), "ghostex agents whoami".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    from_bash.add(
        50,
        FakeProc {
            parent: Some(40),
            stem: "ghostex".into(),
            path: None,
            args: vec!["ghostex".into(), "agents".into(), "whoami".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    assert!(!parent_is_ghostex_tools_mcp_in(&from_bash));
}

#[test]
fn ghostex_pane_nearer_than_daemon_beats_leaked_claude_job_dir_and_bg_kind() {
    // gxserver started from inside a background Claude leaks CLAUDE_JOB_DIR and
    // CLAUDE_CODE_SESSION_KIND=bg into an already-open Ghostex pane: the nearer zmx pane must win
    // over both the leaked env vars AND the older claude daemon ancestor above gxserver.
    let mut inspector = FakeInspector::new(500);
    inspector.add(
        10,
        FakeProc {
            parent: None,
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "--bg-pty-host".into()],
            env: vec![("CLAUDE_JOB_DIR".into(), "/cfg/jobs/job_outer".into())],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        20,
        FakeProc {
            parent: Some(10),
            stem: "gxserver".into(),
            path: None,
            args: vec!["gxserver".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        30,
        FakeProc {
            parent: Some(20),
            stem: "zmx".into(),
            path: None,
            args: vec!["zmx".into(), "run".into(), "S9-P2-G2".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        40,
        FakeProc {
            parent: Some(30),
            stem: "codex".into(),
            path: None,
            args: vec!["codex".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        500,
        FakeProc {
            parent: Some(40),
            stem: "ghostex-mcp".into(),
            path: None,
            args: vec!["ghostex-mcp".into(), "connectors".into(), "mcp".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );

    let leaked_env = vec![
        ("CLAUDE_JOB_DIR".into(), "/cfg/jobs/job_outer".into()),
        ("CLAUDE_CODE_SESSION_KIND".into(), "bg".into()),
    ];
    assert_eq!(
        detect_hosted_context_in(&inspector, &leaked_env),
        HostedContext::NotDaemonHosted
    );

    // Same for Windows wmx serve-encoded pane nearer than daemon.
    let mut win_inspector = FakeInspector::new(600);
    win_inspector.add(
        10,
        FakeProc {
            parent: None,
            stem: "claude.exe".into(),
            path: None,
            args: vec!["claude.exe".into(), "--bg-pty-host".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    // base64 of {"name":"S9-P2-G2"} = eyJuYW1lIjoiUzktUDItRzIifQ==
    win_inspector.add(
        30,
        FakeProc {
            parent: Some(10),
            stem: "wmx.exe".into(),
            path: None,
            args: vec![
                "wmx.exe".into(),
                "serve-encoded".into(),
                "eyJuYW1lIjoiUzktUDItRzIifQ==".into(),
            ],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    win_inspector.add(
        600,
        FakeProc {
            parent: Some(30),
            stem: "ghostex.exe".into(),
            path: None,
            args: vec!["ghostex.exe".into(), "agents".into(), "whoami".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    assert_eq!(
        detect_hosted_context_in(&win_inspector, &leaked_env),
        HostedContext::NotDaemonHosted
    );
}

#[test]
fn daemon_nearer_than_starter_zmx_pane_still_detects_daemon_job() {
    // When Chat 1 starts Claude's daemon from inside zmx run S1-P1-G1, the daemon's child
    // sees claude --bg-pty-host nearer than Chat 1's zmx pane, so it IS detected as DaemonJob.
    let mut inspector = FakeInspector::new(400);
    add_zmx_pane(&mut inspector, 10, 11, "S1-P1-G1");
    inspector.add(
        20,
        FakeProc {
            parent: Some(11),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "daemon".into(), "run".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        30,
        FakeProc {
            parent: Some(20),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "--bg-pty-host".into()],
            env: vec![("CLAUDE_JOB_DIR".into(), "/cfg/jobs/job_real".into())],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        400,
        FakeProc {
            parent: Some(30),
            stem: "ghostex-mcp".into(),
            path: None,
            args: vec!["ghostex-mcp".into(), "connectors".into(), "mcp".into()],
            env: vec![],
            alive: true,
            proc_start: None,
        },
    );
    assert_eq!(
        detect_hosted_context_in(&inspector, &[]),
        HostedContext::DaemonJob {
            config_dir: PathBuf::from("/cfg"),
            job: "job_real".into(),
        }
    );
}

#[test]
fn hook_resolution_picks_newest_ghostex_pane_during_handover_and_with_outside_viewer() {
    let cfg = temp_claude_dir("hook-handover");
    fs::write(
        cfg.join("sessions/100.json"),
        json!({
            "pid": 100,
            "kind": "interactive",
            "parkedJobId": "job1",
            "updatedAt": 1_000_000
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        cfg.join("sessions/200.json"),
        json!({
            "pid": 200,
            "kind": "interactive",
            "parkedJobId": "job1",
            "updatedAt": 2_000_000
        })
        .to_string(),
    )
    .unwrap();

    let mut inspector = FakeInspector::new(900);
    add_zmx_pane(&mut inspector, 10, 11, "S1-P1-G1");
    add_zmx_pane(&mut inspector, 20, 21, "S1-P2-G2");
    inspector.add(
        100,
        FakeProc {
            parent: Some(11),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into()],
            env: vec![("GHOSTEX_GLOBAL_SESSION_REF".into(), "S1:P1:G1".into())],
            alive: true,
            proc_start: None,
        },
    );
    inspector.add(
        200,
        FakeProc {
            parent: Some(21),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into()],
            env: vec![
                ("GHOSTEX_GLOBAL_SESSION_REF".into(), "S1:P2:G2".into()),
                (
                    "GHOSTEX_GXSERVER_BASE_URL".into(),
                    "http://127.0.0.1:58999".into(),
                ),
            ],
            alive: true,
            proc_start: None,
        },
    );
    // Also attach an outside-Ghostex terminal with an even newer start time.
    inspector.add(
        300,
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
    inspector.set_started_at_ms(300, 9_000_000);

    // Strict connector resolution refuses as Ambiguous (2 Ghostex chats + 1 outside terminal).
    assert!(matches!(
        resolve_job_session_in(&inspector, &cfg, "job1"),
        DaemonResolution::Ambiguous {
            viewer_count: 3,
            ..
        }
    ));

    // Hook resolution ignores outside terminals and picks the newest Ghostex pane (S1:P2:G2).
    let hook_target = resolve_job_session_for_hook_in(&inspector, &cfg, "job1")
        .expect("hook resolution should pick newest Ghostex pane");
    assert_eq!(hook_target.global_ref(), "S1:P2:G2");
    assert_eq!(
        hook_target.base_url.as_deref(),
        Some("http://127.0.0.1:58999")
    );

    // When a still-newer `claude attach` opens inside a third Ghostex pane, hooks pick it too.
    add_zmx_pane(&mut inspector, 30, 31, "S1-P3-G3");
    inspector.add(
        350,
        FakeProc {
            parent: Some(31),
            stem: "claude".into(),
            path: None,
            args: vec!["claude".into(), "attach".into(), "job1".into()],
            env: vec![
                ("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string()),
                ("GHOSTEX_GLOBAL_SESSION_REF".into(), "S1:P3:G3".into()),
            ],
            alive: true,
            proc_start: None,
        },
    );
    inspector.set_started_at_ms(350, 3_000_000);
    let hook_target = resolve_job_session_for_hook_in(&inspector, &cfg, "job1")
        .expect("hook resolution should pick newest attach client");
    assert_eq!(hook_target.global_ref(), "S1:P3:G3");

    fs::remove_dir_all(&cfg).unwrap();
}

#[test]
fn sessions_dir_stamp_detects_added_changed_and_removed_session_files() {
    let cfg = temp_claude_dir("stamp");
    let s0 = sessions_dir_stamp(&cfg);
    assert!(s0.is_some());

    let p = cfg.join("sessions/42.json");
    fs::write(&p, r#"{"pid":42,"kind":"bg","unwatched":true}"#).unwrap();
    let s1 = sessions_dir_stamp(&cfg);
    assert_ne!(s0, s1);

    // Same contents unchanged -> same stamp.
    assert_eq!(s1, sessions_dir_stamp(&cfg));

    // Mutating file (e.g. removing "unwatched":true when a chat attaches) changes stamp.
    fs::write(&p, r#"{"pid":42,"kind":"bg"}"#).unwrap();
    let s2 = sessions_dir_stamp(&cfg);
    assert_ne!(s1, s2);

    fs::remove_file(&p).unwrap();
    let s3 = sessions_dir_stamp(&cfg);
    assert_ne!(s2, s3);

    fs::remove_dir_all(&cfg).unwrap();
}

#[test]
fn viewer_still_alive_tracks_current_process_and_rejects_mismatched_start() {
    let pid = std::process::id();
    let start = process_started_at_ms(pid);
    assert!(viewer_still_alive(pid, start));
    if let Some(ms) = start {
        assert!(!viewer_still_alive(pid, Some(ms - 10_000)));
    }
    assert!(!viewer_still_alive(0, None));
}
