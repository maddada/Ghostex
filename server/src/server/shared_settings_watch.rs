//! `/api/readSharedSettings` and the `sharedSettingsChanged` frame: how a client with no settings
//! file of its own (the GPUI web build) reads this computer's settings and follows their changes.
//!
//! CDXC:WebGpui 2026-11-09 WHY:
//! The web page drew every setting at its default, and a change in Settings (Tool call cards, the chat and terminal widths) never reached it, because gxserver had no settings read and the page only had its `?settings=` test link. The desktop needs neither: it reads the file itself and re-checks it every second (shared_settings/service.rs). The settings file has several writers (the app, `ghostex settings` through the app, gxserver on a headless computer, Settings sync, a person's editor), so gxserver checks the file's size and time every second (and reads it every 30 seconds anyway, for a file replaced with the same size and time) and sends a frame with no content when what it holds changed; the page then reads it here. A refused read is not "nothing configured": it changes nothing, is retried at the next check, and answers this route with an error, so a client keeps the settings it has. The frame carries no settings, so nothing in them goes to a client that cannot read them through this route.
//! SEE-ALSO: apps/gpui-web/src/app/gx_store/shared_settings_sync.rs (the page's reader), apps/gpui-web/src/shared_settings.rs.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use tokio::sync::watch;

use super::*;
use crate::security::Principal;

pub(crate) const READ_SHARED_SETTINGS_ENDPOINT: &str = "/api/readSharedSettings";
const SHARED_SETTINGS_CHANGED_EVENT_TYPE: &str = "sharedSettingsChanged";

fn settings_change_channel() -> &'static watch::Sender<u64> {
    static CHANNEL: OnceLock<watch::Sender<u64>> = OnceLock::new();
    CHANNEL.get_or_init(|| watch::channel(0).0)
}

/// Subscribes to shared-settings file changes noticed by `shared_settings_watch`, so settings
/// followers (`sidebar_spaces_switch`, `workspaces_switch`, `computer_startup`, `session_auto_sleep`)
/// wake only when the file actually changes instead of polling on separate 5 s timers.
pub(crate) fn subscribe_shared_settings_changes() -> watch::Receiver<u64> {
    settings_change_channel().subscribe()
}

fn notify_shared_settings_changed() {
    settings_change_channel().send_modify(|gen| *gen = gen.wrapping_add(1));
}

struct WatchedSidebarV2 {
    settings_path: PathBuf,
    selected: bool,
}

fn watched_sidebar_v2() -> &'static Mutex<Option<WatchedSidebarV2>> {
    static CACHED: OnceLock<Mutex<Option<WatchedSidebarV2>>> = OnceLock::new();
    CACHED.get_or_init(|| Mutex::new(None))
}

fn update_watched_sidebar_v2(paths: &crate::paths::GxserverPaths, settings: Option<&Value>) {
    let settings_path = crate::shared_settings_file::shared_settings_path(paths);
    let selected = crate::session_lifecycle::is_sidebar_v2_selected(
        settings.and_then(|value| value.get("sidebarVersion")),
    );
    if let Ok(mut guard) = watched_sidebar_v2().lock() {
        *guard = Some(WatchedSidebarV2 {
            settings_path,
            selected,
        });
    }
}

struct WatchedSidebarV2Guard(PathBuf);

impl Drop for WatchedSidebarV2Guard {
    fn drop(&mut self) {
        if let Ok(mut guard) = watched_sidebar_v2().lock() {
            if guard
                .as_ref()
                .is_some_and(|entry| entry.settings_path == self.0)
            {
                *guard = None;
            }
        }
    }
}

/// Non-blocking cached `sidebarVersion == "v2"` value maintained by `start_shared_settings_watch`
/// for this settings path, or `None` when the watcher is not active (e.g. unit tests) or has not
/// completed its first read yet.
pub(crate) fn cached_watched_sidebar_v2_selected(
    paths: &crate::paths::GxserverPaths,
) -> Option<bool> {
    let settings_path = crate::shared_settings_file::shared_settings_path(paths);
    watched_sidebar_v2()
        .lock()
        .ok()?
        .as_ref()
        .filter(|entry| entry.settings_path == settings_path)
        .map(|entry| entry.selected)
}

/// How often the settings file's size and time are compared.
const SETTINGS_FILE_CHECK: Duration = Duration::from_secs(1);
/// Every this many checks the file is read even when its size and time did not move, so a file
/// replaced with the same size and time still reaches the clients.
const CONTENT_RECHECK_EVERY: u32 = 30;

type FileIdentity = Option<(SystemTime, u64)>;

fn file_identity_at(path: &std::path::Path) -> FileIdentity {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

fn file_identity(paths: &crate::paths::GxserverPaths) -> FileIdentity {
    file_identity_at(&crate::shared_settings_file::shared_settings_path(paths))
}

fn offs_identity(paths: &crate::paths::GxserverPaths) -> FileIdentity {
    let mut offs = crate::shared_settings_file::shared_settings_path(paths)
        .as_os_str()
        .to_os_string();
    offs.push(".offs");
    file_identity_at(std::path::Path::new(&offs))
}

fn read_remote_screen_epoch(paths: &crate::paths::GxserverPaths) -> std::io::Result<u64> {
    let path = crate::shared_settings_file::shared_settings_path(paths);
    ghostex_paths::settings_file::switch_offs_checked(&path, "remoteScreenEnabled")
}

/// What the watch last told the clients, and when it must read the file again.
#[derive(Default)]
struct SettingsWatch {
    /// The file's size and time at the last read that succeeded.
    identity: FileIdentity,
    /// The `.offs` turn-off counter file's size and time at the last read that succeeded, so a
    /// quick off/on that leaves the final JSON equal still wakes Remote screen at once.
    offs_identity: FileIdentity,
    /// Last observed `remoteScreenEnabled` turn-off count (`switch_offs`).
    remote_screen_epoch: Option<u64>,
    /// The settings the clients were last told about; a refused read leaves them as they were.
    published: Option<Value>,
    /// The last read was refused, so the next check reads again whatever the file's size and time.
    read_failed: bool,
    checks_since_read: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReadOutcome {
    settings_changed: bool,
    remote_screen_epoch_changed: bool,
}

impl SettingsWatch {
    fn wants_read(&mut self, identity: FileIdentity) -> bool {
        self.wants_read_with_offs(identity, self.offs_identity)
    }

    fn wants_read_with_offs(&mut self, identity: FileIdentity, offs: FileIdentity) -> bool {
        self.checks_since_read += 1;
        identity != self.identity
            || offs != self.offs_identity
            || self.read_failed
            || self.checks_since_read >= CONTENT_RECHECK_EVERY
    }

    /// Takes a read made after `identity` was taken; `true` when the clients must be told.
    #[cfg(test)]
    fn read_done(&mut self, identity: FileIdentity, read: std::io::Result<Option<Value>>) -> bool {
        self.read_done_with_epoch(identity, self.offs_identity, read, Ok(0))
            .settings_changed
    }

    fn read_done_with_epoch(
        &mut self,
        identity: FileIdentity,
        offs: FileIdentity,
        read: std::io::Result<Option<Value>>,
        epoch: std::io::Result<u64>,
    ) -> ReadOutcome {
        self.checks_since_read = 0;
        let Ok(settings) = read else {
            self.read_failed = true;
            return ReadOutcome {
                settings_changed: false,
                remote_screen_epoch_changed: false,
            };
        };
        let epoch_changed = match epoch {
            Ok(current) => {
                self.offs_identity = offs;
                let changed = self.remote_screen_epoch.is_some_and(|prev| prev != current);
                self.remote_screen_epoch = Some(current);
                changed
            }
            Err(_) => {
                self.read_failed = true;
                false
            }
        };
        if epoch.is_ok() {
            self.read_failed = false;
        }
        self.identity = identity;
        // A save that wrote the same settings again (Settings rewrites the whole file) moves
        // nothing on ordinary clients, though a quick off/on still advances `remote_screen_epoch`.
        let settings_changed = if settings == self.published {
            false
        } else {
            self.published = settings;
            true
        };
        ReadOutcome {
            settings_changed,
            remote_screen_epoch_changed: epoch_changed,
        }
    }
}

fn read_now(
    paths: &crate::paths::GxserverPaths,
) -> (
    FileIdentity,
    FileIdentity,
    std::io::Result<Option<Value>>,
    std::io::Result<u64>,
) {
    // The size and time are taken before the read, so a save between the two is read again at
    // the next check rather than missed.
    let identity = file_identity(paths);
    let offs = offs_identity(paths);
    (
        identity,
        offs,
        crate::shared_settings_file::read_shared_settings_checked(paths),
        read_remote_screen_epoch(paths),
    )
}

pub(crate) fn start_shared_settings_watch(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let _watched_guard = WatchedSidebarV2Guard(
            crate::shared_settings_file::shared_settings_path(&state.paths),
        );
        let mut watch = SettingsWatch::default();
        let paths = state.paths.clone();
        if let Some((identity, offs, read, epoch)) =
            crate::server::blocking_background(move || read_now(&paths)).await
        {
            // What the clients read when they connect; nothing to tell them yet.
            watch.read_done_with_epoch(identity, offs, read, epoch);
            if !watch.read_failed {
                update_watched_sidebar_v2(&state.paths, watch.published.as_ref());
            }
        }
        // The Language's file downloads at start when it is not here yet (an app update brought
        // new words, or the last try failed); CDXC:Languages 2026-12-03 in server/src/languages.rs.
        let settings = watch.published.clone();
        let read_failed = watch.read_failed;
        let _ = crate::server::blocking_background(move || {
            crate::components::proxy::settings_read(settings.as_ref());
            crate::languages::settings_read(settings.as_ref(), false);
            // Unread settings are not "1:30 PM": the first time written then reads the file itself.
            if !read_failed {
                crate::clock_text::settings_read(settings.as_ref());
            }
            crate::first_use::keep();
        })
        .await;
        let mut check = crate::ticks::steady_interval(SETTINGS_FILE_CHECK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = check.tick() => {}
            }
            let paths = state.paths.clone();
            let (identity, offs) = crate::server::blocking_background(move || {
                (file_identity(&paths), offs_identity(&paths))
            })
            .await
            .unwrap_or((None, None));
            if !watch.wants_read_with_offs(identity, offs) {
                continue;
            }
            let paths = state.paths.clone();
            let Some((identity, offs, read, epoch)) =
                crate::server::blocking_background(move || read_now(&paths)).await
            else {
                continue;
            };
            let had_flow = crate::flow_lanes::flow_on_in(watch.published.as_ref());
            let outcome = watch.read_done_with_epoch(identity, offs, read, epoch);
            if !watch.read_failed {
                update_watched_sidebar_v2(&state.paths, watch.published.as_ref());
            }
            if outcome.settings_changed {
                crate::ghostex_apps::settings_read(watch.published.as_ref());
                // A new Language, from Settings, the CLI or the web page, downloads its file.
                let settings = watch.published.clone();
                let read_failed = watch.read_failed;
                // A new download proxy (Settings > Updates > Downloads) tries a failed one again.
                let _ = tokio::task::spawn_blocking(move || {
                    let proxy_changed = crate::components::proxy::settings_read(settings.as_ref());
                    crate::languages::settings_read(settings.as_ref(), proxy_changed);
                    if !read_failed {
                        crate::clock_text::settings_read(settings.as_ref());
                    }
                    if proxy_changed {
                        crate::first_use::proxy_changed();
                    }
                })
                .await;
                let paths = state.paths.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    crate::telemetry::reconcile_analytics_settings(&paths);
                })
                .await;
                // CDXC:GrokBot 2026-11-19 WHY: notes queued while Grok Bot Integration was off go out as
                // soon as it is switched back on, whichever way it was (Settings > Grok Bot,
                // Settings > Extensions, `ghostex settings set`), not only on a Grok Bot page read.
                let paths = state.paths.clone();
                let _ =
                    tokio::task::spawn_blocking(move || crate::grokbot::resume_delivery(&paths))
                        .await;
                state.event_hub.broadcast(json!({
                    "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                    "serverId": state.metadata.server_id.clone(),
                    "type": SHARED_SETTINGS_CHANGED_EVENT_TYPE,
                }));
                // Remote screen's switches: the shared-screen bar and the Open screen entries
                // follow them, and turning it off stops sharing (remote_screen/watch.rs).
                crate::remote_screen::note_settings_changed(&state);
                if had_flow && !crate::flow_lanes::flow_on_in(watch.published.as_ref()) {
                    let state = state.clone();
                    tokio::task::spawn_blocking(move || {
                        crate::flow_agent::sleep_with_flow_off(&state)
                    });
                }
                notify_shared_settings_changed();
            } else if outcome.remote_screen_epoch_changed {
                // Quick off/on between two ticks left the JSON identical, but `.offs` advanced:
                // cut open Remote screen viewers and stale approvals immediately.
                crate::remote_screen::note_settings_changed(&state);
            }
        }
    });
}

/// The settings object (`{}` when nothing is configured), for this computer's own clients only:
/// the app, the web page and the CLI (the token file), and the paired phones. A refused read is an
/// error, so a client keeps the settings it has instead of falling back to the defaults.
pub(crate) fn handle_read_shared_settings_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
) -> RoutedResponse {
    if !caller.is_owner_device() {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError::bad_request("Only this computer's own apps can read its settings."),
        );
    }
    let settings = match crate::shared_settings_file::read_shared_settings_checked(&state.paths) {
        Ok(settings) => settings
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({})),
        Err(error) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: format!("Could not read the settings file: {error}"),
                },
            );
        }
    };
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "settings": settings,
                "serverId": state.metadata.server_id,
                // CDXC:ScreenshotMode 2026-12-16 WHY: the GPUI web build masks this computer's home
                // folder and user name in Broadcast mode (OrcDev: "Hide the user name and home
                // folder"), and a page has no other way to learn them. Owner devices only, as above.
                "homeFolder": std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                    .map(|home| home.to_string_lossy().to_string()),
            }),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(seconds: u64, len: u64) -> FileIdentity {
        Some((SystemTime::UNIX_EPOCH + Duration::from_secs(seconds), len))
    }

    fn refused() -> std::io::Result<Option<Value>> {
        Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    }

    #[test]
    fn a_refused_read_keeps_the_last_settings_and_is_retried_with_the_same_size_and_time() {
        let mut watch = SettingsWatch::default();
        let saved = json!({ "terminalViewWidthPercent": 60 });
        watch.read_done(identity(1, 10), Ok(Some(saved.clone())));
        assert!(!watch.wants_read(identity(1, 10)));
        // Briefly unreadable: nothing is told, and nothing turns into the defaults.
        assert!(watch.wants_read(identity(2, 10)));
        assert!(!watch.read_done(identity(2, 10), refused()));
        assert_eq!(watch.published, Some(saved.clone()));
        // Back with the size and time it had before the failure: read again, nothing moved.
        assert!(watch.wants_read(identity(2, 10)));
        assert!(!watch.read_done(identity(2, 10), Ok(Some(saved.clone()))));
        assert_eq!(watch.published, Some(saved));
        assert!(!watch.wants_read(identity(2, 10)));
    }

    #[test]
    fn a_file_replaced_with_the_same_size_and_time_is_caught_by_the_content_check() {
        let mut watch = SettingsWatch::default();
        watch.read_done(identity(1, 10), Ok(Some(json!({ "a": 1 }))));
        let reads = (0..CONTENT_RECHECK_EVERY)
            .filter(|_| watch.wants_read(identity(1, 10)))
            .count();
        assert_eq!(reads, 1);
        assert!(watch.read_done(identity(1, 10), Ok(Some(json!({ "a": 2 })))));
    }

    #[cfg(unix)]
    #[test]
    fn a_refused_read_is_told_apart_from_a_missing_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        let path = crate::shared_settings_file::shared_settings_path(&paths);
        assert!(matches!(
            crate::shared_settings_file::read_shared_settings_checked(&paths),
            Ok(None)
        ));
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(&path, br#"{"a":1}"#).expect("write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        let read = crate::shared_settings_file::read_shared_settings_checked(&paths);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        assert!(read.is_err());
    }

    #[test]
    fn a_quick_off_on_with_same_final_settings_still_notifies_remote_screen() {
        let mut watch = SettingsWatch::default();
        let on = json!({ "remoteScreenEnabled": true });
        let first = watch.read_done_with_epoch(
            identity(1, 30),
            identity(1, 20),
            Ok(Some(on.clone())),
            Ok(0),
        );
        assert!(first.settings_changed);
        assert!(!first.remote_screen_epoch_changed);
        assert!(!watch.wants_read_with_offs(identity(1, 30), identity(1, 20)));

        // Quick off/on between ticks: settings JSON ends up identical, but `.offs` bumped 0 -> 1.
        assert!(watch.wants_read_with_offs(identity(1, 30), identity(2, 20)));
        let second =
            watch.read_done_with_epoch(identity(1, 30), identity(2, 20), Ok(Some(on)), Ok(1));
        assert!(!second.settings_changed);
        assert!(second.remote_screen_epoch_changed);
    }
}
