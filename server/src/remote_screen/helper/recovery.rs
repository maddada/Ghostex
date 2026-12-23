//! CDXC:RemoteScreen 2026-12-20 DECISION: "had to disconnect ... then do accessibility".
//! Keep the approved viewer's ticket while macOS changes grants. The viewer retries its
//! socket every second. Only start a fresh capture for a viewer that is still there.
use std::time::{Duration, Instant};

use ghostex_gx_protocol::remote_screen::RemoteScreenStopReason;

use super::*;
use crate::{
    paths::GxserverPaths,
    remote_screen::{
        diagnose::{Problem, NEEDS_ACCESSIBILITY, NEEDS_SCREEN_RECORDING},
        permissions::Permissions,
    },
};

const VIEWER_TIMEOUT: Duration = Duration::from_secs(30);

fn notice(now: Permissions) -> Option<&'static str> {
    use ghostex_gx_protocol::remote_screen::ScreenPermission;
    now.next_missing().map(|permission| match permission {
        ScreenPermission::Recording => NEEDS_SCREEN_RECORDING,
        ScreenPermission::Accessibility => NEEDS_ACCESSIBILITY,
    })
}

impl RunningHelper {
    fn permission_notice(&self) -> Option<&'static str> {
        self.problems
            .iter()
            .find(|p| matches!(p.code, NEEDS_SCREEN_RECORDING | NEEDS_ACCESSIBILITY))
            .map(|p| p.code)
    }

    pub(super) fn update_notice(&mut self, now: Permissions) {
        self.problems
            .retain(|p| !matches!(p.code, NEEDS_SCREEN_RECORDING | NEEDS_ACCESSIBILITY));
        let Some(code) = notice(now) else { return };
        let name = crate::connected_computers::this_computer_name();
        let rows = ghostex_gx_protocol::remote_screen::macos_privacy_names(
            crate::remote_screen::gate::macos_major(),
        );
        let (title, pane) = if now.screen_recording {
            (
                format!("You can watch {name} but not control it."),
                rows.accessibility,
            )
        } else {
            (format!("Waiting for {name}"), rows.screen_recording)
        };
        self.problems.insert(0, Problem {
            code, blocking: false, title,
            steps: format!("On {name}, drag GhostexScreen into {pane}. Reopen the guide in Ghostex Settings > Devices > Remote screen. This screen resumes automatically."),
            details: String::new()
        });
    }
}

/// The loading page and the socket both come through the ticket-protected proxy.
pub(crate) fn waiting(ticket: &str) -> bool {
    let mut guard = lock_live_session();
    let Some(session) = guard
        .as_mut()
        .filter(|s| s.capture.is_none() && s.has_ticket(ticket))
    else {
        return false;
    };
    let now = Instant::now();
    session.last_viewer = now;
    session.viewer_waiting = true;
    if let Some(lease) = session.leases.iter_mut().find(|l| l.matches_ticket(ticket)) {
        lease.last_activity = now;
        lease.last_activity_ms = now_ms();
    }
    true
}

/// Returns (publish changed status, open the guide on the Mac).
pub(crate) async fn refresh(
    paths: &GxserverPaths,
    session_id: u64,
    now: Permissions,
) -> (bool, bool) {
    let _starting = STARTING.lock().await;
    let mut stop_reason = None;
    let (options, read_only, guide) = {
        let mut guard = running();
        let Some(s) = guard.as_mut().filter(|s| s.session_id == session_id) else {
            return (false, false);
        };
        let changed = s.permission_notice() != notice(now);
        // Moving forward to Accessibility belongs to the open guide. Do not bring a
        // dismissed guide back unless another grant was revoked.
        let guide =
            changed && (!now.screen_recording || s.permission_notice().is_none()) && !now.all_on();
        if changed {
            s.update_notice(now);
        }
        if !now.screen_recording && s.capture.take().is_some() {
            s.last_viewer = Instant::now();
            s.viewer_waiting = false;
        }
        if s.capture.is_some() {
            if s.capture_exited() {
                *guard = None;
                stop_reason = Some(RemoteScreenStopReason::HelperExited);
                drop(guard);
                if let Some(reason) = stop_reason {
                    record_stop(reason);
                }
                return (true, false);
            }
            return (changed, guide);
        }
        let sharing_ended = !matches!(
            super::super::approvals::evaluate_live_sharing(paths, Some(s.sharing_epoch)),
            super::super::approvals::LiveSharingVerdict::Allowed(_)
        );
        if s.last_viewer.elapsed() > VIEWER_TIMEOUT || sharing_ended {
            let reason = if sharing_ended {
                RemoteScreenStopReason::SharingDisabled
            } else {
                RemoteScreenStopReason::PermissionRevoked
            };
            *guard = None;
            drop(guard);
            record_stop(reason);
            return (true, false);
        }
        if !now.screen_recording || !s.viewer_waiting {
            return (changed, guide);
        }
        let primary = s.primary_viewer();
        let any_control_grant = s
            .leases
            .iter()
            .any(|l| l.granted_access_level.allows_control());
        let read_only = !any_control_grant;
        let spec = LaunchSpec::from_scope(
            paths,
            s.capture_scope(),
            primary.map(|l| l.device_name.clone()),
            true,
        );
        (spec, read_only, guide)
    };
    let answer = launch(paths, &options, read_only).await;
    {
        let mut guard = running();
        // Stop, revoke and disable can all race launch. Dropping the unclaimed capture
        // kills only that child, and never resurrects a cancelled session.
        if let Some(s) = guard.as_mut().filter(|s| s.session_id == session_id) {
            match answer {
                Ok((capture, problems))
                    if matches!(
                        super::super::approvals::evaluate_live_sharing(
                            paths,
                            Some(s.sharing_epoch)
                        ),
                        super::super::approvals::LiveSharingVerdict::Allowed(_)
                    ) =>
                {
                    s.capture = Some(capture);
                    s.capture_read_only = read_only;
                    s.problems = problems;
                    s.update_notice(now);
                    let resumed = Instant::now();
                    let ts = now_ms();
                    for lease in &mut s.leases {
                        lease.last_activity = resumed;
                        lease.last_activity_ms = ts;
                    }
                    s.broadcast_signals();
                }
                error => {
                    if let Err(err) = error {
                        trail(&format!("could not resume screen: {err:?}"));
                    }
                    *guard = None;
                    stop_reason = Some(RemoteScreenStopReason::HelperExited);
                }
            }
        }
    }
    if let Some(reason) = stop_reason {
        record_stop(reason);
    }
    sync_sound(paths);
    sync_quality(paths);
    sync_mic(paths);
    (true, guide)
}

#[cfg(test)]
mod tests {
    use ghostex_gx_protocol::remote_screen::RemoteScreenAccessLevel;
    use tokio::sync::watch;

    use super::*;

    fn grants(screen_recording: bool, accessibility: bool) -> Permissions {
        Permissions {
            screen_recording,
            accessibility,
        }
    }

    #[test]
    fn neither_then_recording_then_both() {
        assert_eq!(notice(grants(false, false)), Some(NEEDS_SCREEN_RECORDING));
        assert_eq!(notice(grants(true, false)), Some(NEEDS_ACCESSIBILITY));
        assert_eq!(notice(grants(true, true)), None);
    }

    #[test]
    fn accessibility_already_allowed() {
        assert_eq!(notice(grants(false, true)), Some(NEEDS_SCREEN_RECORDING));
        assert_eq!(notice(grants(true, true)), None);
    }

    #[test]
    fn revoke_and_restore_on_one_ticket() {
        let (signal_tx, _) = watch::channel(LeaseSignal {
            active: true,
            granted_control: true,
            has_control: true,
            clipboard_enabled: false,
            file_transfer_enabled: true,
            sound_enabled: true,
            mic_enabled: false,
            window_scope_locked: false,
        });
        let mut session = RunningHelper {
            session_id: 1,
            sharing_epoch: 0,
            paths: crate::paths::get_gxserver_paths(Some(std::env::temp_dir())),
            capture: None,
            capture_read_only: false,
            last_viewer: Instant::now(),
            viewer_waiting: false,
            started_at_ms: 1,
            display: None,
            max_pixels: Some(1080),
            scope: None,
            window_id: None,
            window_scope_locked: false,
            problems: vec![],
            leases: vec![ViewerLease {
                lease_id: "l1".into(),
                ticket: "approved".into(),
                device_id: None,
                device_name: "Phone".into(),
                granted_access_level: RemoteScreenAccessLevel::Control,
                is_device_principal: true,
                started_at_ms: 1,
                last_activity: Instant::now(),
                last_activity_ms: 1,
                signal_tx,
            }],
            control_holder_lease_id: Some("l1".into()),
            had_control_viewer: true,
            agent_last_used: None,
            preserve_session_state: false,
            clipboard_setting: None,
            file_transfers_enabled: true,
            sound_enabled: true,
            mic_enabled: false,
            idle_timeout: Duration::from_secs(90),
        };
        for (screen, input, expected) in [
            (true, true, None),
            (true, false, Some(NEEDS_ACCESSIBILITY)),
            (false, false, Some(NEEDS_SCREEN_RECORDING)),
            (false, true, Some(NEEDS_SCREEN_RECORDING)),
            (true, true, None),
        ] {
            session.update_notice(grants(screen, input));
            assert_eq!(session.permission_notice(), expected);
            assert!(session.has_ticket("approved"));
            assert!(!session.has_ticket("another"));
            assert_eq!(session.problems.len(), usize::from(expected.is_some()));
        }
    }

    // Real process lifecycle with a loopback health responder in place of a signed capture app.
    // Set the override only in a private test process so no parallel test can reach the stub.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn resume_only_the_approved_viewer() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
        if std::env::var_os("GX_TEST_SCREEN_CHILD").is_none() {
            let stub = temp.path().join("fake-screen");
            std::fs::write(
                &stub,
                r#"#!/usr/bin/python3
import http.server, sys
port = int(next(a.split('=')[1] for a in sys.argv if a.startswith('--port=')))
http.server.HTTPServer(('127.0.0.1',port),type('Health',(http.server.BaseHTTPRequestHandler,),{
    'do_GET': lambda s: (s.send_response(200), s.end_headers())
})).serve_forever()
"#,
            )
            .unwrap();
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o700)).unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .env("GHOSTEX_HOME", temp.path())
                .env(HELPER_PATH_VARIABLE, &stub)
                .env("GX_TEST_SCREEN_CHILD", "1")
                .arg("--exact")
                .arg("remote_screen::helper::recovery::tests::resume_only_the_approved_viewer")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && stdout.contains("1 passed"),
                "child recovery test did not run/pass:\nstdout:\n{stdout}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        std::fs::write(
            crate::shared_settings_file::shared_settings_path(&paths),
            r#"{"remoteScreenEnabled":true}"#,
        )
        .unwrap();
        let mut now = Permissions {
            screen_recording: false,
            accessibility: false,
        };
        let info = start_viewer(
            &paths,
            StartOptions {
                granted_access_level: RemoteScreenAccessLevel::Control,
                want_control: true,
                take_control: false,
                is_device_principal: true,
                file_transfers: false,
                sound: false,
                clipboard_setting: Some(false),
                mic: false,
                idle_timeout: Duration::from_secs(90),
                display: None,
                window_id: None,
                lock_window_scope: false,
                max_pixels: Some(1080),
                viewer_device_id: Some("phone".into()),
                viewer_name: None,
                replace_lease_id: None,
            },
            Some(now),
            0,
        )
        .await
        .unwrap();
        let ticket = &info.ticket;
        let session_id = current().unwrap().session_id;
        assert!(active_target().is_none());
        assert!(!waiting("wrong ticket"));
        assert!(waiting(ticket));
        now.screen_recording = true;
        refresh(&paths, session_id, now).await;
        assert!(resolve_ticket(ticket).is_some());
        let pid = || {
            running()
                .as_ref()
                .unwrap()
                .capture
                .as_ref()
                .unwrap()
                .child
                .id()
        };
        let first = pid();
        now.accessibility = true;
        refresh(&paths, session_id, now).await;
        assert_eq!(pid(), first);
        assert!(current().unwrap().problems.is_empty());
        now.accessibility = false;
        assert_eq!(refresh(&paths, session_id, now).await, (true, true));
        assert_eq!(pid(), first);
        now.screen_recording = false;
        assert_eq!(refresh(&paths, session_id, now).await, (true, true));
        assert!(active_target().is_none());
        assert!(waiting(ticket));
        now.screen_recording = true;
        refresh(&paths, session_id, now).await;
        assert_ne!(pid(), first);
        assert_eq!(current().unwrap().started_at_ms, info.started_at_ms);
        assert!(stop());
        assert!(!waiting(ticket));
        refresh(&paths, session_id, now).await;
        assert!(current().is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn recovery_tolerates_brief_unreadable_settings_and_stops_after_grace_or_off() {
        use std::os::unix::fs::PermissionsExt as _;

        if std::env::var_os("GX_TEST_RECOVERY_UNREADABLE_CHILD").is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .env("GX_TEST_RECOVERY_UNREADABLE_CHILD", "1")
                .arg("--exact")
                .arg("remote_screen::helper::recovery::tests::recovery_tolerates_brief_unreadable_settings_and_stops_after_grace_or_off")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && stdout.contains("1 passed"),
                "child recovery test did not run/pass:\nstdout:\n{stdout}\nstderr:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }

        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        std::fs::create_dir_all(&paths.app_state_dir).unwrap();
        let settings_path = crate::shared_settings_file::shared_settings_path(&paths);
        let offs_path = paths
            .app_config_dir
            .join("native-sidebar-settings.json.offs");
        ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#)
            .unwrap();
        ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":false}"#)
            .unwrap();
        ghostex_paths::settings_file::save(&settings_path, br#"{"remoteScreenEnabled":true}"#)
            .unwrap();

        let denied = Permissions {
            screen_recording: false,
            accessibility: false,
        };
        let _join = start_viewer(
            &paths,
            StartOptions {
                granted_access_level: RemoteScreenAccessLevel::Control,
                want_control: true,
                take_control: false,
                is_device_principal: true,
                file_transfers: false,
                sound: false,
                clipboard_setting: Some(false),
                mic: false,
                idle_timeout: Duration::from_secs(90),
                display: None,
                window_id: None,
                lock_window_scope: false,
                max_pixels: Some(1080),
                viewer_device_id: Some("phone".into()),
                viewer_name: None,
                replace_lease_id: None,
            },
            Some(denied),
            1,
        )
        .await
        .unwrap();
        let session_id = current().unwrap().session_id;

        // 1. Brief refused settings read while sharing is on -> waiting recovery session stays alive.
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        refresh(&paths, session_id, denied).await;
        assert!(
            running().is_some(),
            "brief unreadable settings must not kill waiting recovery session"
        );
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        // 2. Brief refused `.offs` read while sharing is on -> waiting recovery session stays alive.
        std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        refresh(&paths, session_id, denied).await;
        assert!(
            running().is_some(),
            "brief unreadable .offs must not kill waiting recovery session"
        );

        // 3. Once unreadable streak reaches the 10 s grace limit -> recovery ends the session.
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        crate::remote_screen::approvals::backdate_unreadable_streak_for_test(
            &paths,
            crate::remote_screen::approvals::UNREADABLE_SHARING_GRACE,
        );
        refresh(&paths, session_id, denied).await;
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&offs_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            running().is_none(),
            "recovery must stop session once unreadable grace expires"
        );
        assert_eq!(
            last_stop().map(|(reason, _)| reason),
            Some(RemoteScreenStopReason::SharingDisabled)
        );
    }
}
