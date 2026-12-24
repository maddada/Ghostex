//! The Freefall driver process (server/src/freefall/driver/main.swift, built by gxserver's install;
//! on Linux and Windows the fork's `freefall-linux control` / `freefall-windows control`, which
//! take the same arguments and commands):
//! started by the desktop app so macOS asks Ghostex for Screen Recording, Accessibility and the
//! microphone, fed one JSON command per line on stdin, read one JSON event per line on stdout. It
//! exits when its stdin closes, so the app quitting or crashing never leaves it running.

use std::io::{BufRead, BufReader, Write as _};
use std::process::{Child, ChildStdin, Stdio};

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use serde_json::Value;

/// What the driver is started with (`/api/startFreefall`'s answer).
pub(crate) struct DriverLaunch {
    pub(crate) path: String,
    pub(crate) brain_url: String,
    /// Proves to the brain that this is the app that started it (server/src/freefall/brain.rs).
    pub(crate) owner_token: String,
    pub(crate) input_mode: String,
    pub(crate) allow_drive: bool,
    pub(crate) target_app: Option<String>,
    pub(crate) live_model: String,
    pub(crate) start_live: bool,
}

pub(crate) struct Driver {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Driver {
    /// Starts the driver; its events arrive on the returned channel, which closes when it exits.
    pub(crate) fn spawn(launch: &DriverLaunch) -> Result<(Self, UnboundedReceiver<Value>), String> {
        // A console program: on Windows it starts without a console window of its own.
        let mut command = crate::app::helpers::gpui_background_command(&launch.path);
        if cfg!(any(target_os = "linux", windows)) {
            command.arg("control");
        }
        // This app runs as X11 and hides WAYLAND_DISPLAY from itself; freefall-linux needs it to
        // capture and act on the Wayland desktop (Hyprland, sway), not only on XWayland windows.
        crate::restore_wayland_display_for_process_command(&mut command);
        command
            .args(["--brain", &launch.brain_url, "--mode", &launch.input_mode])
            // In the environment, not an argument every program on this computer can read.
            .env("FREEFALL_OWNER_TOKEN", &launch.owner_token)
            .env("FREEFALL_OWNER_BRAIN", &launch.brain_url)
            .args(["--live-provider", &launch.live_model])
            .args(["--start", if launch.start_live { "live" } else { "ask" }])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if launch.allow_drive {
            command.arg("--drive-consent");
        }
        if let Some(app) = &launch.target_app {
            command.args(["--target-app", app]);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("Couldn't start Freefall's helper: {error}"))?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Couldn't read Freefall's helper.".to_string())?;
        let (sender, receiver) = unbounded();
        std::thread::Builder::new()
            .name("freefall-driver".to_string())
            .spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Ok(event) = serde_json::from_str::<Value>(&line)
                        && sender.unbounded_send(event).is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|error| format!("Couldn't read Freefall's helper: {error}"))?;
        Ok((Self { child, stdin }, receiver))
    }

    /// Sends one command; false when the driver is gone.
    pub(crate) fn send(&mut self, command: &Value) -> bool {
        let Some(stdin) = self.stdin.as_mut() else {
            return false;
        };
        let line = format!("{command}\n");
        stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush())
            .is_ok()
    }

    /// Asks the driver to quit and closes its stdin, then makes sure it is gone.
    pub(crate) fn quit(mut self) {
        let _ = self.send(&serde_json::json!({ "cmd": "quit" }));
        self.stdin = None;
        std::thread::spawn(move || {
            for _ in 0..20 {
                if matches!(self.child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        });
    }
}
