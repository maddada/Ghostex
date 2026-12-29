//! The Linux desktop session's display, for programs gxserver starts that draw on or capture it.
//!
//! CDXC:RemoteScreen 2026-12-17 WHY: gxserver often runs outside the desktop session (started by
//! the app before the compositor exported its variables, by an SSH shell, or kept alive across a
//! re-login), so its own environment has no WAYLAND_DISPLAY or DISPLAY. The remote screen helper
//! inherited that and fell back to an X11 connection that does not exist, so a viewer saw nothing.
//! The display is taken from gxserver's own environment when its socket exists, else from the
//! systemd user manager, which Hyprland, GNOME and KDE (uwsm, systemd units) fill in.
//! SEE-ALSO: server/src/ghostex_cli/app_restart.rs (reopens the app the same way).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Variables that say which desktop and display a graphical program should use.
const DISPLAY_VARIABLES: [&str; 7] = [
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "HYPRLAND_INSTANCE_SIGNATURE",
    "SWAYSOCK",
    "XAUTHORITY",
];

/// What an SSH login leaves in the environment of everything it starts.
const SSH_LOGIN_VARIABLES: [&str; 3] = ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"];

/// The session bus, and where Omarchy's commands find the shell whose bar holds the tray widget:
/// taken from the desktop only when missing.
const SESSION_VARIABLES: [&str; 2] = ["DBUS_SESSION_BUS_ADDRESS", "OMARCHY_PATH"];

/// The desktop variables a graphical child needs when gxserver's own environment has no live
/// display; empty when it already has one (the child inherits it) or no desktop is found.
///
/// CDXC:Build 2026-12-29 WHY: always empty for a test server. It is started without the user's
/// display so nothing it starts comes up on their screen (tooling/xtask/src/test_server/screen.rs),
/// and this gave the display back.
pub(crate) fn desktop_display_overrides() -> Vec<(String, String)> {
    if ghostex_owner_keys::opted_in_to_file_store() {
        return Vec::new();
    }
    let own: Vec<(String, String)> = std::env::vars().collect();
    if live_display(&own).is_some() {
        return Vec::new();
    }
    systemd_user_environment()
        .map(|manager| display_overrides(&own, &manager))
        .unwrap_or_default()
}

/// [`desktop_display_overrides`] and the session bus, for a child that also shows a tray icon or
/// notifications.
pub(crate) fn desktop_session_overrides() -> Vec<(String, String)> {
    let own: Vec<(String, String)> = std::env::vars().collect();
    if live_display(&own).is_some() || !a_display_is_open(&own) {
        return Vec::new();
    }
    systemd_user_environment()
        .map(|manager| session_overrides(&own, &manager))
        .unwrap_or_default()
}

/// Gives a gxserver about to be started the user's desktop when the starter has none.
///
/// CDXC:ServerDaemon 2026-12-24 WHY: another computer or a phone connects over SSH and runs `gxserver start` there on every connect, so after an update or restart stopped the server it often started the next one before the app did. That server inherited the SSH login's environment, which names no display: no tray icon, and no window could open from it or from any session it started, until the next restart. It now gets the display of the systemd user manager, and the SSH login's own variables are left out, as they would make sign-ins on this desktop look remote. Nothing is held back or waited for: whoever starts the server first starts the same server, and a computer with no desktop open starts exactly as before. A test copy never picks up the user's desktop unless GHOSTEX_TRAY=on asks for it.
/// SEE-ALSO: server/src/tray/supervisor.rs (a desktop that opens after the server started), `start_gxserver_in_user_desktop` in server/src/cli.rs and server/src/server/macos_login_recovery.rs (the same problem on Windows and macOS), `gpui_remote_token_read_command` in apps/desktop/src/app/helpers/remote/connect.rs (the SSH start).
pub(crate) fn join_desktop(command: &mut Command) {
    if !crate::tray::supervisor::may_use_desktop() {
        return;
    }
    let overrides = desktop_session_overrides();
    if overrides.is_empty() {
        return;
    }
    command.envs(overrides);
    for name in SSH_LOGIN_VARIABLES {
        command.env_remove(name);
    }
}

/// Whether any display socket exists, so a computer without a desktop never asks systemd.
fn a_display_is_open(own: &[(String, String)]) -> bool {
    let has = |folder: &Path, prefix: &str| {
        std::fs::read_dir(folder).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with(prefix))
        })
    };
    get(own, "XDG_RUNTIME_DIR").is_some_and(|runtime| has(Path::new(runtime), "wayland-"))
        || has(Path::new("/tmp/.X11-unix"), "X")
}

fn session_overrides(
    own: &[(String, String)],
    manager: &[(String, String)],
) -> Vec<(String, String)> {
    let mut overrides = display_overrides(own, manager);
    if !overrides.is_empty() {
        overrides.extend(
            SESSION_VARIABLES
                .iter()
                .filter(|key| get(own, key).is_none())
                .filter_map(|key| Some((key.to_string(), get(manager, key)?.to_string()))),
        );
    }
    overrides
}

fn display_overrides(
    own: &[(String, String)],
    manager: &[(String, String)],
) -> Vec<(String, String)> {
    // XDG_RUNTIME_DIR decides where a relative WAYLAND_DISPLAY lives; prefer gxserver's own.
    let mut check = manager.to_vec();
    if let Some(runtime) = get(own, "XDG_RUNTIME_DIR") {
        check.retain(|(key, _)| key != "XDG_RUNTIME_DIR");
        check.push(("XDG_RUNTIME_DIR".to_string(), runtime.to_string()));
    }
    if live_display(&check).is_none() {
        return Vec::new();
    }
    DISPLAY_VARIABLES
        .iter()
        .filter_map(|key| Some((key.to_string(), get(manager, key)?.to_string())))
        .collect()
}

/// `systemctl --user show-environment`, parsed; `None` when there is no user manager.
pub fn systemd_user_environment() -> Option<Vec<(String, String)>> {
    Command::new("systemctl")
        .args(["--user", "show-environment"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| parse_show_environment(&String::from_utf8_lossy(&output.stdout)))
}

pub fn get<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
    env.iter()
        .find(|(key, value)| key == name && !value.is_empty())
        .map(|(_, value)| value.as_str())
}

/// The display the environment points at when its socket exists, e.g. `WAYLAND_DISPLAY=wayland-1`.
pub fn live_display(env: &[(String, String)]) -> Option<String> {
    if let Some(wayland) = get(env, "WAYLAND_DISPLAY") {
        let socket = if wayland.starts_with('/') {
            PathBuf::from(wayland)
        } else {
            Path::new(get(env, "XDG_RUNTIME_DIR").unwrap_or_default()).join(wayland)
        };
        if socket.exists() {
            return Some(format!("WAYLAND_DISPLAY={wayland}"));
        }
    }
    let x11 = get(env, "DISPLAY")?;
    let number = x11
        .strip_prefix(':')?
        .split('.')
        .next()
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))?;
    Path::new(&format!("/tmp/.X11-unix/X{number}"))
        .exists()
        .then(|| format!("DISPLAY={x11}"))
}

/// `systemctl --user show-environment` prints `KEY=value`, quoting values with `$'...'` and C
/// escapes when they hold special characters.
pub(crate) fn parse_show_environment(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            if key.is_empty() {
                return None;
            }
            let value = match value
                .strip_prefix("$'")
                .and_then(|rest| rest.strip_suffix('\''))
            {
                Some(quoted) => unescape_c(quoted),
                None => value.to_string(),
            };
            Some((key.to_string(), value))
        })
        .collect()
}

pub(crate) fn unescape_c(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut chars = text.bytes().peekable();
    while let Some(byte) = chars.next() {
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        let Some(escape) = chars.next() else {
            bytes.push(b'\\');
            break;
        };
        match escape {
            b'a' => bytes.push(0x07),
            b'b' => bytes.push(0x08),
            b'e' => bytes.push(0x1b),
            b'f' => bytes.push(0x0c),
            b'n' => bytes.push(b'\n'),
            b'r' => bytes.push(b'\r'),
            b't' => bytes.push(b'\t'),
            b'v' => bytes.push(0x0b),
            b'x' => {
                let mut value = 0u8;
                for _ in 0..2 {
                    match chars.peek().and_then(|b| (*b as char).to_digit(16)) {
                        Some(digit) => {
                            value = value * 16 + digit as u8;
                            chars.next();
                        }
                        None => break,
                    }
                }
                bytes.push(value);
            }
            b'0'..=b'7' => {
                let mut value = u32::from(escape - b'0');
                for _ in 0..2 {
                    match chars.peek().filter(|b| (b'0'..=b'7').contains(*b)) {
                        Some(digit) => {
                            value = value * 8 + u32::from(digit - b'0');
                            chars.next();
                        }
                        None => break,
                    }
                }
                bytes.push(value as u8);
            }
            other => bytes.push(other),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn a_start_over_ssh_gets_the_open_desktop_and_a_closed_one_is_left_alone() {
        let runtime = tempfile::tempdir().unwrap();
        let folder = runtime.path().to_str().unwrap();
        let ssh = env(&[("XDG_RUNTIME_DIR", folder), ("DISPLAY", "localhost:10.0")]);
        let manager = env(&[
            ("WAYLAND_DISPLAY", "wayland-7"),
            ("XDG_CURRENT_DESKTOP", "Hyprland"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/the/bus"),
            ("PATH", "/usr/bin"),
        ]);
        // No compositor socket: the desktop the manager remembers is gone.
        assert!(session_overrides(&ssh, &manager).is_empty());

        std::fs::write(runtime.path().join("wayland-7"), "").unwrap();
        assert!(a_display_is_open(&ssh));
        assert_eq!(
            session_overrides(&ssh, &manager),
            env(&[
                ("WAYLAND_DISPLAY", "wayland-7"),
                ("XDG_CURRENT_DESKTOP", "Hyprland"),
                ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/the/bus"),
            ])
        );

        // The login's own bus stays.
        let mut with_bus = ssh.clone();
        with_bus.extend(env(&[("DBUS_SESSION_BUS_ADDRESS", "unix:path=/own")]));
        assert!(!session_overrides(&with_bus, &manager)
            .iter()
            .any(|(key, _)| key == "DBUS_SESSION_BUS_ADDRESS"));
    }
}
