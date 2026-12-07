//! Allowed folders: folders outside a project where Autopilot may change and delete files as if
//! they were inside it (`allowedFolders` in autopilot.json).
//!
//! CDXC:Autopilot 2026-12-07 DECISION:
//! #1345 (a user's build tools leave large temporary folders in a few places, and they want agents
//! to clean those up): an "Allowed folders" list, chosen by the user in Settings > Permissions under
//! the hard limits for changes and deletes outside the project, shown only while one of those two
//! limits holds, and edited in a dialog of its own (the coordinator for the user: "should be a
//! modal in settings so doesn't clutter the place ... cascading shown when it makes sense"). gxserver
//! enforces it where the two limits are judged (server/src/server/autopilot_write_reach.rs
//! `in_allowed_folder`, autopilot_hard_limits/asked.rs `outside`), so every client follows it. The
//! limits themselves stay: a path counts as inside only when it lies in a folder the user picked,
//! as written and with its links followed, and the protected places (keys, logins, settings, the
//! folders programs are installed in) stay protected inside an allowed folder too. The root folder
//! and the home folder itself are refused as allowed folders, and only the user may add one
//! (server/src/server/autopilot_http.rs `lets_autopilot_do_more`).

/// The most folders the list keeps.
pub const MAX_ALLOWED_FOLDERS: usize = 50;

/// `raw` as the list keeps it: an absolute path with `~` written out, its `.` parts dropped and no
/// slash at its end; `None` for a path that is relative, climbs with `..`, or is the root folder
/// or the home folder itself.
pub fn allowed_folder(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let home = home();
    let expanded = match (raw.strip_prefix('~'), home.as_deref()) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            format!("{home}{rest}")
        }
        (Some(_), _) => return None,
        _ => raw.to_string(),
    };
    let windows_drive = expanded.as_bytes().get(1) == Some(&b':')
        && expanded
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic);
    let absolute = expanded.starts_with('/')
        || (windows_drive && matches!(expanded.as_bytes().get(2), Some(b'/' | b'\\')));
    if !absolute {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in expanded.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            other => parts.push(other),
        }
    }
    let folder = if windows_drive {
        parts.join("\\")
    } else {
        format!("/{}", parts.join("/"))
    };
    // The root folder (`/`, `C:\`) and the home folder itself are never one.
    let is_root = if windows_drive {
        parts.len() <= 1
    } else {
        parts.is_empty()
    };
    let same = |a: &str, b: &str| {
        let plain = |path: &str| {
            path.trim_end_matches(['/', '\\'])
                .replace('\\', "/")
                .to_ascii_lowercase()
        };
        plain(a) == plain(b)
    };
    if is_root || home.as_deref().is_some_and(|home| same(&folder, home)) {
        return None;
    }
    Some(folder)
}

/// The list as saved: each folder kept as [`allowed_folder`] writes it, once, in the order given,
/// up to [`MAX_ALLOWED_FOLDERS`].
pub fn allowed_folders(raw: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for folder in raw.iter().filter_map(|folder| allowed_folder(folder)) {
        if !kept.contains(&folder) && kept.len() < MAX_ALLOWED_FOLDERS {
            kept.push(folder);
        }
    }
    kept
}

fn home() -> Option<String> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(|home| home.trim_end_matches(['/', '\\']).to_string())
        .filter(|home| !home.is_empty())
}
