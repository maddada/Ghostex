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

/// The desktop variables a graphical child needs when gxserver's own environment has no live
/// display; empty when it already has one (the child inherits it) or no desktop is found.
pub(crate) fn desktop_display_overrides() -> Vec<(String, String)> {
    let own: Vec<(String, String)> = std::env::vars().collect();
    if live_display(&own).is_some() {
        return Vec::new();
    }
    let Some(manager) = systemd_user_environment() else {
        return Vec::new();
    };
    // XDG_RUNTIME_DIR decides where a relative WAYLAND_DISPLAY lives; prefer gxserver's own.
    let mut check = manager.clone();
    if let Some(runtime) = get(&own, "XDG_RUNTIME_DIR") {
        check.retain(|(key, _)| key != "XDG_RUNTIME_DIR");
        check.push(("XDG_RUNTIME_DIR".to_string(), runtime.to_string()));
    }
    if live_display(&check).is_none() {
        return Vec::new();
    }
    DISPLAY_VARIABLES
        .iter()
        .filter_map(|key| Some((key.to_string(), get(&manager, key)?.to_string())))
        .collect()
}

/// `systemctl --user show-environment`, parsed; `None` when there is no user manager.
pub(crate) fn systemd_user_environment() -> Option<Vec<(String, String)>> {
    Command::new("systemctl")
        .args(["--user", "show-environment"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| parse_show_environment(&String::from_utf8_lossy(&output.stdout)))
}

pub(crate) fn get<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
    env.iter()
        .find(|(key, value)| key == name && !value.is_empty())
        .map(|(_, value)| value.as_str())
}

/// The display the environment points at when its socket exists, e.g. `WAYLAND_DISPLAY=wayland-1`.
pub(crate) fn live_display(env: &[(String, String)]) -> Option<String> {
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
