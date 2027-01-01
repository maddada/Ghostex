//! The sign-ins choice and the outside-chats switch as gxserver holds them while the app's settings
//! file doesn't say them yet: a value settings sync or the phone brought while the desktop app was
//! closed, or the last answer from before a damaged file was restored. gxserver reads the held
//! value over the file's until the file agrees, and settings sync hands it to the app every round
//! until the app has saved it (settings_sync/engine.rs).
//!
//! CDXC:AgentDataAccess 2026-11-29 WHY: Coordinator, on the user's behalf (re-check of #841, N1-N3):
//! gxserver first wrote these into the app's file itself, but on Windows with WSL the app copies
//! its own file over that copy (settings_mirror.rs), so the old value came back and settings sync
//! read it as a new edit made here, sending Allow out over everyone's Don't allow. So gxserver
//! never writes the app's file for these: it holds them in its own state. A file that goes back to
//! what it said when the hold began, or a sign-ins choice older than the held one, is the file not
//! having caught up, never a new edit; any other value is a choice made here and ends the hold. A
//! damaged settings file restored from an old copy, or set aside for defaults, keeps the last
//! answer gxserver read the same way, so "no choice" can't turn Don't allow back into reading.
//! SEE-ALSO: server/src/agent_data_access.rs, server/src/settings_sync/engine.rs
//! (`GXSERVER_APPLIES`), server/src/headless_settings.rs (`save_synced_data_access`),
//! apps/desktop/src/windows_terminal_backend/platform/settings_mirror.rs.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::agent_data_access::{OUTSIDE_CHATS_SETTING, SIGN_INS_SETTING};
use crate::paths::GxserverPaths;

/// The settings gxserver holds.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: Broadcast mode and its auto-on marker are held the same
/// way, so a computer whose app is closed still follows the switch from its other computers and the
/// phone (its agents' note, its pushes, its Live pages and tray), and the app takes the value when
/// it opens (settings_sync/engine.rs `undelivered`).
pub(crate) const HELD_KEYS: [&str; 5] = [
    SIGN_INS_SETTING,
    OUTSIDE_CHATS_SETTING,
    crate::session_chat_notice::BROADCAST_MODE_SETTING,
    crate::session_chat_notice::BROADCAST_MODE_AUTO_SETTING,
    crate::agents::picture_rule::PICTURES_SETTING,
];

const HELD_FILE_NAME: &str = "held-settings.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeldState {
    /// Values the app's file doesn't say yet, by setting.
    #[serde(default)]
    holds: BTreeMap<String, Hold>,
    /// The last answer read for each setting, held again after a damaged file was repaired.
    #[serde(default)]
    known: BTreeMap<String, Value>,
    /// The newest `.corrupt-` copy seen beside the settings file.
    #[serde(default)]
    repair_seen: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Hold {
    value: Value,
    /// What the file said when the hold began (`None`: the setting wasn't in it, or was at its
    /// default).
    was: Option<Value>,
}

static HELD: Mutex<()> = Mutex::new(());

/// How long a reader waits for another process's lock on the held values before giving up.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
/// How long checks then answer "not allowed" at once, unless the lock is free again.
const GIVE_UP_FOR: std::time::Duration = std::time::Duration::from_secs(10);

/// The held values are changed by one reader at a time, in this process (`HELD`) and across
/// processes (a lock on `held-settings.json.lock`): gxserver and the `ghostex` CLI both read the
/// settings through here and both rewrite the held file.
struct OneAtATime {
    _in_process: std::sync::MutexGuard<'static, ()>,
    _across_processes: Option<std::fs::File>,
}

/// Takes the lock, waiting at most [`LOCK_WAIT`] for another process that holds it. A process
/// that hangs while holding it must not stall every sign-in and Find check, so the wait ends in
/// a `TimedOut` error, which every reader takes as Don't allow for that check
/// (CDXC:AgentDataAccess 2026-11-29 in this file).
fn one_at_a_time(paths: &GxserverPaths) -> std::io::Result<OneAtATime> {
    let in_process = HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let lock_path = paths.app_state_dir.join(format!("{HELD_FILE_NAME}.lock"));
    let _ = std::fs::create_dir_all(&paths.app_state_dir);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .ok();
    // After a wait that ran out, checks answer at once for a while instead of each waiting again.
    static GAVE_UP_UNTIL: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let gave_up = |until: Option<std::time::Instant>| {
        *GAVE_UP_UNTIL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = until;
    };
    let timed_out = || {
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "the held settings are locked by another process",
        )
    };
    if GAVE_UP_UNTIL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .is_some_and(|until| std::time::Instant::now() < until)
    {
        if let Some(file) = file.as_ref().filter(|file| file.try_lock().is_ok()) {
            gave_up(None);
            let _ = file.unlock();
        } else {
            return Err(timed_out());
        }
    }
    let deadline = std::time::Instant::now() + LOCK_WAIT;
    let across_processes = match file {
        Some(file) => loop {
            match file.try_lock() {
                Ok(()) => break Some(file),
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    static LOGGED: std::sync::atomic::AtomicBool =
                        std::sync::atomic::AtomicBool::new(false);
                    if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        crate::shared_settings_file::log_problems(
                            paths,
                            &["another process held held-settings.json.lock for over 3 seconds; reading the sign-ins as not allowed until it lets go".to_string()],
                        );
                    }
                    gave_up(Some(std::time::Instant::now() + GIVE_UP_FOR));
                    return Err(timed_out());
                }
                // A folder that can't be locked (some network file systems): one at a time in this
                // process only, as before the cross-process lock.
                Err(std::fs::TryLockError::Error(_)) => break None,
            }
        },
        None => None,
    };
    Ok(OneAtATime {
        _in_process: in_process,
        _across_processes: across_processes,
    })
}

fn held_path(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join(HELD_FILE_NAME)
}

fn settings_path(paths: &GxserverPaths) -> PathBuf {
    paths
        .app_config_dir
        .join(crate::shared_settings_file::SETTINGS_FILE_NAME)
}

/// The held file's time and size, for a reader that caches what it read.
pub(crate) fn stamp(paths: &GxserverPaths) -> Option<(std::time::SystemTime, u64)> {
    let meta = std::fs::metadata(held_path(paths)).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn load(paths: &GxserverPaths) -> HeldState {
    std::fs::read(held_path(paths))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn store(paths: &GxserverPaths, state: &HeldState) -> Result<(), String> {
    let path = held_path(paths);
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("Could not create {}: {error}", folder.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|error| format!("Could not encode {}: {error}", path.display()))?;
    ghostex_paths::durable_file::write_durably(&path, &bytes)
        .map_err(|error| format!("Could not save {}: {error}", path.display()))
}

/// A sign-ins choice made before the held one: the file not having caught up. The times are
/// compared as milliseconds, since the phone writes them with milliseconds and the desktop in
/// whole seconds, which sort wrong as text.
fn older_choice(key: &str, file: Option<&Value>, held: &Value) -> bool {
    let at = |value: &Value| {
        let at = value.get("at").and_then(Value::as_str)?;
        Some(
            chrono::DateTime::parse_from_rfc3339(at)
                .ok()?
                .timestamp_millis(),
        )
    };
    key == SIGN_INS_SETTING
        && match (file.and_then(at), at(held)) {
            (Some(file_at), Some(held_at)) => file_at < held_at,
            _ => false,
        }
}

/// A setting as the readers take it: one at its default is the same as one not in the file, so a
/// file that "went back" is recognized whichever way it says the default.
fn saved_value(key: &str, value: Option<&Value>) -> Option<Value> {
    let default = ghostex_settings_catalog::default_value(key)
        .map(|default| ghostex_settings_catalog::ToJson::to_json(default).to_value());
    value
        .filter(|value| Some(*value) != default.as_ref())
        .cloned()
}

/// Holds the settings of `patch` that are [`HELD_KEYS`] until the app's file says them.
pub(crate) fn hold(paths: &GxserverPaths, patch: &Map<String, Value>) -> Result<(), String> {
    let _one_at_a_time = one_at_a_time(paths).map_err(|error| error.to_string())?;
    let file = ghostex_paths::settings_file::read(&settings_path(paths))
        .ok()
        .and_then(|read| read.object);
    let mut state = load(paths);
    let before = state.clone();
    for key in HELD_KEYS {
        // Only the shapes the app saves: nothing malformed is held, so nothing reads as "no choice".
        // and "no choice" never replaces a choice.
        let Some(value) = patch
            .get(key)
            .filter(|value| ghostex_gx_core::settings_patch_value_allowed(key, value))
            .filter(|value| {
                !(key == SIGN_INS_SETTING && value.as_object().is_some_and(Map::is_empty))
            })
        else {
            continue;
        };
        let in_file = saved_value(key, file.as_ref().and_then(|file| file.get(key)));
        if in_file == saved_value(key, Some(value)) {
            state.holds.remove(key);
        } else {
            // A hold on top of a hold keeps what the file said before the first one.
            let was = state
                .holds
                .get(key)
                .map_or_else(|| in_file.clone(), |hold| hold.was.clone());
            state.holds.insert(
                key.to_string(),
                Hold {
                    value: value.clone(),
                    was,
                },
            );
        }
        state.known.insert(key.to_string(), value.clone());
    }
    if state != before {
        store(paths, &state)?;
    }
    Ok(())
}

/// Whether a value of `patch` is still held as it was delivered (a newer round's hold of the same
/// setting doesn't count).
pub(crate) fn still_held(paths: &GxserverPaths, patch: &Map<String, Value>) -> bool {
    !held_part(paths, patch).is_empty()
}

/// The values of `patch` still held as they were delivered, and nothing else: what a queued
/// retry may still hand the app.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: a retry carries every held key of its round. When one of
/// them was released meanwhile (the value was changed in the open app, which wins) and another is
/// still held, sending the whole retry put the released value back.
pub(crate) fn held_part(paths: &GxserverPaths, patch: &Map<String, Value>) -> Map<String, Value> {
    let Ok(_one_at_a_time) = one_at_a_time(paths) else {
        return patch.clone();
    };
    let state = load(paths);
    patch
        .iter()
        .filter(|(key, value)| {
            state
                .holds
                .get(key.as_str())
                .is_some_and(|hold| hold.value == **value)
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Ends the holds of `patch` the open app took but whose value its file never came to say (it was
/// changed in the app right after, or the copy failed): the open app's file counts from here on.
/// A hold of a newer value (a later round's) is left for its own delivery.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: synced values gxserver applies are held as soon as a round
/// takes them, under the sync lock (settings_sync/engine.rs), so the next round sees them whether or
/// not the app is open. Ending the hold on the app's answer alone was too early on Windows with WSL:
/// the app answers before its copy of the file reaches WSL (settings_mirror.rs), the next round read
/// the old value as a new edit and sent it everywhere. So the hold ends the ordinary way, when the
/// file gxserver reads says the value (`read_with_held`), and only a file that never does within a
/// few seconds (a change made in the app meanwhile wins) ends it here.
pub(crate) fn release(paths: &GxserverPaths, patch: &Map<String, Value>) -> Result<(), String> {
    let _one_at_a_time = one_at_a_time(paths).map_err(|error| error.to_string())?;
    let mut state = load(paths);
    let before = state.clone();
    for key in HELD_KEYS {
        if state
            .holds
            .get(key)
            .is_some_and(|hold| patch.get(key) == Some(&hold.value))
        {
            state.holds.remove(key);
        }
    }
    if state != before {
        store(paths, &state)?;
    }
    Ok(())
}

/// The settings file as gxserver reads it: the held values over the file's, after ending the holds
/// the file has caught up with and holding the last answers again when the file was repaired. An
/// error means the file couldn't be read; the caller keeps what it read last.
pub(crate) fn read_with_held(paths: &GxserverPaths) -> std::io::Result<Option<Value>> {
    let _one_at_a_time = one_at_a_time(paths)?;
    let path = settings_path(paths);
    let read = ghostex_paths::settings_file::read(&path)?;
    crate::shared_settings_file::log_problems(paths, &read.problems);
    let mut state = load(paths);
    let before = state.clone();
    let newest = ghostex_paths::settings_file::newest_corrupt_copy(&path).and_then(|copy| {
        copy.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    });
    // This read repaired the file, or another reader did since gxserver last looked.
    let repaired = !read.problems.is_empty() || (newest.is_some() && newest != state.repair_seen);
    state.repair_seen = newest;
    let mut settings = read.object;
    // The app's file caught up with a held Broadcast mode switch in this read.
    let mut switch_caught_up = false;
    for key in HELD_KEYS {
        let in_file = settings.as_ref().and_then(|file| file.get(key)).cloned();
        // Compared with a missing setting and its default as one (`saved_value`).
        let saved = saved_value(key, in_file.as_ref());
        if repaired && !state.holds.contains_key(key) {
            if let Some(known) = state
                .known
                .get(key)
                .filter(|known| saved_value(key, Some(*known)) != saved)
            {
                state.holds.insert(
                    key.to_string(),
                    Hold {
                        value: known.clone(),
                        was: saved.clone(),
                    },
                );
            }
        }
        let held = state.holds.get(key).cloned();
        let value = match held {
            Some(hold) if saved == saved_value(key, Some(&hold.value)) => {
                state.holds.remove(key);
                switch_caught_up |= key == crate::session_chat_notice::BROADCAST_MODE_SETTING;
                in_file
            }
            // CDXC:ScreenshotMode 2026-12-16 WHY: the app saves its whole file at once, so once it
            // says the held switch the app has written it since the hold began, and its marker is
            // the app's own: a marker cleared there (Broadcast mode taken over by hand before the
            // synced value arrived) must not be put back, or the end of a phone recording would
            // turn off a switch the user turned on. The switch is held before the marker
            // (HELD_KEYS order).
            Some(_)
                if switch_caught_up
                    && key == crate::session_chat_notice::BROADCAST_MODE_AUTO_SETTING =>
            {
                state.holds.remove(key);
                in_file
            }
            Some(hold)
                if saved == saved_value(key, hold.was.as_ref())
                    || older_choice(key, in_file.as_ref(), &hold.value) =>
            {
                settings
                    .get_or_insert_with(Map::new)
                    .insert(key.to_string(), hold.value.clone());
                Some(hold.value)
            }
            // Something else: a choice made here, which ends the hold.
            Some(_) => {
                state.holds.remove(key);
                in_file
            }
            None => in_file,
        };
        match value {
            Some(value) => state.known.insert(key.to_string(), value),
            None => state.known.remove(key),
        };
    }
    if state != before {
        if let Err(error) = store(paths, &state) {
            crate::shared_settings_file::log_problems(paths, &[error]);
        }
    }
    Ok(settings.map(Value::Object))
}

/// `settings` with the held values over the file's, for a reader that read the file itself
/// (settings sync). With no file (a damaged one set aside), only what gxserver holds. `Err` only
/// when another process holds the lock too long: the caller skips this step rather than read the
/// file without the held values, which could count a reverted file as an edit.
pub(crate) fn with_held(
    paths: &GxserverPaths,
    settings: Option<Value>,
) -> std::io::Result<Option<Value>> {
    let held = match read_with_held(paths) {
        Ok(held) => held,
        Err(error) if error.kind() == std::io::ErrorKind::TimedOut => return Err(error),
        Err(_) => return Ok(settings),
    };
    let Some(mut settings) = settings else {
        return Ok(held);
    };
    if let (Some(held), Some(object)) = (held, settings.as_object_mut()) {
        for key in HELD_KEYS {
            match held.get(key) {
                Some(value) => object.insert(key.to_string(), value.clone()),
                None => object.remove(key),
            };
        }
    }
    Ok(Some(settings))
}

/// The held values the app's file doesn't say yet, for settings sync to hand to the app.
pub(crate) fn undelivered(paths: &GxserverPaths) -> Map<String, Value> {
    let _ = read_with_held(paths);
    let Ok(_one_at_a_time) = one_at_a_time(paths) else {
        return Map::new();
    };
    load(paths)
        .holds
        .into_iter()
        .map(|(key, hold)| (key, hold.value))
        .collect()
}
