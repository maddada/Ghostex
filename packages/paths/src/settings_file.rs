//! Reading and saving the shared settings file (`native-sidebar-settings.json`).

use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{Map, Value};

use crate::durable_file::{remove_stale_temporary_files, retry_while_busy, write_durably};

/// The last good copy is refreshed at most this often.
const BACKUP_INTERVAL: Duration = Duration::from_secs(60 * 60);
const MAX_CORRUPT_COPIES: usize = 5;
/// An editor that saves in place empties the file first; a read caught in that moment is not damage.
const IN_PLACE_SAVE_GRACE: Duration = Duration::from_millis(100);

#[derive(Debug, Default)]
pub struct SettingsRead {
    /// `None` when there is no settings file: a first run, or a damaged file with no good copy to
    /// restore, which has been set aside.
    pub object: Option<Map<String, Value>>,
    /// The bytes `object` was parsed from.
    pub bytes: Vec<u8>,
    /// Damage found and what was done about it, for the caller's error log. Empty almost always.
    pub problems: Vec<String>,
}

/// Written into the existing fresh-install marker by whichever process starts first.
/// Sync needs to distinguish this install's starting value from a user edit on an older one.
pub const SPACES_OPT_IN_INSTALL: &str = "fresh install, native defaults applied, Spaces off";

/// Whether anything beside the settings file `path` says that Ghostex was used on this computer: an
/// earlier copy of that file, or what the first macOS app kept its settings in. Asked where a
/// missing settings file alone would make an old install look new; what can't be read counts as yes.
pub fn used_before(path: &Path, home_dir: &Path) -> bool {
    [
        sibling(path, ".bak"),
        home_dir.join("Library/WebKit/com.madda.ghostex.host"),
    ]
    .iter()
    .any(|trace| !matches!(trace.try_exists(), Ok(false)))
}

impl SettingsRead {
    /// Only the first launch can seed opt-in defaults. A repaired file or an interrupted
    /// onboarding still belongs to an existing profile, even if there is no saved value.
    pub fn is_first_setup(&self, state_dir: &Path, new_database: bool) -> bool {
        new_database
            && self.object.is_none()
            && self.problems.is_empty()
            && matches!(
                state_dir
                    .join("gpui-first-run-onboarding-state.json")
                    .try_exists(),
                Ok(false)
            )
    }
}

/// Reads the settings file, repairing it first when it exists but is not a JSON object.
///
/// An error means the system refused the read, so the settings are unknown: the caller must not
/// treat that as empty, and must not save anything built from it. A missing file is not an error.
///
/// CDXC:Settings 2026-10-31 WHY:
/// After the power-loss wipe the app read the damaged file as an empty object, as if it were a first run, and the next save wrote those defaults over everything. A damaged file is now copied to `<file>.corrupt-<time>` (the newest five are kept) and replaced by `<file>.bak`. Restoring the last good copy is crash recovery, not a fallback hiding a bug of ours: the cause is outside the app, and it costs at most the last hour of changes (see [`save`]). With no good copy the file is set aside and Ghostex starts on defaults, so nothing is overwritten. A missing file is deliberately not restored, because deleting it is how a person starts over.
/// SEE-ALSO: packages/paths/src/durable_file.rs.
pub fn read(path: &Path) -> io::Result<SettingsRead> {
    read_inner(path, false)
}

fn read_inner(path: &Path, holds_lock: bool) -> io::Result<SettingsRead> {
    let bytes = match retry_while_busy(|| fs::read(path)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(SettingsRead::default()),
        Err(error) => return Err(error),
    };
    match parse_object(&bytes) {
        Some(object) => Ok(SettingsRead {
            object: Some(object),
            bytes,
            problems: Vec::new(),
        }),
        None => repair_inner(path, holds_lock),
    }
}

/// Saves `bytes` as the settings file through [`write_durably`], returning problems for the
/// caller's error log. It refuses when the current file cannot be read, and keeps a copy of a
/// current file that does not parse, so nothing is ever written over a file it could not check.
///
/// CDXC:Settings 2026-10-31 WHY:
/// `<file>.bak` holds the file as it was on disk before this save, already proven to parse, and is refreshed at most hourly. Mirroring every save would let one bad save destroy the only copy straight away, and would double the flushes of a burst of saves such as stepping the zoom.
pub fn save(path: &Path, bytes: &[u8]) -> io::Result<Vec<String>> {
    let _lock = lock(path);
    save_unlocked(path, bytes)
}

/// Performs a locked read-modify-write of the settings file so concurrent writers across
/// processes serialize across both the read and the write.
pub fn update<T, F>(path: &Path, mutate: F) -> io::Result<(T, Vec<String>)>
where
    F: FnOnce(SettingsRead) -> io::Result<(T, Vec<u8>)>,
{
    let _lock = lock(path);
    let read = read_inner(path, true)?;
    let (value, bytes) = mutate(read)?;
    let problems = save_unlocked(path, &bytes)?;
    Ok((value, problems))
}

fn save_unlocked(path: &Path, bytes: &[u8]) -> io::Result<Vec<String>> {
    let mut problems = Vec::new();
    let mut before = None;
    match retry_while_busy(|| fs::read(path)) {
        Ok(previous) if parse_object(&previous).is_some() => {
            refresh_backup(path, &previous, &mut problems);
            before = parse_object(&previous);
        }
        Ok(previous) => {
            let copy = keep_corrupt_copy(path, &previous)?;
            problems.push(format!(
                "{} was damaged ({} bytes) when a save arrived; kept it as {}.",
                file_name(path),
                previous.len(),
                file_name(&copy)
            ));
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    count_switch_offs(path, &before.unwrap_or_default(), bytes, &mut problems);
    write_durably(path, bytes)?;
    Ok(problems)
}

/// Switches whose every turn-off (`true` to anything else, or the first `false`) [`save`] counts in
/// `<settings file>.offs`, a JSON object of counts by key. The first `false` counts too, so an "off"
/// on a switch that was never on is still known when the settings file is lost later.
///
/// CDXC:GhostexApps 2026-11-26 WHY:
/// Fable's re-review of 970a63ba9: gxserver drops every Ghostex Apps launch token when its settings watch reads the switch off, but the watch reads at most once a second, so turning the switch off and on again between two reads left an open app's token working. Every writer of the settings file (the desktop app, and gxserver itself on a computer without it) saves through here, so a count of turn-offs kept beside the file is a generation number no read can miss: gxserver binds each token to the count it was minted under (server/src/ghostex_apps/tokens.rs).
const COUNTED_SWITCH_OFFS: &[&str] = &["ghostexAppsEnabled", "remoteScreenEnabled"];

/// Hold the settings writer lock until a conditional change to a separate file commits.
/// Do not call settings readers or writers while holding the returned guard.
pub fn lock_enabled_switch(path: &Path, key: &str) -> io::Result<Option<(fs::File, u64)>> {
    let guard = lock(path).ok_or_else(|| io::Error::other("cannot lock settings"))?;
    let enabled = read_inner(path, true)?
        .object
        .and_then(|settings| settings.get(key).and_then(Value::as_bool))
        == Some(true);
    if !enabled {
        return Ok(None);
    }
    let offs = switch_offs_checked(path, key)?;
    Ok(Some((guard, offs)))
}

/// How many times `key` was turned off through [`save`]; returns `Ok(0)` when the turn-off
/// file does not exist yet and `Err` when reading or parsing it fails, so callers can tell a
/// refused read apart from epoch `0`.
pub fn switch_offs_checked(path: &Path, key: &str) -> io::Result<u64> {
    let offs_path = sibling(path, ".offs");
    let bytes = match retry_while_busy(|| fs::read(&offs_path)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let counts = parse_object(&bytes).ok_or_else(|| {
        io::Error::new(
            ErrorKind::InvalidData,
            format!("{} is not a JSON object", file_name(&offs_path)),
        )
    })?;
    Ok(counts.get(key).and_then(Value::as_u64).unwrap_or(0))
}

/// How many times `key` was turned off through [`save`]; 0 when never or when unreadable.
pub fn switch_offs(path: &Path, key: &str) -> u64 {
    switch_offs_checked(path, key).unwrap_or(0)
}

fn count_switch_offs(
    path: &Path,
    before: &Map<String, Value>,
    after: &[u8],
    problems: &mut Vec<String>,
) {
    let after = parse_object(after).unwrap_or_default();
    let is = |settings: &Map<String, Value>, key: &str, value: bool| {
        settings.get(key) == Some(&Value::Bool(value))
    };
    let turned_off: Vec<&str> = COUNTED_SWITCH_OFFS
        .iter()
        .copied()
        .filter(|key| {
            let left_on = is(before, key, true) && !is(&after, key, true);
            left_on || (is(&after, key, false) && !is(before, key, false))
        })
        .collect();
    if turned_off.is_empty() {
        return;
    }
    let offs_path = sibling(path, ".offs");
    let mut counts = fs::read(&offs_path)
        .ok()
        .and_then(|bytes| parse_object(&bytes))
        .unwrap_or_default();
    for key in turned_off {
        let next = counts.get(key).and_then(Value::as_u64).unwrap_or(0) + 1;
        counts.insert(key.to_string(), Value::from(next));
    }
    let bytes = serde_json::to_vec(&Value::Object(counts)).unwrap_or_default();
    if let Err(error) = write_durably(&offs_path, &bytes) {
        problems.push(format!(
            "Could not count a switch turned off in {}: {error}.",
            file_name(&offs_path)
        ));
    }
}

fn refresh_backup(path: &Path, previous: &[u8], problems: &mut Vec<String>) {
    let backup = sibling(path, ".bak");
    let due = fs::metadata(&backup)
        .and_then(|metadata| metadata.modified())
        .map_or(true, |modified| {
            modified
                .elapsed()
                .map_or(true, |age| age >= BACKUP_INTERVAL)
        });
    if !due {
        return;
    }
    if let Err(error) = write_durably(&backup, previous) {
        problems.push(format!("could not refresh {}: {error}", file_name(&backup)));
    }
    remove_stale_temporary_files(path, BACKUP_INTERVAL);
}

fn repair_inner(path: &Path, holds_lock: bool) -> io::Result<SettingsRead> {
    std::thread::sleep(IN_PLACE_SAVE_GRACE);
    let _lock = if holds_lock { None } else { lock(path) };
    // Another thread or process may have finished the same repair while this one waited.
    let bytes = match retry_while_busy(|| fs::read(path)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(SettingsRead::default()),
        Err(error) => return Err(error),
    };
    if let Some(object) = parse_object(&bytes) {
        return Ok(SettingsRead {
            object: Some(object),
            bytes,
            problems: Vec::new(),
        });
    }
    let copy = keep_corrupt_copy(path, &bytes)?;
    let backup = sibling(path, ".bak");
    let good_copy = fs::read(&backup).ok().and_then(|backup_bytes| {
        let object = parse_object(&backup_bytes)?;
        Some((object, backup_bytes))
    });
    let Some((object, backup_bytes)) = good_copy else {
        retry_while_busy(|| fs::remove_file(path))?;
        return Ok(SettingsRead {
            object: None,
            bytes: Vec::new(),
            problems: vec![format!(
                "{} was damaged ({} bytes) and {} holds no good copy; kept the damaged file as {} and started on defaults.",
                file_name(path),
                bytes.len(),
                file_name(&backup),
                file_name(&copy)
            )],
        });
    };
    write_durably(path, &backup_bytes)?;
    let byte_word = if bytes.len() == 1 { "byte" } else { "bytes" };
    let setting_word = if object.len() == 1 {
        "setting"
    } else {
        "settings"
    };
    let problems = vec![format!(
        "{} was damaged ({} {byte_word}); kept it as {} and restored {} ({} {setting_word}).",
        file_name(path),
        bytes.len(),
        file_name(&copy),
        file_name(&backup),
        object.len()
    )];
    Ok(SettingsRead {
        object: Some(object),
        bytes: backup_bytes,
        problems,
    })
}

fn parse_object(bytes: &[u8]) -> Option<Map<String, Value>> {
    // Windows PowerShell's `Set-Content -Encoding UTF8` and old Notepad save a byte order mark.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match serde_json::from_slice(bytes).ok()? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// Copies damaged bytes to `<file>.corrupt-<time>`, reusing the newest copy when it already holds
/// these bytes so a repair that keeps failing cannot fill the folder, and keeps the newest few.
pub fn keep_corrupt_copy(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let mut copies = corrupt_copies(path);
    if let Some(newest) = copies.last() {
        if fs::read(newest).is_ok_and(|existing| existing == bytes) {
            return Ok(newest.clone());
        }
    }
    let stamp = utc_stamp(SystemTime::now());
    let mut copy = sibling(path, &format!(".corrupt-{stamp}"));
    let mut attempt = 1;
    while copy.exists() {
        copy = sibling(path, &format!(".corrupt-{stamp}-{attempt}"));
        attempt += 1;
    }
    write_durably(&copy, bytes)?;
    copies.push(copy.clone());
    let excess = copies.len().saturating_sub(MAX_CORRUPT_COPIES);
    for old in copies.drain(..excess) {
        let _ = fs::remove_file(old);
    }
    Ok(copy)
}

/// The newest `<file>.corrupt-<time>` copy a repair kept, so a reader that didn't make the repair
/// itself (another process read the file first) can still tell one happened.
pub fn newest_corrupt_copy(path: &Path) -> Option<PathBuf> {
    corrupt_copies(path).pop()
}

/// The existing corrupt copies, oldest first: their time stamps sort as text.
fn corrupt_copies(path: &Path) -> Vec<PathBuf> {
    let prefix = format!("{}.corrupt-", file_name(path));
    let mut copies: Vec<PathBuf> = path
        .parent()
        .and_then(|parent| fs::read_dir(parent).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
        .map(|entry| entry.path())
        .collect();
    copies.sort();
    copies
}

/// Serializes saves and repairs between threads and processes, because gxserver, the CLI and the
/// app can all find the same damage at once. Released when the file is closed, so a crash cannot
/// leave it stuck. Best effort: a filesystem without locks must not stop settings being saved.
fn lock(path: &Path) -> Option<fs::File> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(sibling(path, ".lock"))
        .ok()?;
    file.lock().ok()?;
    Some(file)
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `20261031-131335`: UTC, and usable in a file name on every platform.
fn utc_stamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        second_of_day / 3_600,
        second_of_day % 3_600 / 60,
        second_of_day % 60
    )
}

#[cfg(test)]
mod switch_off_tests {
    use super::*;

    #[test]
    fn counts_each_turn_off_of_a_counted_switch() {
        let dir = std::env::temp_dir().join(format!("ghostex-paths-offs-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("native-sidebar-settings.json");
        let key = "ghostexAppsEnabled";
        save(&path, br#"{"ghostexAppsEnabled": true}"#).unwrap();
        assert_eq!(switch_offs(&path, key), 0);
        // Off then on again, faster than anyone polling the file could see.
        save(&path, br#"{"ghostexAppsEnabled": false}"#).unwrap();
        save(&path, br#"{"ghostexAppsEnabled": true}"#).unwrap();
        assert_eq!(switch_offs(&path, key), 1);
        save(&path, br#"{"ghostexAppsEnabled": true, "theme": "dark"}"#).unwrap();
        save(&path, br#"{"theme": "dark"}"#).unwrap();
        assert_eq!(switch_offs(&path, key), 2);
        save(&path, br#"{"theme": "light"}"#).unwrap();
        assert_eq!(switch_offs(&path, key), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn counts_the_first_off_of_a_switch_that_was_never_on() {
        let dir =
            std::env::temp_dir().join(format!("ghostex-paths-first-off-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("native-sidebar-settings.json");
        let key = "remoteScreenEnabled";
        save(&path, br#"{"theme": "dark"}"#).unwrap();
        assert_eq!(switch_offs(&path, key), 0);
        save(&path, br#"{"remoteScreenEnabled": false}"#).unwrap();
        assert_eq!(switch_offs(&path, key), 1);
        // The same "off" saved again with something else is not another one.
        save(&path, br#"{"remoteScreenEnabled": false, "theme": "dark"}"#).unwrap();
        assert_eq!(switch_offs(&path, key), 1);
        // Said while the file was damaged, or as the first thing in a new one.
        fs::write(&path, "{").unwrap();
        save(&path, br#"{"remoteScreenEnabled": false}"#).unwrap();
        assert_eq!(switch_offs(&path, key), 2);
        fs::remove_file(&path).unwrap();
        save(&path, br#"{"remoteScreenEnabled": false}"#).unwrap();
        assert_eq!(switch_offs(&path, key), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn switch_offs_checked_distinguishes_missing_from_unreadable() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir =
            std::env::temp_dir().join(format!("ghostex-paths-offs-checked-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("native-sidebar-settings.json");
        let key = "remoteScreenEnabled";

        // Missing .offs file -> Ok(0).
        assert_eq!(switch_offs_checked(&path, key).unwrap(), 0);

        save(&path, br#"{"remoteScreenEnabled": true}"#).unwrap();
        save(&path, br#"{"remoteScreenEnabled": false}"#).unwrap();
        save(&path, br#"{"remoteScreenEnabled": true}"#).unwrap();
        assert_eq!(switch_offs_checked(&path, key).unwrap(), 1);

        // Temporarily unreadable .offs file -> Err, never Ok(0).
        let offs = sibling(&path, ".offs");
        fs::set_permissions(&offs, fs::Permissions::from_mode(0o000)).unwrap();
        let res = switch_offs_checked(&path, key);
        let guard_res = lock_enabled_switch(&path, key);
        fs::set_permissions(&offs, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(res.is_err());
        assert!(guard_res.is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
