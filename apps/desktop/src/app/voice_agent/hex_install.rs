//! Settings › Dictation's Install Hex and Open Hex on this computer: the parts only the desktop
//! app can do.
//!
//! The Settings page asks with `hexInstallRun` once the user has read the confirm dialog; this asks
//! the system for the owner's presence (Touch ID / Windows Hello / polkit,
//! `ghostex_owner_keys::confirm_presence`) and answers with `hexInstallState` payloads: `asking`,
//! then `approved` (the page then has gxserver install Hex), `declined`, or `refused` with why.
//!
//! CDXC:Dictate 2026-11-08 DECISION: User, on Install Hex: "for hex here are the links on their
//! website for installing, we can just use those and ask the user that we're downloading hex for
//! you and he approves basically with touch id etc". Never as root.
//!
//! CDXC:Dictate 2026-12-23 WHY: the app used to run the website's commands itself: Homebrew's cask
//! on macOS, which stopped at "Homebrew isn't installed" on a Mac without it, and `curl … | sh` on
//! Linux, which exits 0 when curl is missing or offline, so a failed install read as done. gxserver
//! already installs Hex from the maker's own release, checked before it is opened and without
//! Homebrew, for every other computer, so this computer uses the same installer.
//! SEE-ALSO: server/src/managed_tools/hex.rs (the installer) and
//! window/settings_modal/tabs/voice_dictate/hex.rs (the row and the dialog).

#[cfg(any(target_os = "windows", target_os = "linux"))]
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// Never as root: Hex is installed for the user's own account.
fn running_as_root() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: `geteuid` has no preconditions and cannot fail.
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// The installed Hex's own program: Windows `%APPDATA%\\hex\\versions\\<version>\\hex.exe`, Linux
/// `~/.local/share/hex/current/hex` or a packaged `hex`.
/// SEE-ALSO: server/src/managed_tools/hex.rs (`support_dir`, `find_direct`).
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn hex_program() -> Option<PathBuf> {
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let home = ghostex_paths::user_home_dir();
    #[cfg(target_os = "windows")]
    let candidates = {
        let support = absolute("HEX_APPLICATION_SUPPORT_DIR").unwrap_or_else(|| {
            absolute("APPDATA")
                .unwrap_or_else(|| home.join("AppData").join("Roaming"))
                .join("hex")
        });
        let version = std::fs::read_to_string(support.join("current-version")).ok()?;
        [support
            .join("versions")
            .join(version.trim())
            .join("hex.exe")]
    };
    #[cfg(target_os = "linux")]
    let candidates = {
        let support = absolute("HEX_APPLICATION_SUPPORT_DIR").unwrap_or_else(|| {
            absolute("XDG_DATA_HOME")
                .unwrap_or_else(|| home.join(".local").join("share"))
                .join("hex")
        });
        [
            support.join("current").join("hex"),
            home.join(".local").join("bin").join("hex"),
            PathBuf::from("/usr/bin/hex"),
        ]
    };
    candidates.into_iter().find(|path| path.is_file())
}

/// Opens Hex's window on this computer, starting Hex when it isn't running (macOS: by its bundle
/// identifier).
fn open_hex() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("/usr/bin/open")
            .args(["-b", "anomaly.hex"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| format!("Hex couldn't be opened: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err("Hex couldn't be opened. Open it from Applications.".to_string())
        }
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        use crate::app::helpers::os_cli::SpawnReaped as _;
        let program = hex_program().ok_or("Hex isn't installed on this computer.")?;
        let mut command = Command::new(program);
        command
            .arg("app")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // Hex stays open after Ghostex quits.
        #[cfg(target_os = "linux")]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        command
            .spawn_reaped()
            .map_err(|error| format!("Hex couldn't be opened: {error}"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err("Ghostex can't open Hex on this computer. Open it yourself.".to_string())
    }
}

impl crate::GhostexGpuiApp {
    /// `hexInstallRun`: the presence prompt, reported as `hexInstallState`.
    pub(crate) fn run_hex_install(&mut self, cx: &mut gpui::Context<Self>) {
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let send = |state: Value, cx: &mut gpui::AsyncApp| {
                let _ = this.update(cx, |this, cx| {
                    this.dispatch_open_gpui_app_modal_message(state, cx)
                });
            };
            if running_as_root() {
                send(
                    json!({
                        "type": "hexInstallState",
                        "phase": "refused",
                        "message": "Ghostex is running as the administrator account, and Hex is installed for your own account. Open Ghostex as yourself and try again.",
                    }),
                    cx,
                );
                return;
            }
            send(json!({ "type": "hexInstallState", "phase": "asking" }), cx);
            // The system prompt's line: "Ghostex is trying to …".
            let presence = background
                .spawn(async {
                    ghostex_owner_keys::confirm_presence("download and install Hex from anoma.ly")
                })
                .await;
            let phase = if presence.is_ok() { "approved" } else { "declined" };
            send(json!({ "type": "hexInstallState", "phase": phase }), cx);
        })
        .detach();
    }

    /// `hexOpen`: opens Hex; a failure comes back as `hexOpenFailed`.
    pub(crate) fn open_hex_app(&mut self, cx: &mut gpui::Context<Self>) {
        let opened = cx.background_executor().spawn(async { open_hex() });
        cx.spawn(async move |this, cx| {
            if let Err(error) = opened.await {
                let _ = this.update(cx, |this, cx| {
                    this.dispatch_open_gpui_app_modal_message(
                        json!({ "type": "hexOpenFailed", "message": error }),
                        cx,
                    )
                });
            }
        })
        .detach();
    }
}
