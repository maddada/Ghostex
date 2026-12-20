//! CDXC:RemoteScreen 2026-12-20 DECISION: "had to disconnect ... then do accessibility".
//! Keep the approved viewer's ticket while macOS changes grants. The viewer retries its
//! socket every second. Only start a fresh capture for a viewer that is still there.
use super::*;
use crate::remote_screen::{
    diagnose::{Problem, NEEDS_ACCESSIBILITY, NEEDS_SCREEN_RECORDING},
    gate,
    permissions::Permissions,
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
        self.info
            .problems
            .iter()
            .find(|p| matches!(p.code, NEEDS_SCREEN_RECORDING | NEEDS_ACCESSIBILITY))
            .map(|p| p.code)
    }

    pub(super) fn update_notice(&mut self, now: Permissions) {
        self.info
            .problems
            .retain(|p| !matches!(p.code, NEEDS_SCREEN_RECORDING | NEEDS_ACCESSIBILITY));
        let Some(code) = notice(now) else { return };
        let name = crate::connected_computers::this_computer_name();
        let (title, pane) = if now.screen_recording {
            (
                format!("You can watch {name} but not control it."),
                "Accessibility",
            )
        } else {
            (
                format!("Waiting for {name}"),
                "Screen & System Audio Recording",
            )
        };
        self.info.problems.insert(0, Problem {
            code, blocking: false, title,
            steps: format!("On {name}, drag GhostexScreen into {pane}. Reopen the guide in Ghostex Settings > Devices > Remote screen. This screen resumes automatically."),
            details: String::new()
        });
    }
}

/// The loading page and the socket both come through the ticket-protected proxy.
pub(crate) fn waiting(ticket: &str) -> bool {
    let mut guard = running();
    let Some(session) = guard
        .as_mut()
        .filter(|s| s.matches(ticket) && s.capture.is_none())
    else {
        return false;
    };
    session.last_viewer = Instant::now();
    session.viewer_waiting = true;
    true
}

/// Returns (publish changed status, open the guide on the Mac).
pub(crate) async fn refresh(paths: &GxserverPaths, ticket: &str, now: Permissions) -> (bool, bool) {
    let _starting = STARTING.lock().await;
    let (options, guide) = {
        let mut guard = running();
        let Some(s) = guard.as_mut().filter(|s| s.matches(ticket)) else {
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
        if let Some(capture) = &mut s.capture {
            if !matches!(capture.child.try_wait(), Ok(None)) {
                *guard = None;
                return (true, false);
            }
            return (changed, guide);
        }
        if s.last_viewer.elapsed() > VIEWER_TIMEOUT || !gate::remote_screen_enabled(paths) {
            *guard = None;
            return (true, false);
        }
        if !now.screen_recording || !s.viewer_waiting {
            return (changed, guide);
        }
        (
            StartOptions {
                view_only: s.info.view_only,
                file_transfers: gate::remote_screen_file_transfer_enabled(paths),
                sound: gate::remote_screen_sound_enabled(paths),
                display: s.info.display.clone(),
                max_pixels: s.info.max_pixels,
                viewer_device_id: s.info.viewer_device_id.clone(),
                viewer_name: s.info.viewer_name.clone(),
            },
            guide,
        )
    };
    let answer = launch(paths, &options).await;
    let mut guard = running();
    // Stop, revoke and disable can all race launch. Dropping the unclaimed capture
    // kills only that child, and never resurrects a cancelled ticket.
    if let Some(s) = guard.as_mut().filter(|s| s.matches(ticket)) {
        match answer {
            Ok((capture, problems)) if gate::remote_screen_enabled(paths) => {
                s.capture = Some(capture);
                s.info.problems = problems;
                s.update_notice(now);
            }
            error => {
                if let Err(err) = error {
                    trail(&format!("could not resume screen: {err:?}"));
                }
                *guard = None;
            }
        }
    }
    drop(guard);
    sync_sound(paths);
    sync_quality(paths);
    (true, guide)
}

#[cfg(test)]
mod tests {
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
        let mut session = RunningHelper {
            capture: None,
            last_viewer: Instant::now(),
            viewer_waiting: false,
            info: ScreenSessionInfo {
                ticket: "approved".into(),
                view_only: false,
                started_at_ms: 1,
                display: None,
                max_pixels: Some(1080),
                viewer_device_id: None,
                viewer_name: None,
                problems: vec![],
            },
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
            assert!(session.matches("approved"));
            assert!(!session.matches("another"));
            assert_eq!(session.info.problems.len(), usize::from(expected.is_some()));
        }
    }
}

// Real process lifecycle with a loopback health responder in place of a signed capture app.
// Set the override only in a private test process so no parallel test can reach the stub.
#[cfg(all(test, target_os = "macos"))]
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
        assert!(std::process::Command::new(std::env::current_exe().unwrap())
            .env("GHOSTEX_HOME", temp.path())
            .env(HELPER_PATH_VARIABLE, &stub)
            .env("GX_TEST_SCREEN_CHILD", "1")
            .arg("--exact")
            .arg("remote_screen::helper::recovery::resume_only_the_approved_viewer")
            .status()
            .unwrap()
            .success());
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
            view_only: false,
            file_transfers: false,
            sound: false,
            display: None,
            max_pixels: Some(1080),
            viewer_device_id: Some("phone".into()),
            viewer_name: None,
        },
        Some(now),
    )
    .await
    .unwrap();
    let ticket = &info.ticket;
    assert!(active_target().is_none());
    assert!(!waiting("wrong ticket"));
    assert!(waiting(ticket));
    now.screen_recording = true;
    refresh(&paths, ticket, now).await;
    assert!(target_for_ticket(ticket).is_some());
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
    refresh(&paths, ticket, now).await;
    assert_eq!(pid(), first);
    assert!(current().unwrap().problems.is_empty());
    now.accessibility = false;
    assert_eq!(refresh(&paths, ticket, now).await, (true, true));
    assert_eq!(pid(), first);
    now.screen_recording = false;
    assert_eq!(refresh(&paths, ticket, now).await, (true, true));
    assert!(active_target().is_none());
    assert!(waiting(ticket));
    now.screen_recording = true;
    refresh(&paths, ticket, now).await;
    assert_ne!(pid(), first);
    assert_eq!(current().unwrap().started_at_ms, info.started_at_ms);
    assert!(stop());
    assert!(!waiting(ticket));
    refresh(&paths, ticket, now).await;
    assert!(current().is_none());
}
