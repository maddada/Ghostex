//! macOS downgrade engine: signed `.app` bundles installed via either the normal DMG or the
//! small Mac installer, in `/Applications` or `~/Applications` (W1559).
//!
//! Security & integrity steps:
//! 1. Verifies the running `.app` is signed with Ghostex's Developer ID AND both its parent folder
//!    and bundle are writable BEFORE downloading or quitting.
//! 2. Downloads the exact official `ghostex-<ver>-arm64.dmg` (never `-installer.dmg`).
//! 3. Verifies exact length + raw-bytes Ed25519 `sparkle:edSignature` against `SUPublicEDKey`
//!    BEFORE mounting the DMG.
//! 4. Mounts `-nobrowse -readonly` at a private mountpoint (RAII guard always runs
//!    `lsregister -u <mount>/Ghostex.app` before `hdiutil detach`).
//! 5. Copies `Ghostex.app` with `/usr/bin/ditto` into a staging directory on the SAME volume as
//!    the running bundle, strips ONLY `com.apple.quarantine` (never `xattr -cr`), and verifies the
//!    COPIED bundle with strict Developer ID `codesign --verify --deep --strict -R ...` plus
//!    `CFBundleIdentifier`, `CFBundleShortVersionString`, and `CFBundleVersion`.
//! 6. Backs up user data consistently, neutralizes any pending Sparkle install-on-quit (and stops
//!    any Sparkle `Autoupdate` helper launched from this bundle), then hands off to `swap.rs`.

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use super::backup::{
    DAMAGED_NOTICE_PAUSE, SPACE_MARGIN_BYTES, create_data_backup, directory_bytes, free_bytes_at,
    wait_damaged_notice_cancellable,
};
use super::downgrade::{
    DowngradeError, DowngradeEvent, DowngradeInstallMethod, DowngradeStage, InstallKind,
    UnavailableReason, download_to_file_cancellable,
};
use super::keep::running_app_bundle;
use super::releases::{OfficialRelease, macos_dmg_url};
use super::swap::{self, bundle_identifier, plist_value};
use super::verify_macos::{GHOSTEX_SPARKLE_PUBLIC_ED_KEY, MAX_DMG_BYTES, verify_macos_dmg_file};
use super::{THIS_VERSION, stage_dir};

const BUNDLE_IDENTIFIER: &str = "com.madda.ghostex.host";
const APP_NAME: &str = "Ghostex.app";
const LSREGISTER_PATH: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

/// Strict Developer ID Application designated requirement for Ghostex (rejects development certs
/// from the same team, matching G50og's macOS signing audit).
const STRICT_DEVELOPER_ID_REQUIREMENT: &str = concat!(
    "=identifier \"com.madda.ghostex.host\" ",
    "and anchor apple generic ",
    "and certificate 1[field.1.2.840.113635.100.6.2.6] ",
    "and certificate leaf[field.1.2.840.113635.100.6.1.13] ",
    "and certificate leaf[subject.OU] = \"KTKP595G3B\""
);

pub(crate) fn detect_install_kind() -> InstallKind {
    if super::release_install() {
        InstallKind::MacApp
    } else {
        InstallKind::DevBuild
    }
}

pub(crate) fn storage_probe_path() -> PathBuf {
    running_app_bundle()
        .and_then(|bundle| bundle.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| {
            crate::shared_settings::ghostex_storage_paths()
                .data_dir
                .clone()
        })
}

/// Resolves per-version size, disk fit, and install method on macOS.
pub(crate) fn resolve_version_plan(
    release: &OfficialRelease,
    is_kept_local: bool,
    offline: bool,
    data_backup_bytes: u64,
    free_bytes: Option<u64>,
) -> (Option<u64>, Option<u64>, bool, DowngradeInstallMethod) {
    if is_kept_local {
        let required = data_backup_bytes.saturating_add(SPACE_MARGIN_BYTES);
        let fits = free_bytes.is_none_or(|free| free >= required);
        return (
            Some(0),
            Some(required),
            fits,
            DowngradeInstallMethod::KeptSwap,
        );
    }
    if std::env::consts::ARCH != "aarch64" {
        return (
            None,
            None,
            false,
            DowngradeInstallMethod::Unavailable(UnavailableReason::UnsupportedArchitecture),
        );
    }
    if offline {
        return (
            None,
            None,
            false,
            DowngradeInstallMethod::Unavailable(UnavailableReason::NoInternet),
        );
    }
    let (Some(dmg_bytes), Some(_sig)) = (
        release.macos_dmg_bytes,
        release.macos_ed_signature.as_deref(),
    ) else {
        return (
            None,
            None,
            false,
            DowngradeInstallMethod::Unavailable(UnavailableReason::AssetMissing),
        );
    };
    let app_bytes = running_app_bundle()
        .map_or(0, |bundle| directory_bytes(&bundle))
        .max(dmg_bytes.saturating_mul(3));
    let required = dmg_bytes
        .saturating_add(app_bytes)
        .saturating_add(data_backup_bytes)
        .saturating_add(SPACE_MARGIN_BYTES);
    let fits = free_bytes.is_none_or(|free| free >= required);
    (
        Some(dmg_bytes),
        Some(required),
        fits,
        DowngradeInstallMethod::DownloadAndSwap,
    )
}

/// Verifies pre-conditions for a kept-local macOS swap BEFORE backing up data.
pub(crate) fn verify_kept_swap_ready(
    kept_bundle: &Path,
    target_version: &str,
) -> Result<(), DowngradeError> {
    let _running = require_writable_signed_running_bundle()?;
    verify_bundle_signature_and_version(kept_bundle, target_version, None)?;
    Ok(())
}

/// Neutralizes Sparkle pending install-on-quit right before `PreparingInstall` swaps the kept app.
pub(crate) fn prepare_kept_swap() {
    if let Some(running) = running_app_bundle() {
        neutralize_sparkle_pending_install(&running);
    }
}

/// Restores Sparkle update checks if launching the swap helper fails before Ghostex quits.
pub(crate) fn restore_after_swap_launch_failure() {
    unsafe {
        crate::app::helpers::os_cli::native_event_queue::GhostexGpuiSparkleResetDowngradeInProgress(
        );
    }
}

/// Downloads, cryptographically verifies, extracts, backs up data, and stages a macOS downgrade.
pub(crate) fn run_download_and_swap(
    release: &OfficialRelease,
    cancel: &AtomicBool,
    events: &Sender<DowngradeEvent>,
    server_stopped: &AtomicBool,
) -> Result<(), DowngradeError> {
    let version = release.version.as_str();
    let running = require_writable_signed_running_bundle()?;
    let parent = running
        .parent()
        .ok_or_else(|| DowngradeError::PermissionDenied {
            path: running.clone(),
        })?
        .to_path_buf();

    // Ensure the bundle's Info.plist SUPublicEDKey matches the compiled Sparkle Ed25519 key.
    if let Some(plist_key) = plist_value(&running, "SUPublicEDKey")
        && plist_key.trim() != GHOSTEX_SPARKLE_PUBLIC_ED_KEY
    {
        return Err(DowngradeError::VerificationFailed {
            detail: "Installed app SUPublicEDKey does not match Ghostex's release key.".to_string(),
        });
    }

    let (Some(expected_length), Some(ed_signature)) = (
        release.macos_dmg_bytes,
        release.macos_ed_signature.as_deref(),
    ) else {
        return Err(DowngradeError::ReleaseAssetMissing {
            version: version.to_string(),
        });
    };
    let url = macos_dmg_url(version).ok_or_else(|| DowngradeError::ReleaseAssetMissing {
        version: version.to_string(),
    })?;

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::CheckingSpace));
    let app_bytes = directory_bytes(&running).max(expected_length.saturating_mul(3));
    let backup_bytes = super::backup::estimate_backup_bytes();
    let dmg_stage = stage_dir();
    check_macos_disk_space(
        &dmg_stage,
        &parent,
        expected_length,
        app_bytes,
        backup_bytes,
    )?;

    fs::create_dir_all(&dmg_stage).map_err(|error| DowngradeError::SwapLaunchFailed {
        detail: format!("Could not create download directory: {error}"),
    })?;
    let dmg_partial = dmg_stage.join(format!("ghostex-{version}-arm64.dmg.part"));
    let dmg_file = dmg_stage.join(format!("ghostex-{version}-arm64.dmg"));
    let _ = fs::remove_file(&dmg_partial);
    let _ = fs::remove_file(&dmg_file);

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::Downloading {
        received_bytes: 0,
        total_bytes: Some(expected_length),
        progress: Some(0.0),
    }));
    let downloaded = download_to_file_cancellable(
        &url,
        &dmg_partial,
        Some(expected_length),
        MAX_DMG_BYTES,
        version,
        cancel,
        |received, total| {
            let progress = total
                .filter(|t| *t > 0)
                .map(|t| (received as f64 / t as f64).clamp(0.0, 1.0));
            let _ = events.send(DowngradeEvent::Stage(DowngradeStage::Downloading {
                received_bytes: received,
                total_bytes: total,
                progress,
            }));
        },
    );
    if let Err(error) = downloaded {
        let _ = fs::remove_file(&dmg_partial);
        return Err(error);
    }
    fs::rename(&dmg_partial, &dmg_file).map_err(|error| {
        let _ = fs::remove_file(&dmg_partial);
        DowngradeError::SwapLaunchFailed {
            detail: format!("Could not finalize downloaded disk image: {error}"),
        }
    })?;

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::Verifying));
    if let Err(detail) = verify_macos_dmg_file(
        &dmg_file,
        expected_length,
        ed_signature,
        GHOSTEX_SPARKLE_PUBLIC_ED_KEY,
    ) {
        let _ = fs::remove_file(&dmg_file);
        return Err(DowngradeError::VerificationFailed { detail });
    }
    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_file(&dmg_file);
        return Err(DowngradeError::Cancelled);
    }

    // Mount the verified DMG, copy Ghostex.app via ditto onto the SAME volume as `running`,
    // then immediately unregister the mounted app and detach the DMG.
    let same_vol_stage = parent.join(format!(".ghostex-downgrade-{}", std::process::id()));
    let _ = fs::remove_dir_all(&same_vol_stage);
    fs::create_dir_all(&same_vol_stage).map_err(|_| {
        let _ = fs::remove_file(&dmg_file);
        DowngradeError::PermissionDenied {
            path: same_vol_stage.clone(),
        }
    })?;
    let staged_app = same_vol_stage.join(APP_NAME);

    let extract_result = (|| -> Result<(), DowngradeError> {
        let mount = MountedDmg::attach(&dmg_file, &dmg_stage)?;
        let mounted_app = mount.path.join(APP_NAME);
        if !mounted_app.is_dir() {
            return Err(DowngradeError::VerificationFailed {
                detail: "Downloaded disk image does not contain Ghostex.app.".to_string(),
            });
        }
        let status = Command::new("/usr/bin/ditto")
            .arg(&mounted_app)
            .arg(&staged_app)
            .status()
            .map_err(|error| DowngradeError::SwapLaunchFailed {
                detail: format!("Could not copy Ghostex.app from disk image: {error}"),
            })?;
        if !status.success() {
            return Err(DowngradeError::SwapLaunchFailed {
                detail: format!("ditto exited with {status}"),
            });
        }
        drop(mount);
        Ok(())
    })();
    let _ = fs::remove_file(&dmg_file);
    if let Err(error) = extract_result {
        let _ = fs::remove_dir_all(&same_vol_stage);
        return Err(error);
    }

    // Strip ONLY com.apple.quarantine if present (never xattr -cr; leave com.apple.provenance).
    let _ = Command::new("/usr/bin/xattr")
        .args(["-d", "com.apple.quarantine"])
        .arg(&staged_app)
        .output();

    // Verify the COPIED bundle (not only the mounted one) with strict Developer ID codesign
    // requirement + matching bundle id, short version, and build number.
    if let Err(error) =
        verify_bundle_signature_and_version(&staged_app, version, release.macos_build.as_deref())
    {
        let _ = fs::remove_dir_all(&same_vol_stage);
        return Err(error);
    }

    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_dir_all(&same_vol_stage);
        return Err(DowngradeError::Cancelled);
    }

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::BackingUpData));
    let backup = match create_data_backup(THIS_VERSION, version, cancel, server_stopped) {
        Ok(backup) => backup,
        Err(error) => {
            let _ = fs::remove_dir_all(&same_vol_stage);
            return Err(error);
        }
    };

    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_dir_all(&same_vol_stage);
        return Err(DowngradeError::Cancelled);
    }

    let damaged = !backup.damaged.is_empty();
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::DataCopied {
        damaged,
    }));
    if damaged && let Err(error) = wait_damaged_notice_cancellable(cancel, DAMAGED_NOTICE_PAUSE) {
        let _ = fs::remove_dir_all(&same_vol_stage);
        return Err(error);
    }

    // Point of no return: sleep incompatible Native chats (if target < 15.1), neutralize Sparkle
    // install-on-quit, record skip, spawn swap.
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::PreparingInstall));
    super::downgrade::sleep_running_native_chats_best_effort(version);
    neutralize_sparkle_pending_install(&running);
    if let Err(detail) = swap::start_staged(version, &staged_app, false, Some(&same_vol_stage)) {
        restore_after_swap_launch_failure();
        let _ = fs::remove_dir_all(&same_vol_stage);
        return Err(DowngradeError::SwapLaunchFailed { detail });
    }
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::ReadyToQuit));
    Ok(())
}

/// Checks free space on BOTH the data volume (DMG download + backup) and the app parent volume
/// (staged `Ghostex.app` copy), combining them when both paths live on the same volume.
fn check_macos_disk_space(
    dmg_stage: &Path,
    app_parent: &Path,
    dmg_bytes: u64,
    app_bytes: u64,
    backup_bytes: u64,
) -> Result<(), DowngradeError> {
    let same_volume = volume_id_of(dmg_stage)
        .zip(volume_id_of(app_parent))
        .is_none_or(|(a, b)| a == b);
    if same_volume {
        let required = dmg_bytes
            .saturating_add(app_bytes)
            .saturating_add(backup_bytes)
            .saturating_add(SPACE_MARGIN_BYTES);
        if let Some(available) = free_bytes_at(app_parent)
            && available < required
        {
            return Err(DowngradeError::DiskFull {
                required_bytes: required,
                available_bytes: available,
                path: app_parent.to_path_buf(),
            });
        }
        return Ok(());
    }
    let data_required = dmg_bytes
        .saturating_add(backup_bytes)
        .saturating_add(SPACE_MARGIN_BYTES);
    if let Some(available) = free_bytes_at(dmg_stage)
        && available < data_required
    {
        return Err(DowngradeError::DiskFull {
            required_bytes: data_required,
            available_bytes: available,
            path: dmg_stage.to_path_buf(),
        });
    }
    let app_required = app_bytes.saturating_add(SPACE_MARGIN_BYTES);
    if let Some(available) = free_bytes_at(app_parent)
        && available < app_required
    {
        return Err(DowngradeError::DiskFull {
            required_bytes: app_required,
            available_bytes: available,
            path: app_parent.to_path_buf(),
        });
    }
    Ok(())
}

fn volume_id_of(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt as _;
    let mut cur = Some(path);
    while let Some(p) = cur {
        if let Ok(meta) = fs::metadata(p) {
            return Some(meta.dev());
        }
        cur = p.parent();
    }
    None
}

/// Checks that the running app is a signed Developer ID bundle and both its parent folder and the
/// bundle itself are writable before downloading or quitting.
fn require_writable_signed_running_bundle() -> Result<PathBuf, DowngradeError> {
    let running = running_app_bundle().ok_or(DowngradeError::NotReleaseInstall)?;
    let parent = running
        .parent()
        .ok_or_else(|| DowngradeError::PermissionDenied {
            path: running.clone(),
        })?;
    if !is_writable(parent) {
        return Err(DowngradeError::PermissionDenied {
            path: parent.to_path_buf(),
        });
    }
    if !is_writable(&running) {
        return Err(DowngradeError::PermissionDenied { path: running });
    }
    // Check installed app's Developer ID signature too (never replace a dev-signed Sparkle build).
    verify_codesign_strict(&running)?;
    Ok(running)
}

fn is_writable(path: &Path) -> bool {
    CString::new(path.as_os_str().as_bytes())
        .is_ok_and(|c_path| unsafe { libc::access(c_path.as_ptr(), libc::W_OK) } == 0)
}

fn verify_codesign_strict(bundle: &Path) -> Result<(), DowngradeError> {
    let output = Command::new("/usr/bin/codesign")
        .args([
            "--verify",
            "--deep",
            "--strict",
            "-R",
            STRICT_DEVELOPER_ID_REQUIREMENT,
        ])
        .arg(bundle)
        .output()
        .map_err(|error| DowngradeError::VerificationFailed {
            detail: format!("Could not run codesign verification: {error}"),
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(DowngradeError::VerificationFailed {
            detail: if stderr.is_empty() {
                "Ghostex.app failed Developer ID signature verification.".to_string()
            } else {
                stderr
            },
        });
    }
    Ok(())
}

fn verify_bundle_signature_and_version(
    bundle: &Path,
    expected_version: &str,
    expected_build: Option<&str>,
) -> Result<(), DowngradeError> {
    verify_codesign_strict(bundle)?;
    let id = bundle_identifier(bundle).unwrap_or_default();
    if id != BUNDLE_IDENTIFIER {
        return Err(DowngradeError::VerificationFailed {
            detail: format!("Unexpected bundle identifier '{id}'."),
        });
    }
    let short_version = plist_value(bundle, "CFBundleShortVersionString").unwrap_or_default();
    if short_version != expected_version {
        return Err(DowngradeError::VerificationFailed {
            detail: format!(
                "App version '{short_version}' does not match chosen version '{expected_version}'."
            ),
        });
    }
    if let Some(expected_build) = expected_build {
        let actual_build = plist_value(bundle, "CFBundleVersion").unwrap_or_default();
        if actual_build != expected_build {
            return Err(DowngradeError::VerificationFailed {
                detail: format!(
                    "App build '{actual_build}' does not match release build '{expected_build}'."
                ),
            });
        }
    }
    Ok(())
}

/// Prevents a previously downloaded Sparkle update from installing on quit and racing with our
/// swap: cancels Sparkle in-process, stops any Sparkle helper running from this exact bundle, and
/// clears Sparkle's staged `PersistentDownloads` cache for this bundle id.
fn neutralize_sparkle_pending_install(running_bundle: &Path) {
    unsafe {
        crate::app::helpers::os_cli::native_event_queue::GhostexGpuiSparkleCancelPendingInstall();
    }
    stop_sparkle_helpers_for_bundle(running_bundle);
    if let Some(bundle_id) = bundle_identifier(running_bundle)
        && let Some(home) = std::env::var_os("HOME")
    {
        let pending = PathBuf::from(home)
            .join("Library/Caches")
            .join(bundle_id)
            .join("org.sparkle-project.Sparkle/PersistentDownloads");
        if pending.is_dir() {
            let _ = fs::remove_dir_all(pending);
        }
    }
}

/// Stops ONLY Sparkle `Autoupdate` / `Updater` processes whose executable lives inside THIS exact
/// `running_bundle/Contents/Frameworks/Sparkle.framework/`, never matching by generic process name.
fn stop_sparkle_helpers_for_bundle(running_bundle: &Path) {
    let prefix = running_bundle
        .join("Contents/Frameworks/Sparkle.framework/")
        .to_string_lossy()
        .into_owned();
    let Ok(output) = Command::new("/bin/ps")
        .args(["-axww", "-o", "pid=,args="])
        .output()
    else {
        return;
    };
    let my_pid = std::process::id() as i32;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let trimmed = line.trim_start();
        let Some((pid_str, args)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<i32>() else {
            continue;
        };
        if pid <= 1 || pid == my_pid {
            continue;
        }
        if args.trim_start().starts_with(&prefix) {
            // SAFETY: pid belongs to a helper launched from this bundle's own Sparkle.framework.
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
}

/// RAII guard for a mounted macOS DMG: always unregisters the mounted app from LaunchServices
/// (`lsregister -u`) BEFORE detaching the volume so ghostex:// handlers are never polluted.
struct MountedDmg {
    path: PathBuf,
}

impl MountedDmg {
    fn attach(dmg: &Path, stage_parent: &Path) -> Result<Self, DowngradeError> {
        let mount_point = stage_parent.join(format!("mount-{}", std::process::id()));
        let _ = fs::remove_dir_all(&mount_point);
        fs::create_dir_all(&mount_point).map_err(|error| DowngradeError::SwapLaunchFailed {
            detail: format!("Could not create mount point: {error}"),
        })?;
        let output = Command::new("/usr/bin/hdiutil")
            .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
            .arg(&mount_point)
            .arg(dmg)
            .output()
            .map_err(|error| DowngradeError::SwapLaunchFailed {
                detail: format!("Could not mount disk image: {error}"),
            })?;
        if !output.status.success() {
            let _ = fs::remove_dir_all(&mount_point);
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(DowngradeError::SwapLaunchFailed {
                detail: format!("hdiutil attach failed: {stderr}"),
            });
        }
        Ok(Self { path: mount_point })
    }
}

impl Drop for MountedDmg {
    fn drop(&mut self) {
        let mounted_app = self.path.join(APP_NAME);
        if mounted_app.exists() {
            let _ = Command::new(LSREGISTER_PATH)
                .arg("-u")
                .arg(&mounted_app)
                .output();
        }
        let detached = Command::new("/usr/bin/hdiutil")
            .args(["detach", "-quiet"])
            .arg(&self.path)
            .status()
            .is_ok_and(|status| status.success());
        if !detached {
            let _ = Command::new("/usr/bin/hdiutil")
                .args(["detach", "-quiet", "-force"])
                .arg(&self.path)
                .status();
        }
        let _ = fs::remove_dir(&self.path);
    }
}
