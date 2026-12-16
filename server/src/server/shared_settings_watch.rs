//! `/api/readSharedSettings` and the `sharedSettingsChanged` frame: how a client with no settings
//! file of its own (the GPUI web build) reads this computer's settings and follows their changes.
//!
//! CDXC:WebGpui 2026-11-09 WHY:
//! The web page drew every setting at its default, and a change in Settings (Tool call cards, the chat and terminal widths) never reached it, because gxserver had no settings read and the page only had its `?settings=` test link. The desktop needs neither: it reads the file itself and re-checks it every second (shared_settings/service.rs). The settings file has several writers (the app, `ghostex settings` through the app, gxserver on a headless computer, Settings sync, a person's editor), so gxserver checks the file's size and time every second (and reads it every 30 seconds anyway, for a file replaced with the same size and time) and sends a frame with no content when what it holds changed; the page then reads it here. A refused read is not "nothing configured": it changes nothing, is retried at the next check, and answers this route with an error, so a client keeps the settings it has. The frame carries no settings, so nothing in them goes to a client that cannot read them through this route.
//! SEE-ALSO: apps/gpui-web/src/app/gx_store/shared_settings_sync.rs (the page's reader), apps/gpui-web/src/shared_settings.rs.

use std::sync::OnceLock;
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

/// How often the settings file's size and time are compared.
const SETTINGS_FILE_CHECK: Duration = Duration::from_secs(1);
/// Every this many checks the file is read even when its size and time did not move, so a file
/// replaced with the same size and time still reaches the clients.
const CONTENT_RECHECK_EVERY: u32 = 30;

type FileIdentity = Option<(SystemTime, u64)>;

fn file_identity(paths: &crate::paths::GxserverPaths) -> FileIdentity {
    let metadata =
        std::fs::metadata(crate::shared_settings_file::shared_settings_path(paths)).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// What the watch last told the clients, and when it must read the file again.
#[derive(Default)]
struct SettingsWatch {
    /// The file's size and time at the last read that succeeded.
    identity: FileIdentity,
    /// The settings the clients were last told about; a refused read leaves them as they were.
    published: Option<Value>,
    /// The last read was refused, so the next check reads again whatever the file's size and time.
    read_failed: bool,
    checks_since_read: u32,
}

impl SettingsWatch {
    fn wants_read(&mut self, identity: FileIdentity) -> bool {
        self.checks_since_read += 1;
        identity != self.identity
            || self.read_failed
            || self.checks_since_read >= CONTENT_RECHECK_EVERY
    }

    /// Takes a read made after `identity` was taken; `true` when the clients must be told.
    fn read_done(&mut self, identity: FileIdentity, read: std::io::Result<Option<Value>>) -> bool {
        self.checks_since_read = 0;
        let Ok(settings) = read else {
            self.read_failed = true;
            return false;
        };
        self.read_failed = false;
        self.identity = identity;
        // A save that wrote the same settings again (Settings rewrites the whole file) moves
        // nothing on a client.
        if settings == self.published {
            return false;
        }
        self.published = settings;
        true
    }
}

fn read_now(paths: &crate::paths::GxserverPaths) -> (FileIdentity, std::io::Result<Option<Value>>) {
    // The size and time are taken before the read, so a save between the two is read again at
    // the next check rather than missed.
    let identity = file_identity(paths);
    (
        identity,
        crate::shared_settings_file::read_shared_settings_checked(paths),
    )
}

pub(crate) fn start_shared_settings_watch(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut watch = SettingsWatch::default();
        let paths = state.paths.clone();
        if let Ok((identity, read)) = tokio::task::spawn_blocking(move || read_now(&paths)).await {
            // What the clients read when they connect; nothing to tell them yet.
            watch.read_done(identity, read);
        }
        // The Language's file downloads at start when it is not here yet (an app update brought
        // new words, or the last try failed); CDXC:Languages 2026-12-03 in server/src/languages.rs.
        let settings = watch.published.clone();
        let _ = tokio::task::spawn_blocking(move || {
            crate::components::proxy::settings_read(settings.as_ref());
            crate::languages::settings_read(settings.as_ref(), false);
        })
        .await;
        let mut check = crate::ticks::steady_interval(SETTINGS_FILE_CHECK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = check.tick() => {}
            }
            let paths = state.paths.clone();
            let identity = tokio::task::spawn_blocking(move || file_identity(&paths))
                .await
                .ok()
                .flatten();
            if !watch.wants_read(identity) {
                continue;
            }
            let paths = state.paths.clone();
            let Ok((identity, read)) = tokio::task::spawn_blocking(move || read_now(&paths)).await
            else {
                continue;
            };
            let before_modes =
                crate::telemetry::resolve_install_session_modes(watch.published.as_ref());
            if watch.read_done(identity, read) {
                crate::ghostex_apps::settings_read(watch.published.as_ref());
                // A new Language, from Settings, the CLI or the web page, downloads its file.
                let settings = watch.published.clone();
                // A new download proxy (Settings > Updates > Downloads) tries a failed one again.
                let _ = tokio::task::spawn_blocking(move || {
                    let proxy_changed = crate::components::proxy::settings_read(settings.as_ref());
                    crate::languages::settings_read(settings.as_ref(), proxy_changed);
                })
                .await;
                let paths = state.paths.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    crate::telemetry::reconcile_analytics_settings(&paths);
                })
                .await;
                let after_modes =
                    crate::telemetry::resolve_install_session_modes(watch.published.as_ref());
                if after_modes != before_modes {
                    crate::telemetry::session_mode_state("changed", "server", after_modes);
                }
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
                notify_shared_settings_changed();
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
}
