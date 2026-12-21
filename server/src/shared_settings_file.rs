//! gxserver's and the CLI's read of the desktop's shared settings file. They only read it; the
//! desktop's settings service is its one writer, through the same `ghostex_paths::settings_file`,
//! except on a computer no desktop app ever saved settings on (headless_settings.rs).
//!
//! CDXC:Settings 2026-10-31 WHY:
//! After a power loss gxserver can read the damaged file before the app has started, and reading it as "nothing configured" would act on defaults: telemetry for a person who opted out, the wrong auto-sleep. So every reader goes through the repair, which brings the last good copy back. The one exception is the diagnostic gate in logging/logger.rs: it reads with its own cache mutex held and this module logs through that logger, so it treats a damaged file as "diagnostics off" until another reader repairs it.
//! SEE-ALSO: packages/paths/src/settings_file.rs, apps/desktop/src/shared_settings/service.rs.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, SystemTime},
};

use serde_json::Value;

use crate::{
    logging::{GxserverLogInput, GxserverLogger, LogLevel},
    paths::{get_gxserver_paths, GxserverPaths},
};

pub(crate) const SETTINGS_FILE_NAME: &str = "native-sidebar-settings.json";

/// Skip the stat cache when the file was modified within this window so tight test loops or
/// rapid in-place rewrites never observe stale bytes on filesystems with coarse mtime ticks.
const RACY_CLEAN_WINDOW: Duration = Duration::from_millis(10);

#[derive(Clone, PartialEq, Eq)]
struct FileStamp {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
}

impl FileStamp {
    fn from_metadata(path: PathBuf, metadata: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            path,
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            ino: metadata.ino(),
            #[cfg(unix)]
            ctime: metadata.ctime(),
            #[cfg(unix)]
            ctime_nsec: metadata.ctime_nsec(),
        }
    }

    fn is_safe_to_reuse(&self) -> bool {
        let Some(modified) = self.modified else {
            return false;
        };
        SystemTime::now()
            .duration_since(modified)
            .is_ok_and(|age| age >= RACY_CLEAN_WINDOW)
    }
}

struct CachedSettings {
    stamp: FileStamp,
    value: Arc<Value>,
}

static SETTINGS_CACHE: OnceLock<Mutex<Option<CachedSettings>>> = OnceLock::new();

fn settings_cache() -> &'static Mutex<Option<CachedSettings>> {
    SETTINGS_CACHE.get_or_init(|| Mutex::new(None))
}

/// Where the settings file is (`server/shared_settings_watch.rs` follows its size and time).
pub(crate) fn shared_settings_path(paths: &GxserverPaths) -> std::path::PathBuf {
    paths.app_config_dir.join(SETTINGS_FILE_NAME)
}

/// The settings as a shared JSON object (`Arc<Value>`), avoiding cloning the whole settings map on
/// hot read paths like `readSessionChat`.
pub(crate) fn read_shared_settings_arc(paths: &GxserverPaths) -> Option<Arc<Value>> {
    read_checked_arc(&paths.app_config_dir, || paths.clone()).unwrap_or(None)
}

/// The settings as a JSON object. `None` means nothing is configured, which callers read as their
/// shipped defaults: no settings file, or the system refused the read (logged once per process).
pub(crate) fn read_shared_settings(paths: &GxserverPaths) -> Option<Value> {
    read_shared_settings_arc(paths).map(|value| (*value).clone())
}

/// [`read_shared_settings`] for a caller that holds only the config folder.
pub(crate) fn read_shared_settings_in(app_config_dir: &Path) -> Option<Value> {
    read_checked_arc(app_config_dir, || get_gxserver_paths(None))
        .unwrap_or(None)
        .map(|value| (*value).clone())
}

/// [`read_shared_settings`] that tells a refused read (`Err`) from a missing file (`Ok(None)`),
/// for a reader that must keep what it had rather than fall back to the defaults.
pub(crate) fn read_shared_settings_checked(
    paths: &GxserverPaths,
) -> Result<Option<Value>, std::io::Error> {
    read_checked_arc(&paths.app_config_dir, || paths.clone())
        .map(|maybe| maybe.map(|value| (*value).clone()))
}

fn read_checked_arc(
    app_config_dir: &Path,
    log_paths: impl FnOnce() -> GxserverPaths,
) -> Result<Option<Arc<Value>>, std::io::Error> {
    let path = app_config_dir.join(SETTINGS_FILE_NAME);
    let stamp_before = match std::fs::metadata(&path) {
        Ok(metadata) => Some(FileStamp::from_metadata(path.clone(), &metadata)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => None,
    };
    if let Some(stamp) = stamp_before.as_ref().filter(|s| s.is_safe_to_reuse()) {
        if let Ok(guard) = settings_cache().lock() {
            if let Some(cached) = guard.as_ref() {
                if &cached.stamp == stamp {
                    return Ok(Some(Arc::clone(&cached.value)));
                }
            }
        }
    }
    match ghostex_paths::settings_file::read(&path) {
        Ok(read) => {
            if !read.problems.is_empty() {
                log_problems(&log_paths(), &read.problems);
            }
            let value = read.object.map(|mut object| {
                // Enable Experimental Features is one switch each now; until the app saves that
                // (or a gxserver-owned file is saved), every read sees the switches it had
                // (CDXC:Extensions 2026-11-09 in the settings catalog).
                ghostex_settings_catalog::migrate_experimental_features_switch(&mut object);
                // Agent work and Tool call cards are retired (CDXC:SessionChat 2026-11-13).
                ghostex_settings_catalog::migrate_retired_chat_looks(&mut object);
                // Marked handovers is Off, Coordinators only or Every session (CDXC:MarkedHandovers 2026-11-13).
                ghostex_settings_catalog::migrate_marked_handovers(&mut object);
                // Named from Agent approvals when it has no level yet (CDXC:Permissions 2026-12-06).
                ghostex_settings_catalog::permission_level::migrate_permission_level(&mut object);
                // Whoever is on a removed named preset moves to Default (CDXC:Theming 2026-11-28).
                ghostex_settings_catalog::migrate_removed_theme_presets(&mut object);
                Arc::new(Value::Object(object))
            });
            if read.problems.is_empty() {
                if let (Some(value), Some(stamp_before)) = (value.as_ref(), stamp_before) {
                    let stamp_after = std::fs::metadata(&path)
                        .ok()
                        .map(|metadata| FileStamp::from_metadata(path, &metadata));
                    if stamp_after.as_ref() == Some(&stamp_before) {
                        if let Ok(mut guard) = settings_cache().lock() {
                            *guard = Some(CachedSettings {
                                stamp: stamp_before,
                                value: Arc::clone(value),
                            });
                        }
                    }
                }
            }
            Ok(value)
        }
        Err(error) => {
            log_refused_read(log_paths, &error);
            Err(error)
        }
    }
}

pub(crate) fn log_problems(paths: &GxserverPaths, problems: &[String]) {
    for problem in problems {
        log_error(paths, problem.clone());
    }
}

fn log_refused_read(log_paths: impl FnOnce() -> GxserverPaths, error: &std::io::Error) {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if !LOGGED.swap(true, Ordering::Relaxed) {
        log_error(
            &log_paths(),
            format!("could not read the settings file: {error}"),
        );
    }
}

fn log_error(paths: &GxserverPaths, message: String) {
    let _ = GxserverLogger::new(paths.clone()).log(GxserverLogInput {
        level: LogLevel::Error,
        event: "settings.fileDamaged".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(message),
        details: None,
    });
}
