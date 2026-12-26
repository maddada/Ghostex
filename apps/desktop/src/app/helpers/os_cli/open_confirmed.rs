//! Opening something outside Ghostex and hearing whether it worked, for what closes here once it
//! is open there (`app/open_outside.rs`). These wait for the opener, so they run off the main
//! thread.
//!
//! CDXC:OsIntegration 2026-12-27 WHY:
//! `gpui_spawn_os_open` says Ok once the opener has started, and an opener that finds no browser or app says so only in its exit code. An opener still running after `STILL_RUNNING` counts as having worked: on Linux xdg-open can become the browser itself and stay for as long as that runs.

use std::ffi::OsStr;
use std::path::Path;
#[cfg(not(target_os = "windows"))]
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
const STILL_RUNNING: Duration = Duration::from_secs(10);
#[cfg(all(unix, not(target_os = "macos")))]
const STILL_RUNNING: Duration = Duration::from_secs(2);

/// Opens a link or file in the system's own app for it.
pub(crate) fn gpui_os_open_confirmed(target: &OsStr) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("/usr/bin/open");
        command.arg(target);
        match finished_well(&mut command) {
            Ok(true) => Ok(()),
            _ => Err(NOTHING_OPENED.to_string()),
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // The openers `gpui_spawn_os_open` knows, in its order.
        for (program, verb) in [("xdg-open", None), ("gio", Some("open"))] {
            let mut command = Command::new(program);
            crate::restore_wayland_display_for_process_command(&mut command);
            command.args(verb).arg(target);
            match finished_well(&mut command) {
                Ok(true) => return Ok(()),
                Ok(false) => return Err(NOTHING_OPENED.to_string()),
                Err(_) => {}
            }
        }
        Err(
            "Neither xdg-open nor gio is installed, so Linux has no program to open it with."
                .to_string(),
        )
    }
    #[cfg(target_os = "windows")]
    {
        super::windows_open_with::windows_shell_open(target)
            .map_err(|()| NOTHING_OPENED.to_string())
    }
}

/// Opens a link or file with `app`, one Open With offers.
pub(crate) fn gpui_open_with_application_confirmed(
    app: &Path,
    target: &OsStr,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("/usr/bin/open");
        command.arg("-a").arg(app).arg(target);
        match finished_well(&mut command) {
            Ok(true) => Ok(()),
            _ => Err("The app could not open the file.".to_string()),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        super::open_target::gpui_open_with_application(app, target)
    }
}

const NOTHING_OPENED: &str = "No browser or app on this computer took it.";

/// Whether `command` ended without an error, or is still at it.
#[cfg(not(target_os = "windows"))]
fn finished_well(command: &mut Command) -> std::io::Result<bool> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if started.elapsed() >= STILL_RUNNING {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    // It is waited for as `spawn_reaped` waits, so it leaves no zombie.
    std::thread::Builder::new()
        .name("ghostex-child-wait".into())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok(true)
}
