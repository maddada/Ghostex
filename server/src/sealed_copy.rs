//! Sealed copies of Ghostex's own plain-text tokens: the Copilot and Cursor sign-ins
//! (accounts/usage_only/sealed.rs) and the Linear keys and Jira sign-ins
//! (work_mode/credentials_sealed.rs). Each plain file gets a `<name>.vault.json` beside it, 0600,
//! whose tokens are sealed with the vault (crate::vault) and which records the stamp of the plain
//! file it was made from.
//!
//! CDXC:Security 2026-11-29 WHY:
//! People can go back to the version they had (user decision 2026-11-17, ai/database-rules.md), and an older gxserver reads these tokens only from the plain files. So moving them into the vault takes two releases: this one (the first after 12.6.0) keeps every plain file exactly as before (written on every save, emptied on every remove, and still what reads use) and keeps a sealed copy in step with it. Remove the plain files only in a later release whose `noGoBackBelow` (release-go-back.json) is this release or newer, so no version people can go back to needs them: that release seals what the plain files hold one last time (they win, as below), then reads only the sealed copy, answers "can't open the vault now" apart from "no token" (a locked Keychain must not read as signed out, flip the tracker or remove the team's copy of a key) and deletes the plain files. Until then the plain file is the one truth: every Ghostex writes it, an older one writes only it, so when the two disagree (a sign-in an older Ghostex changed after going back, a save while the Keychain was locked) the plain file wins and the sealed copy is made again from it. A sealed copy whose stamp no longer matches its plain file is out of date and is never read; it is remade on the next save or start. Making it never holds up a save or gxserver's start: a failure only leaves the copy out of date.

use std::fs;
use std::io::Write;
use std::path::Path;

/// What identifies one version of a plain file (size, modification time and, on Unix, the file
/// itself, which every save replaces through a rename). `None` when it isn't there.
pub(crate) fn plain_stamp(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::MetadataExt as _;
        format!("{}:{}", metadata.dev(), metadata.ino())
    };
    #[cfg(not(unix))]
    let file = String::new();
    Some(format!("{}:{modified}:{file}", metadata.len()))
}

/// The stamp a sealed copy was made from, without opening any secret in it.
pub(crate) fn recorded_stamp(sealed_path: &Path) -> Option<String> {
    let text = fs::read_to_string(sealed_path).ok()?;
    let value = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    value
        .get("plainStamp")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

/// Whether the sealed copy was made from the plain file as it is now (both missing counts).
pub(crate) fn in_step(plain_path: &Path, sealed_path: &Path) -> bool {
    match plain_stamp(plain_path) {
        Some(stamp) => recorded_stamp(sealed_path).as_deref() == Some(stamp.as_str()),
        None => !sealed_path.exists(),
    }
}

/// Writes `body` to `path` through a 0600 temporary file and a rename.
pub(crate) fn write_private(path: &Path, body: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("json.tmp");
    let _ = fs::remove_file(&temp);
    let written = (|| -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        crate::platform::owner_only::restrict_file(&temp);
        file.write_all(body)?;
        file.sync_all()
    })()
    .and_then(|()| fs::rename(&temp, path));
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

/// Removes `path`; a missing file is fine.
pub(crate) fn remove(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Where a JSON file stopped parsing, in words that never quote it: serde's own message can carry
/// a piece of the file, and these files hold tokens.
pub(crate) fn parse_error_position(error: &serde_json::Error) -> String {
    format!(
        "not valid JSON at line {}, column {}",
        error.line(),
        error.column()
    )
}
