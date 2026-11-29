//! Sealed copies of Ghostex's own plain-text tokens: the Copilot and Cursor sign-ins
//! (accounts/usage_only/sealed.rs) and the Linear keys and Jira sign-ins
//! (work_mode/credentials_sealed.rs). Each plain file gets a `<name>.vault.json` beside it, 0600,
//! whose tokens are sealed with the vault (crate::vault) and which records the stamp of the plain
//! file it was made from.
//!
//! CDXC:Security 2026-11-29 WHY:
//! People can go back to the version they had (user decision 2026-11-17, ai/database-rules.md), and an older gxserver reads these tokens only from the plain files. So moving them into the vault takes two releases: this one (the first after 12.6.0) keeps every plain file exactly as before (written on every save, emptied on every remove, and still what reads use) and keeps a sealed copy in step with it. Remove the plain files only in a later release whose `noGoBackBelow` (release-go-back.json) is this release or newer, so no version people can go back to needs them: that release seals what the plain files hold one last time (they win, as below), then reads only the sealed copy, answers "can't open the vault now" apart from "no token" (a locked Keychain must not read as signed out, flip the tracker or remove the team's copy of a key) and deletes the plain files. Until then the plain file is the one truth: every Ghostex writes it, an older one writes only it, so when the two disagree (a sign-in an older Ghostex changed after going back, a save while the Keychain was locked) the plain file wins and the sealed copy is made again from it. A sealed copy whose stamp no longer matches its plain file is out of date and is never read; it is remade on the next save or start, and deleted whenever it can't be remade, so a token removed from the plain file never lingers in it. Making it never holds up a save or gxserver's start: every save deletes the old copy under the file's lock, then the copy is sealed on its own thread with the lock released and written only if the plain file is still the version it sealed. Sealing may wait on the macOS Keychain: the first key can take three `security` calls (look up, add, read back), each with its own ten-second limit, so up to thirty seconds; later seals use the cached key.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};

/// What identifies one version of a plain file: a SHA-256 digest of its bytes. `None` when it
/// isn't there (or can't be read).
///
/// CDXC:Security 2026-11-29 WHY:
/// The stamp was size, modification time and inode, and a repeat of it was trusted: two same-size saves inside one file-time tick (Copilot and Cursor tokens renewed back to back on Windows, or three on ext4 with the inode reused) left an older token in a copy that read as in step. Only the bytes tell two versions apart. The digest is of a file that sits 0600 beside the copy and holds high-entropy tokens, so it gives nothing away the plain file doesn't.
pub(crate) fn plain_stamp(path: &Path) -> Option<String> {
    use sha2::{Digest as _, Sha256};
    let bytes = fs::read(path).ok()?;
    Some(format!("sha256:{}", hex::encode(Sha256::digest(&bytes))))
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

/// Where a JSON file stopped reading ("at line N, column M"), for "<file> can't be read …": it
/// never quotes the file, since serde's own message can carry a piece of it and these files hold
/// tokens, and it covers a file that is valid JSON of the wrong shape as well as broken JSON.
pub(crate) fn parse_error_place(error: &serde_json::Error) -> String {
    format!("at line {}, column {}", error.line(), error.column())
}

/// Remakes the sealed copy at `sealed` when it is out of step with `plain`. `read` reads the plain
/// file and runs under `lock`; `seal` turns what it read and its stamp into the copy's body and runs
/// with the lock released; the body is written under the lock only while the plain file is still
/// the version it sealed. Whenever the copy can't be remade (the read, the seal or the write
/// failed) an out-of-date copy is deleted.
pub(crate) fn refresh<T>(
    plain: &Path,
    sealed: &Path,
    lock: fn() -> MutexGuard<'static, ()>,
    read: impl FnOnce() -> Result<T, String>,
    seal: impl FnOnce(T, String) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    let (stamp, value) = {
        let _guard = lock();
        if in_step(plain, sealed) {
            return Ok(());
        }
        let Some(stamp) = plain_stamp(plain) else {
            return remove(sealed).map_err(|error| error.to_string());
        };
        match read() {
            Ok(value) => (stamp, value),
            Err(reason) => {
                let _ = remove(sealed);
                return Err(reason);
            }
        }
    };
    let body = seal(value, stamp.clone());
    let _guard = lock();
    let result = match body {
        Ok(body) if plain_stamp(plain).as_deref() == Some(stamp.as_str()) => {
            write_private(sealed, &body).map_err(|error| error.to_string())
        }
        // The plain file was saved again meanwhile; that save remakes the copy.
        Ok(_) => Ok(()),
        Err(reason) => Err(reason),
    };
    if result.is_err() && !in_step(plain, sealed) {
        let _ = remove(sealed);
    }
    result
}

/// Runs `job` (a [`refresh`]) on its own thread, so a save never waits on the vault. Requests for a
/// copy whose job is still running are folded into one more run after it.
pub(crate) fn refresh_soon(sealed: PathBuf, job: impl Fn() + Send + 'static) {
    static RUNNING: Mutex<BTreeMap<PathBuf, bool>> = Mutex::new(BTreeMap::new());
    fn running() -> MutexGuard<'static, BTreeMap<PathBuf, bool>> {
        RUNNING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    /// Frees the copy's entry if its job panics, so later saves start a new run.
    struct Entry(Option<PathBuf>);
    impl Drop for Entry {
        fn drop(&mut self) {
            if let Some(key) = self.0.take() {
                running().remove(&key);
            }
        }
    }
    {
        let mut running = running();
        if let Some(again) = running.get_mut(&sealed) {
            *again = true;
            return;
        }
        running.insert(sealed.clone(), false);
    }
    let mut entry = Entry(Some(sealed.clone()));
    let spawned = std::thread::Builder::new()
        .name("gx-sealed-copy".to_string())
        .spawn(move || loop {
            job();
            let mut running = running();
            let again = entry
                .0
                .as_ref()
                .and_then(|key| running.get_mut(key))
                .is_some_and(|again| std::mem::take(again));
            if !again {
                // Removed while holding the map's lock, so no request lands in between.
                if let Some(key) = entry.0.take() {
                    running.remove(&key);
                }
                break;
            }
        });
    // A thread that never starts drops `job` and its `Entry`, which frees the copy's entry.
    let _ = spawned;
}

/// Logs why a sealed copy couldn't be made. The reasons are fixed words, file positions and vault
/// messages, never a file's text.
pub(crate) fn log_deferred(logger: &GxserverLogger, event: &str, reason: String) {
    let _ = logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: event.to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(reason),
        details: None,
    });
}
