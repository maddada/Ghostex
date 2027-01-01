//! Settings › Dictation's Open Hex on this computer. Installing Hex is the setup dialog's
//! (app/hex_setup.rs).

#[cfg(any(target_os = "windows", target_os = "linux"))]
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::json;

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
        crate::restore_wayland_display_for_process_command(&mut command);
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
