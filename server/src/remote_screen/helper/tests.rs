use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use ghostex_gx_protocol::remote_screen::RemoteScreenAccessLevel;
use tokio::sync::watch;

use super::{
    idle_lock::{reap_idle_leases_at, ViewerStartGuard, PENDING_IDLE_LOCK},
    launch::{helper_file_transfers_and_sound, HELPER_PATH_VARIABLE},
    session::{Capture, CaptureScope, LaunchSpec, RunningHelper, ViewerLease},
    *,
};

fn make_session_with_leases(leases: Vec<ViewerLease>, holder: Option<&str>) -> RunningHelper {
    let session = RunningHelper {
        session_id: 1,
        sharing_epoch: 0,
        paths: crate::paths::get_gxserver_paths(Some(std::env::temp_dir())),
        capture: None,
        capture_read_only: false,
        last_viewer: Instant::now(),
        viewer_waiting: false,
        started_at_ms: 1000,
        display: None,
        max_pixels: None,
        scope: None,
        window_id: None,
        window_scope_locked: false,
        problems: Vec::new(),
        leases,
        control_holder_lease_id: holder.map(str::to_string),
        had_control_viewer: holder.is_some(),
        agent_last_used: None,
        // Default true in synthetic lease tests so parallel test drops don't clobber global
        // `SESSION_MUTED`; the preserve_session_state test explicitly exercises both true and false.
        preserve_session_state: true,
        clipboard_setting: None,
        file_transfers_enabled: true,
        sound_enabled: true,
        mic_enabled: false,
        idle_timeout: Duration::from_secs(90),
    };
    session.broadcast_signals();
    session
}

fn make_lease(
    lease_id: &str,
    ticket: &str,
    device_id: &str,
    access: RemoteScreenAccessLevel,
    last_activity: Instant,
) -> ViewerLease {
    let (signal_tx, _) = watch::channel(LeaseSignal {
        active: true,
        granted_control: access.allows_control(),
        has_control: false,
        clipboard_enabled: false,
        file_transfer_enabled: false,
        sound_enabled: false,
        mic_enabled: false,
        window_scope_locked: false,
    });
    ViewerLease {
        lease_id: lease_id.into(),
        ticket: ticket.into(),
        device_id: Some(device_id.into()),
        device_name: format!("Device {device_id}"),
        granted_access_level: access,
        is_device_principal: true,
        started_at_ms: 1000,
        last_activity,
        last_activity_ms: 1000,
        signal_tx,
    }
}

#[test]
fn exclusive_control_and_signal_transitions() {
    let now = Instant::now();
    let l1 = make_lease("l1", "t1", "d1", RemoteScreenAccessLevel::Control, now);
    let l2 = make_lease("l2", "t2", "d2", RemoteScreenAccessLevel::Control, now);
    let rx1 = l1.signal_tx.subscribe();
    let rx2 = l2.signal_tx.subscribe();
    let mut session = make_session_with_leases(vec![l1, l2], Some("l1"));

    assert!(rx1.borrow().has_control);
    assert!(!rx2.borrow().has_control);
    assert_eq!(
        session.snapshot().control_holder_lease_id.as_deref(),
        Some("l1")
    );

    // Removing holder clears control without auto-promoting l2.
    session.remove_lease_at(0);
    session.broadcast_signals();
    assert!(!rx1.borrow().active);
    assert!(!rx1.borrow().has_control);
    assert!(rx2.borrow().active);
    assert!(!rx2.borrow().has_control);
    assert_eq!(session.snapshot().control_holder_lease_id, None);
    assert!(session.snapshot().view_only);
}

#[test]
fn idle_reap_only_expires_stale_leases_and_marks_empty() {
    let now = Instant::now();
    let stale = now - Duration::from_secs(120);
    let fresh = now - Duration::from_secs(10);
    let l1 = make_lease("l1", "t1", "d1", RemoteScreenAccessLevel::Control, stale);
    let l2 = make_lease("l2", "t2", "d2", RemoteScreenAccessLevel::View, fresh);
    let rx1 = l1.signal_tx.subscribe();
    let rx2 = l2.signal_tx.subscribe();

    // Dummy child-present simulation: capture must be Some for reap_expired_at to run.
    // We test with a short-lived harmless process (`true` would exit; `sleep 5` stays alive
    // and Drop kills it cleanly when session drops).
    let child = std::process::Command::new("/bin/sleep")
        .arg("5")
        .spawn()
        .unwrap();
    let mut session = make_session_with_leases(vec![l1, l2], Some("l1"));
    session.capture = Some(Capture {
        child,
        target: HelperTarget {
            port: 1,
            password: "x".into(),
        },
    });

    let (expired, viewers_ended, empty) = session.reap_expired_at(now, Duration::from_secs(90));
    assert_eq!(expired, 1);
    assert!(!viewers_ended);
    assert!(!empty);
    assert!(!rx1.borrow().active);
    assert!(rx2.borrow().active);
    assert_eq!(session.leases.len(), 1);
    assert_eq!(session.control_holder_lease_id, None);

    // Advance time past idle timeout for l2 as well.
    let later = now + Duration::from_secs(95);
    let (expired2, viewers_ended2, empty2) =
        session.reap_expired_at(later, Duration::from_secs(90));
    assert_eq!(expired2, 1);
    assert!(viewers_ended2);
    assert!(empty2);
    assert!(!rx2.borrow().active);
}

#[test]
fn device_cannot_replace_another_device_or_owner_lease() {
    let now = Instant::now();
    let phone1 = make_lease(
        "l-p1",
        "t1",
        "phone-1",
        RemoteScreenAccessLevel::Control,
        now,
    );
    let mut owner = make_lease(
        "l-own",
        "t2",
        "phone-2",
        RemoteScreenAccessLevel::Control,
        now,
    );
    owner.is_device_principal = false;

    // Phone-2 passing phone-1's leaseId cannot replace phone-1.
    assert!(!phone1.is_replaceable_by(true, Some("phone-2"), Some("l-p1")));
    // Phone-2 cannot replace a non-device (Owner) lease even with a colliding device_id.
    assert!(!owner.is_replaceable_by(true, Some("phone-2"), Some("l-own")));
    // Phone-1 CAN replace its own lease.
    assert!(phone1.is_replaceable_by(true, Some("phone-1"), None));
    // Owner CAN replace a specific lease by id.
    assert!(owner.is_replaceable_by(false, None, Some("l-own")));
}

#[test]
fn session_mic_mute_blocks_signal_without_changing_mic_setting() {
    let _guard = super::super::mic::SESSION_MUTE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    super::super::mic::reset_session_mute();
    let now = Instant::now();
    let l1 = make_lease("l1", "t1", "d1", RemoteScreenAccessLevel::Control, now);
    let l2 = make_lease("l2", "t2", "d2", RemoteScreenAccessLevel::View, now);
    let rx1 = l1.signal_tx.subscribe();
    let rx2 = l2.signal_tx.subscribe();
    let mut session = make_session_with_leases(vec![l1, l2], Some("l1"));
    session.mic_enabled = true;
    session.broadcast_signals();

    assert!(rx1.borrow().mic_enabled);
    assert!(!rx2.borrow().mic_enabled);

    super::super::mic::set_session_muted(true);
    session.broadcast_signals();
    assert!(!rx1.borrow().mic_enabled);
    assert!(!rx2.borrow().mic_enabled);
    assert!(session.mic_enabled);

    super::super::mic::reset_session_mute();
    session.broadcast_signals();
    assert!(rx1.borrow().mic_enabled);
    assert!(!rx2.borrow().mic_enabled);
}

#[test]
fn only_a_person_asks_the_helper_to_wake_the_display() {
    let person = LaunchSpec {
        viewer_name: Some("Phone".into()),
        file_transfers: true,
        sound: true,
        scope: CaptureScope::default(),
        for_person: true,
    };
    assert_eq!(
        super::launch::wake_display_flag(&person),
        Some("--ghostex-wake-display=true")
    );
    let agent = LaunchSpec {
        viewer_name: Some("Agent".into()),
        file_transfers: false,
        sound: false,
        scope: CaptureScope::default(),
        for_person: false,
    };
    assert_eq!(super::launch::wake_display_flag(&agent), None);
}

#[test]
fn only_the_mac_helper_is_said_to_open_displays_by_id() {
    assert!(super::launch::helper_opens_displays_by_id("macos"));
    assert!(!super::launch::helper_opens_displays_by_id("linux"));
    assert!(!super::launch::helper_opens_displays_by_id("windows"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_display_id_reaches_the_mac_helper_as_an_id_not_an_index() {
    assert_eq!(super::launch::display_flag("1"), "--display=id:1");
    assert_eq!(super::launch::display_flag("302"), "--display=id:302");
    assert_eq!(super::launch::display_flag(":1"), "--display=:1");
}

#[test]
fn view_only_helper_disables_files_and_sound_and_lease_signals() {
    let spec = LaunchSpec {
        viewer_name: Some("Phone".into()),
        file_transfers: true,
        sound: true,
        scope: CaptureScope::default(),
        for_person: true,
    };
    assert_eq!(
        helper_file_transfers_and_sound(&spec, true),
        ("none", false)
    );
    assert_eq!(
        helper_file_transfers_and_sound(&spec, false),
        ("upload,download", true)
    );

    let now = Instant::now();
    let view_lease = make_lease("lv", "tv", "dv", RemoteScreenAccessLevel::View, now);
    let mut computer_lease = make_lease("lc", "tc", "dc", RemoteScreenAccessLevel::Control, now);
    computer_lease.is_device_principal = false;
    let phone_ctrl = make_lease("lp", "tp", "dp", RemoteScreenAccessLevel::Control, now);
    let rx_view = view_lease.signal_tx.subscribe();
    let rx_comp = computer_lease.signal_tx.subscribe();
    let rx_phone = phone_ctrl.signal_tx.subscribe();
    let mut session =
        make_session_with_leases(vec![view_lease, computer_lease, phone_ctrl], Some("lc"));
    session.clipboard_setting = None;
    session.broadcast_signals();

    // View-only grant gets no files, no sound, no clipboard, no mic.
    let sv = *rx_view.borrow();
    assert!(!sv.granted_control);
    assert!(!sv.file_transfer_enabled);
    assert!(!sv.sound_enabled);
    assert!(!sv.clipboard_enabled);
    assert!(!sv.mic_enabled);

    // Unset remoteScreenClipboard keeps clipboard ON for computer controller,
    // OFF for phone controller.
    assert!(rx_comp.borrow().clipboard_enabled);
    session.control_holder_lease_id = Some("lp".into());
    session.broadcast_signals();
    assert!(!rx_phone.borrow().clipboard_enabled);
    assert!(!rx_comp.borrow().clipboard_enabled);
}

#[test]
fn agent_warm_session_never_holds_control_or_locks_on_idle() {
    let now = Instant::now();
    let child = std::process::Command::new("/bin/sleep")
        .arg("5")
        .spawn()
        .unwrap();
    let mut session = make_session_with_leases(vec![], None);
    session.capture = Some(Capture {
        child,
        target: HelperTarget {
            port: 1,
            password: "x".into(),
        },
    });
    session.agent_last_used = Some(now);

    assert!(session.snapshot().viewers.is_empty());
    assert_eq!(session.snapshot().control_holder_lease_id, None);
    assert!(!session.had_control_viewer);

    // Fresh agent activity keeps the helper alive.
    let (expired, viewers_ended, empty) =
        session.reap_expired_at(now + Duration::from_secs(30), Duration::from_secs(90));
    assert_eq!(expired, 0);
    assert!(!viewers_ended);
    assert!(!empty);

    // Idle expiry shuts the helper down without ever setting `had_control_viewer`.
    let (expired2, viewers_ended2, empty2) =
        session.reap_expired_at(now + Duration::from_secs(95), Duration::from_secs(90));
    assert_eq!(expired2, 0);
    assert!(!viewers_ended2);
    assert!(empty2);
    assert!(!session.had_control_viewer);
}

#[test]
fn control_phone_idle_expiry_signals_viewers_ended_immediately_while_agent_remains_active() {
    let now = Instant::now();
    let child = std::process::Command::new("/bin/sleep")
        .arg("5")
        .spawn()
        .unwrap();
    let phone = make_lease(
        "phone-1",
        "t-phone",
        "dev-phone",
        RemoteScreenAccessLevel::Control,
        now - Duration::from_secs(100),
    );
    let mut session = make_session_with_leases(vec![phone], Some("phone-1"));
    session.capture = Some(Capture {
        child,
        target: HelperTarget {
            port: 1,
            password: "x".into(),
        },
    });
    // Agent is actively using the screen right now (5 s ago).
    session.agent_last_used = Some(now - Duration::from_secs(5));
    assert!(session.had_control_viewer);

    // Phone's lease expires while agent stays active: `viewers_ended` must be true right now
    // even though `now_empty` is false, so lock-on-end locks immediately instead of waiting
    // 90 seconds for the agent to stop.
    let (expired, viewers_ended, now_empty) = session.reap_expired_at(now, Duration::from_secs(90));
    assert_eq!(expired, 1);
    assert!(viewers_ended);
    assert!(!now_empty);
    assert!(session.leases.is_empty());
    assert!(session.had_control_viewer);

    // Consuming `had_control_viewer` (as `reap_idle_leases` does) prevents a second lock when
    // the agent later goes idle.
    session.had_control_viewer = false;
    let (expired2, viewers_ended2, now_empty2) =
        session.reap_expired_at(now + Duration::from_secs(95), Duration::from_secs(90));
    assert_eq!(expired2, 0);
    assert!(!viewers_ended2);
    assert!(now_empty2);
    assert!(!session.had_control_viewer);
}

#[test]
fn host_mic_mute_survives_sole_viewer_restart_and_resets_on_genuine_stop() {
    let _lock = super::super::mic::SESSION_MUTE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    super::super::mic::reset_session_mute();
    let now = Instant::now();

    // 1. Active session gets muted by host, then restarts for sole viewer (`preserve_session_state = true`).
    let l1 = make_lease("l1", "t1", "d1", RemoteScreenAccessLevel::Control, now);
    let mut prev = make_session_with_leases(vec![l1], Some("l1"));
    prev.mic_enabled = true;
    super::super::mic::set_session_muted(true);
    prev.preserve_session_state = true;
    drop(prev);

    assert!(
        super::super::mic::session_muted(),
        "RestartForSoleViewer drop must preserve session-only host mute"
    );

    // 2. Replacement session inherits host mute on initial signal and broadcasts mic_enabled=false.
    let l2 = make_lease("l2", "t2", "d1", RemoteScreenAccessLevel::Control, now);
    let rx2 = l2.signal_tx.subscribe();
    let mut next = make_session_with_leases(vec![l2], Some("l2"));
    next.mic_enabled = true;
    next.broadcast_signals();
    assert!(
        !rx2.borrow().mic_enabled,
        "reconnected sole viewer must stay muted until computer unmutes"
    );

    // 3. When sharing genuinely ends (`preserve_session_state = false`), session mute clears automatically.
    next.preserve_session_state = false;
    drop(next);
    assert!(
        !super::super::mic::session_muted(),
        "genuine session end must clear session-only host mute"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn agent_upgrade_preserves_window_scope_display_and_max_pixels() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let log_file = temp.path().join("launches.jsonl");
    if std::env::var_os("GX_TEST_AGENT_UPGRADE_CHILD").is_none() {
        let stub = temp.path().join("fake-screen-upgrade");
        std::fs::write(
            &stub,
            r#"#!/usr/bin/python3
import http.server, json, os, sys
port = int(next(a.split('=')[1] for a in sys.argv if a.startswith('--port=')))
with open(os.environ['GX_TEST_LAUNCH_LOG'], 'a') as f:
    f.write(json.dumps(sys.argv[1:]) + '\n')
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
http.server.HTTPServer(('127.0.0.1', port), H).serve_forever()
"#,
        )
        .unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
                .env("GHOSTEX_HOME", temp.path())
                .env(HELPER_PATH_VARIABLE, &stub)
                .env("GX_TEST_LAUNCH_LOG", &log_file)
                .env("GX_TEST_AGENT_UPGRADE_CHILD", "1")
                .arg("--exact")
                .arg("remote_screen::helper::lease_tests::agent_upgrade_preserves_window_scope_display_and_max_pixels")
                .arg("--nocapture")
                .output()
                .unwrap();
        assert!(
            out.status.success(),
            "child test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }

    let paths = crate::paths::get_gxserver_paths(Some(
        std::env::var_os("GHOSTEX_HOME").map(PathBuf::from).unwrap(),
    ));
    let launch_log = PathBuf::from(std::env::var_os("GX_TEST_LAUNCH_LOG").unwrap());
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&paths),
        r#"{"remoteScreenEnabled":true,"remoteScreenSound":true,"remoteScreenFileTransfer":true}"#,
    )
    .unwrap();

    let read_launches = || -> Vec<Vec<String>> {
        std::fs::read_to_string(&launch_log)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    };

    // Case A: view-only viewer locked to a single window + max_pixels; agent triggers writable upgrade.
    let join = start_viewer(
        &paths,
        StartOptions {
            granted_access_level: RemoteScreenAccessLevel::View,
            want_control: false,
            take_control: false,
            is_device_principal: true,
            file_transfers: true,
            sound: true,
            clipboard_setting: Some(false),
            mic: false,
            idle_timeout: Duration::from_secs(90),
            display: None,
            window_id: Some(77),
            lock_window_scope: true,
            max_pixels: Some(1_280_000),
            viewer_device_id: Some("phone-window".into()),
            viewer_name: Some("Phone".into()),
            replace_lease_id: None,
        },
        None,
        0,
    )
    .await
    .unwrap();
    assert!(resolve_ticket(&join.ticket).is_some());

    let launches_before = read_launches();
    assert_eq!(launches_before.len(), 1);
    assert!(launches_before[0].contains(&"--read-only=true".to_string()));
    assert!(launches_before[0].contains(&"--window=77".to_string()));
    assert!(launches_before[0].contains(&"--allow-display-switch=false".to_string()));
    assert!(launches_before[0].contains(&"--ghostex-sound=false".to_string()));
    assert!(launches_before[0].contains(&"--max-capture-pixels=1280000".to_string()));

    // Agent asks for a writable helper (e.g. /api/remoteScreenInput).
    ensure_for_agent(&paths, Duration::from_secs(90), false, None)
        .await
        .unwrap();

    let launches_after = read_launches();
    assert_eq!(launches_after.len(), 2);
    let upgraded = &launches_after[1];
    assert!(
        upgraded.contains(&"--read-only=false".to_string()),
        "expected writable upgrade, got {upgraded:?}"
    );
    assert!(
        upgraded.contains(&"--window=77".to_string()),
        "agent upgrade dropped single-window scope: {upgraded:?}"
    );
    assert!(
        upgraded.contains(&"--allow-display-switch=false".to_string()),
        "agent upgrade dropped window scope lock: {upgraded:?}"
    );
    assert!(
        upgraded.contains(&"--ghostex-sound=false".to_string()),
        "locked single-window upgrade must keep host sound off: {upgraded:?}"
    );
    assert!(
        upgraded.contains(&"--max-capture-pixels=1280000".to_string()),
        "agent upgrade dropped max_pixels: {upgraded:?}"
    );
    let snap = current().unwrap();
    assert_eq!(snap.window_id, Some(77));
    assert!(snap.window_scope_locked);
    assert!(resolve_ticket(&join.ticket).is_some());
    assert!(stop());

    // Case B: display-scoped view-only viewer upgraded by agent keeps display + max_pixels.
    let join_disp = start_viewer(
        &paths,
        StartOptions {
            granted_access_level: RemoteScreenAccessLevel::View,
            want_control: false,
            take_control: false,
            is_device_principal: true,
            file_transfers: true,
            sound: true,
            clipboard_setting: Some(false),
            mic: false,
            idle_timeout: Duration::from_secs(90),
            display: Some("2".into()),
            window_id: None,
            lock_window_scope: false,
            max_pixels: Some(2_073_600),
            viewer_device_id: Some("phone-disp".into()),
            viewer_name: Some("Phone".into()),
            replace_lease_id: None,
        },
        None,
        0,
    )
    .await
    .unwrap();
    ensure_for_agent(&paths, Duration::from_secs(90), false, None)
        .await
        .unwrap();
    let launches_disp = read_launches();
    assert_eq!(launches_disp.len(), 4);
    let upgraded_disp = &launches_disp[3];
    assert!(upgraded_disp.contains(&"--read-only=false".to_string()));
    // The id reaches a Mac helper as `--display=id:2` (launch.rs `display_flag`).
    assert!(
        upgraded_disp.contains(&super::launch::display_flag("2")),
        "agent upgrade dropped display scope: {upgraded_disp:?}"
    );
    assert!(
        upgraded_disp.contains(&"--max-capture-pixels=2073600".to_string()),
        "agent upgrade dropped display max_pixels: {upgraded_disp:?}"
    );
    assert!(resolve_ticket(&join_disp.ticket).is_some());
    assert!(stop());
}

#[cfg(unix)]
#[test]
fn lock_pending_never_misses_lock_while_agent_works() {
    // Isolated child process so global `RUNNING` and `PENDING_IDLE_LOCK` never race other tests.
    // Never invokes real OS locking: only verifies `reap_idle_leases_at` + `take_pending_idle_lock`.
    if std::env::var_os("GX_TEST_LOCK_MATRIX_CHILD").is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
                .env("GX_TEST_LOCK_MATRIX_CHILD", "1")
                .arg("--exact")
                .arg("remote_screen::helper::lease_tests::lock_pending_never_misses_lock_while_agent_works")
                .arg("--nocapture")
                .output()
                .unwrap();
        assert!(
            out.status.success(),
            "child matrix test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        eprint!("{}", String::from_utf8_lossy(&out.stderr));
        return;
    }

    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&paths),
        r#"{"remoteScreenEnabled":true,"remoteScreenLockOnEnd":true}"#,
    )
    .unwrap();

    let mut reusable_capture = Some(Capture {
        child: std::process::Command::new("/bin/sleep")
            .arg("60")
            .spawn()
            .unwrap(),
        target: HelperTarget {
            port: 1,
            password: "x".into(),
        },
    });
    let mut play =
        |every_ms: u64, tick_phase: u64, agent_phase: u64, agent_for: u64| -> Option<u64> {
            let idle = Duration::from_secs(90);
            let t0 = Instant::now();
            let capture = reusable_capture.take().unwrap_or_else(|| Capture {
                child: std::process::Command::new("/bin/sleep")
                    .arg("60")
                    .spawn()
                    .unwrap(),
                target: HelperTarget {
                    port: 1,
                    password: "x".into(),
                },
            });
            let phone = make_lease(
                "phone",
                "t-phone",
                "dev-phone",
                RemoteScreenAccessLevel::Control,
                t0,
            );
            let mut session = make_session_with_leases(vec![phone], Some("phone"));
            session.paths = paths.clone();
            session.sharing_epoch = 0;
            session.capture = Some(capture);
            session.agent_last_used = Some(t0);
            PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
            *running() = Some(session);

            let (mut tick, mut agent) = (tick_phase, agent_phase);
            let mut locked_at = None;
            while tick < agent_for + 200_000 {
                let agent_next = every_ms > 0 && agent <= tick && agent < agent_for;
                let t = if agent_next { agent } else { tick };
                let now = t0 + Duration::from_millis(t);
                if agent_next {
                    // ensure_for_agent calls reap_idle_leases and discards ReapOutcome.
                    let _ = reap_idle_leases_at(now, idle);
                    if let Some(s) = running().as_mut() {
                        s.agent_last_used = Some(now);
                    }
                    agent += every_ms;
                } else {
                    // watch.rs runs every 3 s and is the sole consumer of PENDING_IDLE_LOCK.
                    let _ = reap_idle_leases_at(now, idle);
                    if take_pending_idle_lock() {
                        locked_at = Some(t);
                        break;
                    }
                    tick += 3_000;
                }
            }
            if let Some(mut s) = running().take() {
                reusable_capture = s.capture.take();
            }
            PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
            locked_at
        };

    for every in [0u64, 1_000, 2_000, 5_000, 10_000, 30_000] {
        let (mut never, mut latest) = (0u32, 0u64);
        for tp in (0..3_000).step_by(100) {
            for ap in (0..every.max(1)).step_by((every / 30).max(1) as usize) {
                match play(every, tp, ap, 300_000) {
                    None => never += 1,
                    Some(t) => latest = latest.max(t),
                }
            }
        }
        assert_eq!(never, 0, "missed lock for agent interval {every} ms");
        assert!(
            latest <= 93_000,
            "lock delayed past 93 s for {every} ms: {latest} ms"
        );
    }

    // Returning viewer before watch ticks cancels the pending lock and preserves
    // `had_control_viewer = true` even when returning view-only.
    let t0 = Instant::now();
    let child = std::process::Command::new("/bin/sleep")
        .arg("5")
        .spawn()
        .unwrap();
    let phone = make_lease(
        "phone-old",
        "t-old",
        "dev-phone",
        RemoteScreenAccessLevel::Control,
        t0,
    );
    let mut session = make_session_with_leases(vec![phone], Some("phone-old"));
    session.paths = paths.clone();
    session.sharing_epoch = 0;
    session.capture = Some(Capture {
        child,
        target: HelperTarget {
            port: 1,
            password: "x".into(),
        },
    });
    session.agent_last_used = Some(t0 + Duration::from_secs(88));
    PENDING_IDLE_LOCK.store(false, Ordering::SeqCst);
    *running() = Some(session);

    // Agent reaps the expired phone lease at 91 s -> latches PENDING_IDLE_LOCK.
    let _ = reap_idle_leases_at(t0 + Duration::from_secs(91), Duration::from_secs(90));
    assert!(PENDING_IDLE_LOCK.load(Ordering::SeqCst));

    // A view-only viewer reconnects at 92 s before watch ticks.
    let returning = make_lease(
        "phone-back",
        "t-back",
        "dev-phone",
        RemoteScreenAccessLevel::View,
        t0 + Duration::from_secs(92),
    );
    running().as_mut().unwrap().leases.push(returning);

    // watch ticks at 93 s -> cancels immediate lock because viewer is back, AND restores
    // `had_control_viewer = true` on the active session.
    assert!(!take_pending_idle_lock());
    assert!(running().as_ref().unwrap().had_control_viewer);

    // Once the returning viewer also goes idle at 183 s, PENDING_IDLE_LOCK latches again and
    // watch locks immediately.
    let _ = reap_idle_leases_at(t0 + Duration::from_secs(183), Duration::from_secs(90));
    assert!(take_pending_idle_lock());
    assert!(!take_pending_idle_lock());
    *running() = None;
}

#[cfg(unix)]
#[test]
fn refused_settings_or_offs_read_never_drops_live_session() {
    use std::os::unix::fs::PermissionsExt as _;

    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
    std::fs::create_dir_all(&paths.app_config_dir).unwrap();
    std::fs::create_dir_all(&paths.app_state_dir).unwrap();
    let settings_path = crate::shared_settings_file::shared_settings_path(&paths);
    ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#).unwrap();
    ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":false}"#)
        .unwrap();
    ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#).unwrap();
    let epoch = super::super::approvals::generation(&paths);
    assert_eq!(epoch, 1);

    let now = Instant::now();
    let lease = make_lease("l1", "t1", "d1", RemoteScreenAccessLevel::Control, now);
    let mut session = make_session_with_leases(vec![lease], Some("l1"));
    session.paths = paths.clone();
    session.sharing_epoch = epoch;
    let mut guard = Some(session);

    // Unreadable settings file -> must NOT drop live session.
    std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let pruned_settings = prune_stale_epoch_locked(&mut guard);
    std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(!pruned_settings);
    assert!(guard.is_some());

    // Unreadable `.offs` counter -> must NOT drop live session during a brief hiccup.
    let offs_path = paths
        .app_config_dir
        .join("native-sidebar-settings.json.offs");
    std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let pruned_offs = prune_stale_epoch_locked(&mut guard);
    assert!(!pruned_offs);
    assert!(guard.is_some());

    // When BOTH files stay unreadable past the 10 s grace limit, prune MUST fail closed so
    // the off switch always wins.
    std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
    super::super::approvals::backdate_unreadable_streak_for_test(
        &paths,
        super::super::approvals::UNREADABLE_SHARING_GRACE,
    );
    let pruned_after_grace = prune_stale_epoch_locked(&mut guard);
    std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(pruned_after_grace);
    assert!(guard.is_none());

    // Re-open at epoch 1 and verify real off/on cycle (epoch 1 -> 2) prunes immediately.
    let lease2 = make_lease("l2", "t2", "d1", RemoteScreenAccessLevel::Control, now);
    let mut session2 = make_session_with_leases(vec![lease2], Some("l2"));
    session2.paths = paths.clone();
    session2.sharing_epoch = epoch;
    let mut guard = Some(session2);
    ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":false}"#)
        .unwrap();
    ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#).unwrap();
    assert!(prune_stale_epoch_locked(&mut guard));
    assert!(guard.is_none());
}

#[tokio::test]
async fn pending_idle_lock_waits_for_returning_viewer_launch_and_locks_if_launch_fails() {
    if std::env::var_os("GX_TEST_PENDING_WAIT_CHILD").is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
                .env("GX_TEST_PENDING_WAIT_CHILD", "1")
                .arg("--exact")
                .arg("remote_screen::helper::lease_tests::pending_idle_lock_waits_for_returning_viewer_launch_and_locks_if_launch_fails")
                .output()
                .unwrap();
        assert!(
            out.status.success(),
            "child wait test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }

    // Case A: controlling phone timed out (`PENDING_IDLE_LOCK = true`), a returning viewer
    // enters `start_viewer` and is mid-`launch()`. The watcher MUST wait instead of
    // locking mid-launch, and once the viewer installs its lease (even view-only), cancel the
    // immediate lock while preserving `had_control_viewer = true`.
    *running() = None;
    PENDING_IDLE_LOCK.store(true, Ordering::SeqCst);
    let start_guard = ViewerStartGuard::enter();

    let watcher = tokio::spawn(wait_for_viewer_starts_and_take_pending_idle_lock());
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(
        !watcher.is_finished(),
        "watcher must wait while a returning viewer is still starting"
    );

    {
        let mut guard = running();
        let carried = PENDING_IDLE_LOCK.swap(false, Ordering::SeqCst);
        assert!(carried);
        let lease = make_lease(
            "phone-returning",
            "t-ret",
            "dev-phone",
            RemoteScreenAccessLevel::View,
            Instant::now(),
        );
        let mut session = make_session_with_leases(vec![lease], None);
        session.had_control_viewer = carried;
        *guard = Some(session);
    }
    drop(start_guard);

    let locked = tokio::time::timeout(Duration::from_secs(2), watcher)
        .await
        .expect("watcher should wake promptly after start finishes")
        .unwrap();
    assert!(
        !locked,
        "returning viewer must not get locked out while its helper finishes starting"
    );
    assert!(
        running().as_ref().unwrap().had_control_viewer,
        "postponed lock must stay remembered on the returning viewer's session"
    );

    // Case B: returning viewer enters start, watcher waits, then launch FAILS without
    // installing a session -> watcher wakes immediately and locks.
    *running() = None;
    PENDING_IDLE_LOCK.store(true, Ordering::SeqCst);
    let failing_guard = ViewerStartGuard::enter();
    let watcher = tokio::spawn(wait_for_viewer_starts_and_take_pending_idle_lock());
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(!watcher.is_finished());

    drop(failing_guard);
    let locked = tokio::time::timeout(Duration::from_secs(2), watcher)
        .await
        .expect("watcher should wake promptly after failed start")
        .unwrap();
    assert!(
        locked,
        "failed returning start must still trigger pending lock"
    );
    assert!(
        !take_pending_idle_lock(),
        "pending lock must be consumed once"
    );

    // Case C: two devices keep overlapping failed starts so `VIEWER_STARTS_IN_FLIGHT` never
    // reaches 0 -> capped wait MUST still trigger the lock once the cap elapses instead of
    // waiting indefinitely.
    *running() = None;
    PENDING_IDLE_LOCK.store(true, Ordering::SeqCst);
    let stop_retry = std::sync::Arc::new(AtomicBool::new(false));
    let stop_retry_bg = stop_retry.clone();
    let retrier = tokio::spawn(async move {
        let mut g1 = Some(ViewerStartGuard::enter());
        let mut g2 = Some(ViewerStartGuard::enter());
        while !stop_retry_bg.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(30)).await;
            drop(g1.take());
            g1 = Some(ViewerStartGuard::enter());
            tokio::time::sleep(Duration::from_millis(30)).await;
            drop(g2.take());
            g2 = Some(ViewerStartGuard::enter());
        }
        drop(g1);
        drop(g2);
    });
    tokio::time::sleep(Duration::from_millis(20)).await;

    let started_at = Instant::now();
    let locked = tokio::time::timeout(
        Duration::from_secs(2),
        wait_capped_for_viewer_starts_and_take_pending_idle_lock(Duration::from_millis(200)),
    )
    .await
    .expect("capped wait must enforce pending lock despite overlapping retries");
    let elapsed = started_at.elapsed();
    stop_retry.store(true, Ordering::Relaxed);
    let _ = retrier.await;

    assert!(
        locked,
        "overlapping retries must not hold off the lock past cap"
    );
    assert!(
        elapsed >= Duration::from_millis(180) && elapsed < Duration::from_secs(1),
        "lock should fire right around the cap, got {elapsed:?}"
    );
}
