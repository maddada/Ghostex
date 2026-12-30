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
//!
//! Contract shared with UI (W1550): `/data/agent-work/Ghostex/W1550/interface.md`.

#![allow(dead_code)] // Wired by What's New and Settings > Updates (W1550).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;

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
    DowngradeSupport {
        can_downgrade: false,
        install_kind: InstallKind::DevBuild,
        keeps_sessions_running: true,
        kept_local_version: None,
    }
}

/// Blocking: call on a background executor. Lists up to five older released versions (plus a sixth
/// if the previously run version is older and usable), with size, disk-space fit and data safety.
pub(crate) fn fetch_downgrade_catalog() -> Result<DowngradeCatalog, DowngradeError> {
    Err(DowngradeError::NotReleaseInstall)
}

/// Blocking: call on a background executor from a direct user click.
/// Nothing on disk marks this version as skipped until `DowngradeStage::PreparingInstall`, so
/// cancelling or failing earlier leaves updates unchanged.
pub(crate) fn start_downgrade(
    _version: &str,
    _cancel: Arc<AtomicBool>,
    events: Sender<DowngradeEvent>,
) {
    let _ = events.send(DowngradeEvent::Failed(DowngradeError::NotReleaseInstall));
}

/// What happened at this launch; stable for the entire process lifetime.
pub(crate) fn launch_story() -> LaunchStory {
    super::launch_story()
}
