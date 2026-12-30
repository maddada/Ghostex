//! Downgrade engine interface and orchestration (W1559).
//!
//! CDXC:Release 2026-12-30 DECISION:
//! User: What's New ends with Downgrade (and Settings > Updates offers the same choice) so someone
//! hit by a bad update can go back to any of the five released versions before the current one
//! (withdrawn releases left out, incompatible versions greyed out with the reason).
//!
//! Security boundary: desktop-only module invoked directly from user clicks in native windows.
//! Zero HTTP, CLI, RPC, URL-scheme or modal-JSON entry points; callers pass only a version string
//! that the engine validates against its own official release catalog and verifies with the same
//! cryptographic checks an update uses.

#![allow(dead_code)] // Wired by What's New and Settings > Updates (W1550).

use std::fs::File;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use super::backup::{
    DAMAGED_NOTICE_PAUSE, SPACE_MARGIN_BYTES, create_data_backup, estimate_backup_bytes,
    free_bytes_at, restart_local_gxserver_if_stopped, wait_damaged_notice_cancellable,
};
use super::keep::kept_app_path;
use super::releases::{
    compatibility_for, http_agent, is_no_internet_error, load_release_index,
    select_candidate_versions,
};
use super::{THIS_VERSION, parse_plain_version, read_kept, read_state, release_install, swap};

/// Guards against concurrent downgrade operations across windows.
static DOWNGRADE_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

struct InProgressGuard;
impl Drop for InProgressGuard {
    fn drop(&mut self) {
        DOWNGRADE_IN_PROGRESS.store(false, Ordering::Release);
    }
}

/// How this computer's Ghostex was installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstallKind {
    MacApp,
    WindowsVelopack,
    LinuxAppImage,
    LinuxPackage(LinuxPackageManager),
    LinuxManual,
    DevBuild,
}

/// Package manager that owns `/opt/ghostex` on Linux.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinuxPackageManager {
    Deb,
    Rpm,
    Pacman,
}

/// Instant capability summary for the running install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DowngradeSupport {
    pub(crate) can_downgrade: bool,
    pub(crate) install_kind: InstallKind,
    /// Running chats and terminals stay running across the switch (same as an update).
    pub(crate) keeps_sessions_running: bool,
    /// Locally kept previous version available for an instant offline swap, if any.
    pub(crate) kept_local_version: Option<String>,
}

/// Why an older version cannot safely open this computer's current data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IncompatibleReason {
    /// 14.2.0 and older do not know about moved-away chats and can wake a second copy.
    StartsMovedChatsTwice,
    /// Older than `noGoBackBelow` in `release-go-back.json`.
    CannotReadData,
}

/// Whether an older version can read and write this computer's current data safely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DataCompatibility {
    Compatible,
    Incompatible(IncompatibleReason),
}

/// Why a specific release cannot be installed automatically right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnavailableReason {
    NoInternet,
    AssetMissing,
    UnsupportedArchitecture,
}

/// How this computer installs a chosen older version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DowngradeInstallMethod {
    /// Swap the locally kept copy immediately without downloading.
    KeptSwap,
    /// Download official release, verify signature/checksum, back up data, swap and restart.
    DownloadAndSwap,
    /// Linux package manager (deb/rpm/pacman): back up data + record skip, then show/run command.
    PackageCommand {
        command: String,
        /// Shown-command id for "Run in terminal" when gxserver supports it (e.g. `"linuxGoBack"`).
        run_in_terminal_id: Option<String>,
    },
    /// Linux tarball or manual install: open the official GitHub release page.
    ManualDownload { release_url: String },
    /// Cannot install this version right now.
    Unavailable(UnavailableReason),
}

/// One older released version shown in the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DowngradeVersion {
    pub(crate) version: String,
    /// `YYYY-MM-DD` release date, if known.
    pub(crate) released_at: Option<String>,
    /// True when this exact version is kept locally (`previous-version/`) and needs no download.
    pub(crate) is_kept_local: bool,
    /// True when this is the version that actually ran here right before the current one.
    pub(crate) is_previous: bool,
    /// Download size in bytes (`Some(0)` for `KeptSwap`; `None` if unknown).
    pub(crate) download_bytes: Option<u64>,
    /// Estimated total free bytes needed on disk (download + staging + data backup + margin).
    pub(crate) required_free_bytes: Option<u64>,
    /// Whether enough free disk space is available right now.
    pub(crate) fits_on_disk: bool,
    pub(crate) compatibility: DataCompatibility,
    pub(crate) install_method: DowngradeInstallMethod,
    /// This version refuses the hosts of Native chats that run now, so they go to sleep before the
    /// switch and wake in it ([`native_chats_sleep_for`]).
    pub(crate) native_chats_sleep: bool,
}

impl DowngradeVersion {
    /// Whether the user can select and start a downgrade to this version right now.
    pub(crate) fn is_usable(&self) -> bool {
        self.compatibility == DataCompatibility::Compatible
            && self.fits_on_disk
            && !matches!(self.install_method, DowngradeInstallMethod::Unavailable(_))
    }
}

/// Catalog of older released versions returned by `fetch_downgrade_catalog`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DowngradeCatalog {
    pub(crate) current_version: String,
    /// True when online release metadata could not be reached; `versions` still lists known
    /// previous versions (with the kept local copy usable and others `Unavailable(NoInternet)`).
    pub(crate) offline: bool,
    pub(crate) free_bytes: Option<u64>,
    pub(crate) data_backup_bytes: u64,
    /// Newest-first list: up to five non-withdrawn released versions before `current_version`,
    /// plus the version that ran here before as a sixth if it is older than those five and usable.
    pub(crate) versions: Vec<DowngradeVersion>,
    pub(crate) keeps_sessions_running: bool,
}

impl DowngradeCatalog {
    /// The version preselected in the picker: `is_previous` if usable, otherwise the newest usable.
    pub(crate) fn default_selection(&self) -> Option<&str> {
        self.versions
            .iter()
            .find(|entry| entry.is_previous && entry.is_usable())
            .or_else(|| self.versions.iter().find(|entry| entry.is_usable()))
            .map(|entry| entry.version.as_str())
    }
}

/// Progress stages emitted by `start_downgrade`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DowngradeStage {
    CheckingSpace,
    BackingUpData,
    /// Data backup succeeded; `damaged` is true when at least one database could not be opened by
    /// SQLite and was preserved as a byte-exact raw copy instead.
    DataCopied {
        damaged: bool,
    },
    Downloading {
        received_bytes: u64,
        total_bytes: Option<u64>,
        /// `0.0..=1.0` when `total_bytes` is known.
        progress: Option<f64>,
    },
    Verifying,
    PreparingInstall,
    /// Verified, backed up, skip recorded, and swap helper spawned; the UI must now quit Ghostex.
    ReadyToQuit,
}

/// Structured downgrade error so the UI can translate every failure cleanly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DowngradeError {
    NotReleaseInstall,
    AlreadyInProgress,
    VersionNotAllowed {
        version: String,
    },
    DataIncompatible {
        reason: IncompatibleReason,
    },
    NoInternet,
    DiskFull {
        required_bytes: u64,
        available_bytes: u64,
        path: PathBuf,
    },
    BackupFailed {
        detail: String,
    },
    DownloadInterrupted {
        detail: String,
    },
    ReleaseAssetMissing {
        version: String,
    },
    VerificationFailed {
        detail: String,
    },
    PermissionDenied {
        path: PathBuf,
    },
    SwapLaunchFailed {
        detail: String,
    },
    /// The detached swap helper ran after quit and put the previous version back.
    SwapRollback {
        detail: String,
    },
    Cancelled,
}

/// Events streamed by `start_downgrade`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DowngradeEvent {
    Stage(DowngradeStage),
    /// For Linux `PackageCommand`: data backup + skip marker succeeded; UI shows command / Run in terminal.
    ReadyForPackageCommand {
        backup_path: PathBuf,
        command: String,
        run_in_terminal_id: Option<String>,
    },
    Failed(DowngradeError),
    Cancelled,
}

/// What happened at this launch, computed once by `go_back::note_launch()` and stable for the run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LaunchStory {
    FirstRun,
    SameVersion,
    Updated { from: String },
    WentBack { from: String },
    GoBackFailed { to: String, error: DowngradeError },
}

/// Instant capability check for the running install.
pub(crate) fn downgrade_support() -> DowngradeSupport {
    let install_kind = detect_install_kind();
    let can_downgrade = !matches!(install_kind, InstallKind::DevBuild) && release_install();
    let kept_local_version = can_downgrade.then(usable_kept_version).flatten();
    DowngradeSupport {
        can_downgrade,
        install_kind,
        keeps_sessions_running: true,
        kept_local_version,
    }
}

/// Blocking: call on a background executor. Lists up to five older released versions (plus a sixth
/// if the previously run version is older and usable), with size, disk-space fit and data safety.
pub(crate) fn fetch_downgrade_catalog() -> Result<DowngradeCatalog, DowngradeError> {
    let support = downgrade_support();
    if !support.can_downgrade {
        return Err(DowngradeError::NotReleaseInstall);
    }
    let state = read_state();
    let previous = state.previous_version.as_deref();
    let kept_version = support.kept_local_version.as_deref();
    let index = load_release_index();
    let candidates =
        select_candidate_versions(&index.releases, THIS_VERSION, previous, &index.policy);
    let data_backup_bytes = estimate_backup_bytes();
    let free_bytes = free_bytes_at(&storage_probe_path());

    #[cfg(target_os = "windows")]
    let windows_assets = {
        let names: Vec<String> = candidates.iter().map(|r| r.version.clone()).collect();
        super::downgrade_windows::fetch_catalog_assets(&names, index.offline)
    };

    let mut versions = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let compatibility = compatibility_for(&candidate.version, &index.policy);
        let is_kept_local = kept_version == Some(candidate.version.as_str());
        let is_previous = previous == Some(candidate.version.as_str());

        let (download_bytes, required_free_bytes, fits_on_disk, install_method) = {
            #[cfg(target_os = "macos")]
            {
                super::downgrade_macos::resolve_version_plan(
                    &candidate,
                    is_kept_local,
                    index.offline,
                    data_backup_bytes,
                    free_bytes,
                )
            }
            #[cfg(target_os = "windows")]
            {
                super::downgrade_windows::resolve_version_plan(
                    &candidate.version,
                    windows_assets.get(&candidate.version),
                    is_kept_local,
                    index.offline,
                    data_backup_bytes,
                    free_bytes,
                )
            }
            #[cfg(target_os = "linux")]
            {
                super::downgrade_linux::resolve_version_plan(
                    support.install_kind,
                    &candidate.version,
                    is_kept_local,
                    index.offline,
                    data_backup_bytes,
                    free_bytes,
                )
            }
            #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
            {
                let _ = (is_kept_local, data_backup_bytes, free_bytes);
                (
                    None,
                    None,
                    false,
                    DowngradeInstallMethod::Unavailable(UnavailableReason::UnsupportedArchitecture),
                )
            }
        };

        versions.push(DowngradeVersion {
            native_chats_sleep: native_chats_sleep_for(&candidate.version),
            version: candidate.version,
            released_at: candidate.released_at,
            is_kept_local,
            is_previous,
            download_bytes,
            required_free_bytes,
            fits_on_disk,
            compatibility,
            install_method,
        });
    }

    Ok(DowngradeCatalog {
        current_version: THIS_VERSION.to_string(),
        offline: index.offline,
        free_bytes,
        data_backup_bytes,
        versions,
        keeps_sessions_running: support.keeps_sessions_running,
    })
}

/// 15.1.0 is the first version that knows a running Native chat's host by the session token file
/// (PR #3317); an older one refuses such a host until its chat has slept.
pub(crate) fn native_chats_sleep_for(version: &str) -> bool {
    super::older(version, "15.1.0")
}

/// Best-effort sleep of currently running Native (ACP / Non-CLI) chats before switching to a
/// version older than 15.1.0 (PR #3317 Option A). Leaves plain terminals and terminal agents
/// running untouched. Never blocks more than ~10 seconds total and never fails or stalls the
/// downgrade when `gxserver` is down or slow.
///
/// Called automatically at `PreparingInstall` for self-swapping installs (macOS, Windows, Linux
/// AppImage). For Linux `PackageCommand` installs, the UI calls this only when the user clicks
/// "Run in terminal" so closing the sheet or copying the command leaves active chats running.
pub(crate) fn sleep_running_native_chats_best_effort(target_version: &str) {
    if !native_chats_sleep_for(target_version) {
        return;
    }
    let started = Instant::now();
    let deadline = started + Duration::from_secs(10);
    let Some(result) = list_running_sessions() else {
        return;
    };
    let sessions = collect_running_native_sessions(&result);
    if sessions.is_empty() {
        return;
    }
    let mut slept = 0usize;
    for (project_id, session_id) in sessions {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if remaining < Duration::from_millis(300) {
            break;
        }
        let call_timeout = remaining.min(Duration::from_secs(2));
        // Omit `sleepTrigger` so gxserver treats this as an explicit sleep (does not decline on
        // keep-awake leases, queued prompts, or never-prompted rows) while preserving history and
        // queued prompts in `state.db`. Those would wake the chat right away: `holdQueueSeconds`
        // leaves them to the older version (server/src/session_chat_queue_hold.rs).
        if crate::app::helpers::board_gxserver::gxserver_health_and_daemon::gpui_gxserver_rpc_result(
            "/api/sleepSession",
            &serde_json::json!({
                "projectId": project_id,
                "sessionId": session_id,
                "holdQueueSeconds": 600,
            }),
            call_timeout,
        )
        .is_ok()
        {
            slept += 1;
        }
    }
    // `/api/sleepSession` commits `lifecycleState = "sleeping"` immediately and tears down zmx +
    // acp-host on a background thread (~0.6-0.7 s normally); give gxserver up to ~2 s (within the
    // 10 s total budget) to finish teardown before the swap replaces it.
    if slept > 0
        && let Some(remaining) = deadline.checked_duration_since(Instant::now())
    {
        let settle = remaining.min(Duration::from_secs(2));
        if !settle.is_zero() {
            std::thread::sleep(settle);
        }
    }
}

/// None when gxserver doesn't answer.
fn list_running_sessions() -> Option<serde_json::Value> {
    crate::app::helpers::board_gxserver::gxserver_health_and_daemon::gpui_gxserver_rpc_result(
        "/api/listSessions",
        &serde_json::json!({ "includeStopped": false, "slim": true }),
        Duration::from_millis(1500),
    )
    .ok()
}

/// 15.1.0 is the first version that can keep an account's chats apart from the other accounts'.
pub(crate) fn mixes_accounts(version: &str) -> bool {
    super::older(version, "15.1.0")
}

/// Whether an account on this computer keeps its chats apart (`keepApart`). Blocking; false when
/// gxserver doesn't answer, and with one that doesn't know the setting.
pub(crate) fn keeps_an_account_apart() -> bool {
    crate::app::helpers::board_gxserver::gxserver_health_and_daemon::gpui_gxserver_rpc_result(
        "/api/agentAccounts",
        &serde_json::json!({ "operation": "list", "cachedOnly": true }),
        Duration::from_secs(30),
    )
    .is_ok_and(|list| any_account_apart(&list))
}

fn any_account_apart(list: &serde_json::Value) -> bool {
    let accounts = list["accounts"].as_array();
    accounts
        .into_iter()
        .flatten()
        .any(|account| account["keepApart"] == true)
}

/// How many Native chats are in the middle of an answer, which going to sleep would stop.
/// Blocking, at most 1.5 seconds; 0 when gxserver doesn't answer.
pub(crate) fn working_native_chats() -> usize {
    list_running_sessions().map_or(0, |list| count_working_native_chats(&list))
}

fn count_working_native_chats(list_result: &serde_json::Value) -> usize {
    let sessions = list_result
        .get("sessions")
        .and_then(serde_json::Value::as_array);
    sessions
        .into_iter()
        .flatten()
        .filter(|session| {
            is_running_native(session)
                && session
                    .pointer("/runtimeSettings/agentActivity/activity")
                    .and_then(serde_json::Value::as_str)
                    == Some("working")
        })
        .count()
}

/// Matches `server/src/acp/mod.rs::session_is_non_cli`: `nonCliMode` is authoritative when
/// present, falling back to `acpMode` only when `nonCliMode` is absent so a session switched to
/// Terminal CLI (`nonCliMode: false, acpMode: true`) is never misclassified as Native.
fn is_running_native(session: &serde_json::Value) -> bool {
    let is_native = session
        .pointer("/runtimeSettings/nonCliMode")
        .and_then(serde_json::Value::as_bool)
        .or_else(|| {
            session
                .pointer("/runtimeSettings/acpMode")
                .and_then(serde_json::Value::as_bool)
        })
        == Some(true);
    session
        .get("lifecycleState")
        .and_then(serde_json::Value::as_str)
        == Some("running")
        && is_native
}

fn collect_running_native_sessions(list_result: &serde_json::Value) -> Vec<(String, String)> {
    let Some(sessions) = list_result
        .get("sessions")
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };
    sessions
        .iter()
        .filter(|session| is_running_native(session))
        .filter_map(|session| {
            let project_id = session.get("projectId")?.as_str()?.trim();
            let session_id = session.get("sessionId")?.as_str()?.trim();
            (!project_id.is_empty() && !session_id.is_empty())
                .then(|| (project_id.to_string(), session_id.to_string()))
        })
        .collect()
}

/// Blocking: call on a background executor from a direct user click.
/// Nothing on disk marks this version as skipped until `DowngradeStage::PreparingInstall`, so
/// cancelling or failing earlier leaves updates unchanged.
/// On cancellation, sends `DowngradeEvent::Cancelled` (never `Failed(Cancelled)`).
pub(crate) fn start_downgrade(
    version: &str,
    cancel: Arc<AtomicBool>,
    events: Sender<DowngradeEvent>,
) {
    if DOWNGRADE_IN_PROGRESS.swap(true, Ordering::AcqRel) {
        let _ = events.send(DowngradeEvent::Failed(DowngradeError::AlreadyInProgress));
        return;
    }
    let guard = InProgressGuard;
    let server_stopped = AtomicBool::new(false);

    let result = run_downgrade_inner(version, &cancel, &events, &server_stopped);
    finish_downgrade_with_server_restart(
        result,
        &server_stopped,
        restart_local_gxserver_if_stopped,
        guard,
        &events,
    );
}

/// Completes a downgrade attempt: keeps `guard` latched only when `ReadyToQuit` succeeded
/// (`Ok(true)`), and restarts local `gxserver` on every other outcome (cancel, error, or
/// `PackageCommand`) if this run stopped it for backup.
fn finish_downgrade_with_server_restart<R>(
    result: Result<bool, DowngradeError>,
    server_stopped: &AtomicBool,
    restart_if_stopped: R,
    guard: InProgressGuard,
    events: &Sender<DowngradeEvent>,
) where
    R: FnOnce(&AtomicBool),
{
    match result {
        Ok(true) => {
            // Once ReadyToQuit has been emitted and the swap helper is running, keep the guard
            // latched for the rest of this process's lifetime so a delayed quit cannot spawn a
            // second helper. Do not restart gxserver: Ghostex is quitting to swap versions.
            std::mem::forget(guard);
        }
        Ok(false) => {
            // PackageCommand keeps Ghostex open; ensure gxserver is running again if backup
            // stopped it (idempotent if run_package_command already restarted it).
            restart_if_stopped(server_stopped);
        }
        Err(DowngradeError::Cancelled) => {
            restart_if_stopped(server_stopped);
            let _ = events.send(DowngradeEvent::Cancelled);
        }
        Err(error) => {
            restart_if_stopped(server_stopped);
            let _ = events.send(DowngradeEvent::Failed(error));
        }
    }
}

/// What happened at this launch; stable for the entire process lifetime.
pub(crate) fn launch_story() -> LaunchStory {
    super::launch_story()
}

/// Returns `Ok(true)` once `ReadyToQuit` has been emitted (keep `DOWNGRADE_IN_PROGRESS` latched
/// until process exit), or `Ok(false)` for `PackageCommand` (where Ghostex stays open).
fn run_downgrade_inner(
    version: &str,
    cancel: &AtomicBool,
    events: &Sender<DowngradeEvent>,
    server_stopped: &AtomicBool,
) -> Result<bool, DowngradeError> {
    let support = downgrade_support();
    if !support.can_downgrade {
        return Err(DowngradeError::NotReleaseInstall);
    }
    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }
    if parse_plain_version(version).is_none() {
        return Err(DowngradeError::VersionNotAllowed {
            version: version.to_string(),
        });
    }

    // Re-validate strictly against our own official release index and policy: no arbitrary or
    // withdrawn or newer version can ever be requested.
    let state = read_state();
    let index = load_release_index();
    let candidates = select_candidate_versions(
        &index.releases,
        THIS_VERSION,
        state.previous_version.as_deref(),
        &index.policy,
    );
    let Some(target) = candidates
        .into_iter()
        .find(|entry| entry.version == version)
    else {
        return Err(DowngradeError::VersionNotAllowed {
            version: version.to_string(),
        });
    };
    if let DataCompatibility::Incompatible(reason) =
        compatibility_for(&target.version, &index.policy)
    {
        return Err(DowngradeError::DataIncompatible { reason });
    }

    // Instant offline path when this exact version is already kept locally in `previous-version/`.
    if support.kept_local_version.as_deref() == Some(version)
        && let Some(kept_path) = kept_app_path()
    {
        run_kept_swap(version, &kept_path, cancel, events, server_stopped)?;
        return Ok(true);
    }

    if index.offline && !matches!(support.install_kind, InstallKind::LinuxPackage(_)) {
        return Err(DowngradeError::NoInternet);
    }

    #[cfg(target_os = "macos")]
    {
        super::downgrade_macos::run_download_and_swap(&target, cancel, events, server_stopped)?;
        Ok(true)
    }
    #[cfg(target_os = "windows")]
    {
        let _ = target;
        super::downgrade_windows::run_download_and_swap(version, cancel, events, server_stopped)?;
        Ok(true)
    }
    #[cfg(target_os = "linux")]
    {
        let _ = target;
        super::downgrade_linux::run_download_or_package(
            support.install_kind,
            version,
            cancel,
            events,
            server_stopped,
        )
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (target, server_stopped);
        Err(DowngradeError::NotReleaseInstall)
    }
}

fn run_kept_swap(
    version: &str,
    kept_path: &Path,
    cancel: &AtomicBool,
    events: &Sender<DowngradeEvent>,
    server_stopped: &AtomicBool,
) -> Result<(), DowngradeError> {
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::CheckingSpace));
    #[cfg(target_os = "macos")]
    super::downgrade_macos::verify_kept_swap_ready(kept_path, version)?;
    #[cfg(target_os = "windows")]
    super::downgrade_windows::verify_kept_swap_ready(kept_path, version)?;
    #[cfg(target_os = "linux")]
    super::downgrade_linux::verify_kept_swap_ready(kept_path, version)?;

    let backup_bytes = estimate_backup_bytes();
    let probe = storage_probe_path();
    let required = backup_bytes.saturating_add(SPACE_MARGIN_BYTES);
    if let Some(available) = free_bytes_at(&probe)
        && available < required
    {
        return Err(DowngradeError::DiskFull {
            required_bytes: required,
            available_bytes: available,
            path: probe,
        });
    }
    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::BackingUpData));
    let backup = create_data_backup(THIS_VERSION, version, cancel, server_stopped)?;
    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }
    let damaged = !backup.damaged.is_empty();
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::DataCopied {
        damaged,
    }));
    if damaged {
        wait_damaged_notice_cancellable(cancel, DAMAGED_NOTICE_PAUSE)?;
    }

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::PreparingInstall));
    sleep_running_native_chats_best_effort(version);
    #[cfg(target_os = "macos")]
    super::downgrade_macos::prepare_kept_swap();

    if let Err(detail) = swap::start_staged(version, kept_path, true, None) {
        #[cfg(target_os = "macos")]
        super::downgrade_macos::restore_after_swap_launch_failure();
        return Err(DowngradeError::SwapLaunchFailed { detail });
    }
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::ReadyToQuit));
    Ok(())
}

fn detect_install_kind() -> InstallKind {
    #[cfg(target_os = "macos")]
    {
        super::downgrade_macos::detect_install_kind()
    }
    #[cfg(target_os = "windows")]
    {
        super::downgrade_windows::detect_install_kind()
    }
    #[cfg(target_os = "linux")]
    {
        super::downgrade_linux::detect_install_kind()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        InstallKind::DevBuild
    }
}

fn storage_probe_path() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        super::downgrade_macos::storage_probe_path()
    }
    #[cfg(target_os = "windows")]
    {
        super::downgrade_windows::storage_probe_path()
    }
    #[cfg(target_os = "linux")]
    {
        super::downgrade_linux::storage_probe_path()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        crate::shared_settings::ghostex_storage_paths()
            .data_dir
            .clone()
    }
}

fn usable_kept_version() -> Option<String> {
    let kept = read_kept()?;
    (kept_app_path().is_some()
        && parse_plain_version(&kept.version).is_some()
        && super::older(&kept.version, THIS_VERSION))
    .then_some(kept.version)
}

/// Shared HTTPS streaming downloader with per-chunk cancellation, exact-length validation, size
/// cap, disk-full detection, and throttled progress callbacks.
pub(crate) fn download_to_file_cancellable(
    url: &str,
    dest_partial: &Path,
    expected_size: Option<u64>,
    max_bytes: u64,
    version: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<u64, DowngradeError> {
    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }
    let mut response = http_agent(Duration::from_secs(30 * 60))
        .get(url)
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(404) => DowngradeError::ReleaseAssetMissing {
                version: version.to_string(),
            },
            other if is_no_internet_error(&other) => DowngradeError::NoInternet,
            other => DowngradeError::DownloadInterrupted {
                detail: other.to_string(),
            },
        })?;
    let header_len = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|len| *len > 0);
    if let (Some(expected), Some(actual)) = (expected_size, header_len)
        && expected != actual
    {
        return Err(DowngradeError::VerificationFailed {
            detail: format!(
                "Download size header ({actual}) does not match expected ({expected})."
            ),
        });
    }
    let total = expected_size.or(header_len);
    if total.is_some_and(|total| total > max_bytes) {
        return Err(DowngradeError::VerificationFailed {
            detail: "Download exceeds maximum allowed Ghostex package size.".to_string(),
        });
    }

    let mut file =
        File::create(dest_partial).map_err(|error| DowngradeError::SwapLaunchFailed {
            detail: format!("Could not create partial download file: {error}"),
        })?;
    let mut reader = response.body_mut().as_reader();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut received = 0u64;
    let mut last_reported_percent: i64 = -1;
    let mut last_reported_bytes = 0u64;

    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        let read =
            reader
                .read(&mut buffer)
                .map_err(|error| DowngradeError::DownloadInterrupted {
                    detail: error.to_string(),
                })?;
        if read == 0 {
            break;
        }
        received = received.saturating_add(read as u64);
        if received > max_bytes {
            return Err(DowngradeError::VerificationFailed {
                detail: "Download exceeded maximum allowed Ghostex package size.".to_string(),
            });
        }
        file.write_all(&buffer[..read]).map_err(|error| {
            if is_enospc(&error) {
                DowngradeError::DiskFull {
                    required_bytes: total.unwrap_or(received),
                    available_bytes: free_bytes_at(dest_partial).unwrap_or(0),
                    path: dest_partial.to_path_buf(),
                }
            } else {
                DowngradeError::DownloadInterrupted {
                    detail: format!("Could not write download: {error}"),
                }
            }
        })?;
        let should_emit = match total {
            Some(total) if total > 0 => {
                let pct = ((received * 100) / total).min(100) as i64;
                if pct != last_reported_percent {
                    last_reported_percent = pct;
                    true
                } else {
                    false
                }
            }
            _ => received.saturating_sub(last_reported_bytes) >= 512 * 1024,
        };
        if should_emit {
            last_reported_bytes = received;
            on_progress(received, total);
        }
    }
    if total.is_some_and(|expected| received != expected) {
        return Err(DowngradeError::DownloadInterrupted {
            detail: format!(
                "Download ended early ({received} of {} bytes).",
                total.unwrap_or(0)
            ),
        });
    }
    file.sync_all()
        .map_err(|error| DowngradeError::DownloadInterrupted {
            detail: format!("Could not flush downloaded file: {error}"),
        })?;
    on_progress(received, total);
    Ok(received)
}

fn is_enospc(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::ENOSPC)
    }
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(112 | 39))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = error;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_selection_prefers_usable_previous_else_newest_usable() {
        let make = |version: &str,
                    is_previous: bool,
                    fits: bool,
                    compat: DataCompatibility,
                    method: DowngradeInstallMethod| DowngradeVersion {
            native_chats_sleep: native_chats_sleep_for(version),
            version: version.to_string(),
            released_at: None,
            is_kept_local: matches!(method, DowngradeInstallMethod::KeptSwap),
            is_previous,
            download_bytes: Some(0),
            required_free_bytes: Some(0),
            fits_on_disk: fits,
            compatibility: compat,
            install_method: method,
        };

        let catalog = DowngradeCatalog {
            current_version: "15.1.0".to_string(),
            offline: false,
            free_bytes: Some(10_000_000_000),
            data_backup_bytes: 1_000_000,
            keeps_sessions_running: true,
            versions: vec![
                make(
                    "15.0.2",
                    false,
                    true,
                    DataCompatibility::Compatible,
                    DowngradeInstallMethod::DownloadAndSwap,
                ),
                make(
                    "15.0.1",
                    true,
                    true,
                    DataCompatibility::Compatible,
                    DowngradeInstallMethod::KeptSwap,
                ),
                make(
                    "14.2.0",
                    false,
                    true,
                    DataCompatibility::Incompatible(IncompatibleReason::StartsMovedChatsTwice),
                    DowngradeInstallMethod::DownloadAndSwap,
                ),
            ],
        };
        assert_eq!(catalog.default_selection(), Some("15.0.1"));
        assert!(!catalog.versions[2].is_usable());

        // When previous is incompatible, falls back to newest usable (15.0.2).
        let mut catalog2 = catalog;
        catalog2.versions[1].is_previous = false;
        catalog2.versions[2].is_previous = true;
        assert_eq!(catalog2.default_selection(), Some("15.0.2"));
    }

    #[test]
    fn collects_only_running_native_sessions_for_pre_15_1_downgrade() {
        let row = |native: serde_json::Value, state: &str, activity: &str| {
            serde_json::json!({
                "projectId": "P1", "sessionId": "G1", "lifecycleState": state,
                "runtimeSettings": { "nonCliMode": native, "agentActivity": { "activity": activity } },
            })
        };
        let list = serde_json::json!({ "sessions": [
            row(true.into(), "running", "working"),
            row(true.into(), "running", "idle"),
            row(true.into(), "sleeping", "working"),
            row(false.into(), "running", "working"),
            row(serde_json::Value::Null, "running", "working"),
        ] });
        assert_eq!(count_working_native_chats(&list), 1);
        assert_eq!(collect_running_native_sessions(&list).len(), 2);
        assert_eq!(count_working_native_chats(&serde_json::json!({})), 0);

        assert!(native_chats_sleep_for("15.0.2"));
        assert!(native_chats_sleep_for("14.3.0"));
        assert!(!native_chats_sleep_for("15.1.0"));
        assert!(!native_chats_sleep_for("15.1.1"));

        let list = serde_json::json!({
            "sessions": [
                {
                    "projectId": "p1",
                    "sessionId": "native_running_acp",
                    "lifecycleState": "running",
                    "runtimeSettings": { "acpMode": true }
                },
                {
                    "projectId": "p1",
                    "sessionId": "native_running_noncli",
                    "lifecycleState": "running",
                    "runtimeSettings": { "nonCliMode": true, "acpMode": false }
                },
                {
                    "projectId": "p1",
                    "sessionId": "native_sleeping",
                    "lifecycleState": "sleeping",
                    "runtimeSettings": { "nonCliMode": true, "acpMode": true }
                },
                {
                    "projectId": "p1",
                    "sessionId": "switched_to_cli",
                    "lifecycleState": "running",
                    "runtimeSettings": { "nonCliMode": false, "acpMode": true }
                },
                {
                    "projectId": "p1",
                    "sessionId": "terminal_running",
                    "lifecycleState": "running",
                    "runtimeSettings": { "nonCliMode": false, "acpMode": false }
                },
                {
                    "projectId": "p1",
                    "sessionId": "plain_shell",
                    "lifecycleState": "running",
                    "runtimeSettings": {}
                }
            ]
        });
        assert_eq!(
            collect_running_native_sessions(&list),
            vec![
                ("p1".to_string(), "native_running_acp".to_string()),
                ("p1".to_string(), "native_running_noncli".to_string()),
            ]
        );
    }

    #[test]
    fn finds_an_account_that_keeps_its_chats_apart() {
        let list = |apart: serde_json::Value| serde_json::json!({ "accounts": [{ "id": "a" }, { "id": "b", "keepApart": apart }] });
        assert!(any_account_apart(&list(true.into())));
        assert!(!any_account_apart(&list(false.into())));
        // A server from before the setting.
        assert!(!any_account_apart(
            &serde_json::json!({ "accounts": [{ "id": "a" }] })
        ));
        assert!(!any_account_apart(&serde_json::json!({})));
        assert!(mixes_accounts("15.0.2"));
        assert!(!mixes_accounts("15.1.0"));
    }

    #[test]
    fn stopped_server_restarts_once_on_cancel_or_error_and_not_on_ready_to_quit() {
        use std::sync::atomic::AtomicUsize;

        let run_case = |outcome: Result<bool, DowngradeError>, initially_stopped: bool| {
            let server_stopped = AtomicBool::new(initially_stopped);
            let starts = AtomicUsize::new(0);
            let (tx, rx) = std::sync::mpsc::channel();
            // Do not touch the global DOWNGRADE_IN_PROGRESS latch by letting ReadyToQuit leak
            // across parallel tests; only verify guard drop / restart behavior.
            let guard = InProgressGuard;
            finish_downgrade_with_server_restart(
                outcome,
                &server_stopped,
                |flag| {
                    if flag.swap(false, Ordering::AcqRel) {
                        starts.fetch_add(1, Ordering::AcqRel);
                    }
                },
                guard,
                &tx,
            );
            (starts.load(Ordering::Acquire), rx.try_recv().ok())
        };

        // Stopped for backup, then cancelled -> exactly one server start + Cancelled event.
        assert_eq!(
            run_case(Err(DowngradeError::Cancelled), true),
            (1, Some(DowngradeEvent::Cancelled))
        );
        // Stopped for backup, then DiskFull / BackupFailed / SwapLaunchFailed -> one start.
        assert_eq!(
            run_case(
                Err(DowngradeError::DiskFull {
                    required_bytes: 100,
                    available_bytes: 10,
                    path: PathBuf::from("/tmp"),
                }),
                true
            )
            .0,
            1
        );
        assert_eq!(
            run_case(
                Err(DowngradeError::BackupFailed {
                    detail: "failed".to_string(),
                }),
                true
            )
            .0,
            1
        );
        // Stopped for backup, then PackageCommand finished -> one start (idempotent).
        assert_eq!(run_case(Ok(false), true), (1, None));
        // Stopped for backup, then ReadyToQuit -> 0 starts (Ghostex is quitting to swap).
        assert_eq!(run_case(Ok(true), true), (0, None));
        // Never stopped, then cancelled -> 0 starts.
        assert_eq!(
            run_case(Err(DowngradeError::Cancelled), false),
            (0, Some(DowngradeEvent::Cancelled))
        );
    }
}
