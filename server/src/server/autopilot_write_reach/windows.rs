//! How Windows spells a path, as [`super::normal`] reads it: one spelling for its long, device,
//! `file:` and Git Bash forms, and the variables that leave where a path lies untold.

use super::at_home;

/// Whether a path names a Windows variable that [`at_home`] does not write out (`%APPDATA%`,
/// `$env:LOCALAPPDATA`): where it lies is not known.
pub(in crate::server) fn names_windows_variable(path: &str) -> bool {
    let named = at_home(path.trim());
    let name = |part: &str| {
        part.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '(' | ')'))
    };
    let parts: Vec<&str> = named.split('%').collect();
    (1..parts.len().saturating_sub(1)).any(|at| name(parts[at]))
        || named.to_ascii_lowercase().contains("$env:")
}

/// A Windows path, as [`super::normal`] writes it, in one spelling: without the `//?/` or `//./`
/// of its long or device form (`//?/unc/host/share` is `//host/share`), and with its drive letter
/// first where a `file:` address (`/c:/x`) or Git Bash (`/c/x`) puts a `/` before it.
pub(super) fn windows_plain(path: &str) -> String {
    let path = match path
        .strip_prefix("//?/")
        .or_else(|| path.strip_prefix("//./"))
    {
        Some(rest) => match rest.strip_prefix("unc/") {
            Some(share) => format!("//{share}"),
            None => rest.to_string(),
        },
        None => path.to_string(),
    };
    let bytes = path.as_bytes();
    if bytes.first() == Some(&b'/')
        && bytes.get(1).is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(2) == Some(&b':')
        && bytes.get(3).is_none_or(|b| *b == b'/')
    {
        return path[1..].to_string();
    }
    git_bash_drive(&path).unwrap_or(path)
}

/// Git Bash's name for a folder on a drive (`/c/x`) as Windows writes it (`c:/x`).
pub(super) fn git_bash_drive(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    (bytes.first().is_some_and(|b| matches!(b, b'/' | b'\\'))
        && bytes.get(1).is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(2).is_none_or(|b| matches!(b, b'/' | b'\\')))
    .then(|| format!("{}:{}", &path[1..2], &path[2..]))
}
