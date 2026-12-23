//! Keeps this computer awake, and if asked its screen unlocked, for as long as the app holds it.
//!
//! Only the operating system's own idle timers are held off. Nothing here unlocks a screen,
//! answers a password or changes a saved power or lock setting, and every request ends with the
//! process, so a crash never leaves the computer awake:
//!
//! - macOS: IOKit power assertions (`macos.rs`).
//! - Windows: power requests (`windows.rs`).
//! - Linux: the desktop's own inhibit service, or systemd and the compositor (`linux/`).

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux::Holder;
#[cfg(target_os = "macos")]
use macos::Holder;
#[cfg(target_os = "macos")]
pub use macos::{wake_sleeping_display, RemoteDisplay};
#[cfg(target_os = "windows")]
use windows::Holder;

/// The name the operating system lists the hold under.
#[cfg(target_os = "linux")]
const APP_NAME: &str = "Ghostex";
const AWAKE_REASON: &str = "Ghostex keeps this computer awake";
const SCREEN_REASON: &str = "Ghostex keeps the screen from locking";

/// How often a hold is checked while it is on: on Linux the service that holds it may restart (a
/// desktop shell does) and forget it.
const RECHECK: Duration = Duration::from_secs(30);

/// What is held off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold {
    #[default]
    Nothing,
    /// The computer does not go to sleep by itself. The screen still turns off and locks.
    Awake,
    /// The screen does not turn off or lock by itself either.
    AwakeAndScreen,
}

impl Hold {
    fn awake(self) -> bool {
        self != Hold::Nothing
    }

    fn screen(self) -> bool {
        self == Hold::AwakeAndScreen
    }
}

/// The app's hold. Dropping it ends it.
pub struct PowerHold {
    wanted: Sender<Hold>,
}

impl PowerHold {
    /// `wayland_display` is the compositor's socket, for an app that hides `WAYLAND_DISPLAY` from
    /// its own environment; only Linux reads it. `report` gets a line when a request is refused,
    /// once per refusal, from the hold's own thread.
    pub fn new(
        wayland_display: Option<String>,
        report: impl Fn(&str) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (wanted, changes) = mpsc::channel();
        // A thread of its own: on Linux a service that does not answer would hold up the caller.
        std::thread::Builder::new()
            .name("ghostex-power-hold".to_string())
            .spawn(move || {
                let mut holder = Holder::new(wayland_display);
                let mut hold = Hold::Nothing;
                let mut reported = None;
                loop {
                    let change = if hold == Hold::Nothing {
                        changes.recv().map_err(|_| RecvTimeoutError::Disconnected)
                    } else {
                        changes.recv_timeout(RECHECK)
                    };
                    match change {
                        Ok(next) => hold = next,
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    let refused: Option<String> = holder.apply(hold).err();
                    if refused != reported {
                        if let Some(refused) = &refused {
                            report(refused);
                        }
                        reported = refused;
                    }
                }
            })?;
        Ok(Self { wanted })
    }

    /// Asks for `hold` and returns at once.
    pub fn set(&self, hold: Hold) {
        let _ = self.wanted.send(hold);
    }
}
