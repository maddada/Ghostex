//! Linux downgrade engine: AppImage (OpenPGP-verified self-swap), system packages (deb, rpm,
//! cached Arch pacman with data backup + command), and manual tarball fallback (W1559).

use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use super::backup::{
    DAMAGED_NOTICE_PAUSE, SPACE_MARGIN_BYTES, create_data_backup, directory_bytes, free_bytes_at,
    restart_local_gxserver_if_stopped, wait_damaged_notice_cancellable,
};
use super::downgrade::{
    DowngradeError, DowngradeEvent, DowngradeInstallMethod, DowngradeStage, InstallKind,
    LinuxPackageManager, UnavailableReason, download_to_file_cancellable,
};
use super::releases::{
    RELEASES_DOWNLOAD_PREFIX, head_asset_size, is_no_internet_error, linux_appimage_url,
};
use super::{THIS_VERSION, note_going_back, parse_plain_version, release_page, swap};

const APPIMAGE_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const AUR_PACKAGE: &str = "ghostex-bin";
const APPIMAGE_INSTALL_STAMP: &str = ".ghostex-appimage";

static INSTALL_KIND: OnceLock<InstallKind> = OnceLock::new();

/// Cached Linux install kind so main-thread callers of `downgrade_support()` never run
/// `rpm -q` / `pacman -Q` repeatedly; the install method cannot change while Ghostex runs.
pub(crate) fn detect_install_kind() -> InstallKind {
    *INSTALL_KIND.get_or_init(detect_install_kind_uncached)
}

fn detect_install_kind_uncached() -> InstallKind {
    if cfg!(feature = "local-start") {
        return InstallKind::DevBuild;
    }
    if crate::linux_updater::appimage_install().is_some() {
        return InstallKind::LinuxAppImage;
    }
    if !crate::linux_updater::is_packaged_install() {
        return InstallKind::DevBuild;
    }
    detect_package_manager(Path::new("/"))
        .map(InstallKind::LinuxPackage)
        .unwrap_or(InstallKind::LinuxManual)
}

pub(crate) fn detect_package_manager(root: &Path) -> Option<LinuxPackageManager> {
    if root.join("var/lib/dpkg/info/ghostex.list").is_file() {
        return Some(LinuxPackageManager::Deb);
    }
    if (root.join("usr/bin/dnf").exists() || root.join("usr/bin/zypper").exists())
        && rpm_owns_ghostex(root)
    {
        return Some(LinuxPackageManager::Rpm);
    }
    if pacman_owns_ghostex(root) {
        return Some(LinuxPackageManager::Pacman);
    }
    None
}

fn rpm_owns_ghostex(root: &Path) -> bool {
    if root != Path::new("/") {
        return root.join("var/lib/rpm").is_dir() || root.join("usr/lib/sysimage/rpm").is_dir();
    }
    std::process::Command::new("rpm")
        .args(["-q", "ghostex"])
        .output()
        .is_ok_and(|out| out.status.success())
}

fn pacman_owns_ghostex(root: &Path) -> bool {
    if root != Path::new("/") {
        return root.join("var/lib/pacman/local").is_dir();
    }
    std::process::Command::new("pacman")
        .args(["-Q", AUR_PACKAGE])
        .output()
        .is_ok_and(|out| out.status.success())
}

pub(crate) fn storage_probe_path() -> PathBuf {
    if let Some(install) = crate::linux_updater::appimage_install() {
        install.data_dir().to_path_buf()
    } else {
        crate::shared_settings::ghostex_storage_paths()
            .data_dir
            .clone()
    }
}

/// Resolves per-version size, disk fit, and install method on Linux.
pub(crate) fn resolve_version_plan(
    install_kind: InstallKind,
    version: &str,
    is_kept_local: bool,
    offline: bool,
    data_backup_bytes: u64,
    free_bytes: Option<u64>,
) -> (Option<u64>, Option<u64>, bool, DowngradeInstallMethod) {
    if is_kept_local && install_kind == InstallKind::LinuxAppImage {
        let required = data_backup_bytes.saturating_add(SPACE_MARGIN_BYTES);
        let fits = free_bytes.is_none_or(|free| free >= required);
        return (
            Some(0),
            Some(required),
            fits,
            DowngradeInstallMethod::KeptSwap,
        );
    }

    match install_kind {
        InstallKind::LinuxAppImage => {
            let Some(url) = linux_appimage_url(version, std::env::consts::ARCH) else {
                return (
                    None,
                    None,
                    false,
                    DowngradeInstallMethod::Unavailable(UnavailableReason::UnsupportedArchitecture),
                );
            };
            if offline {
                return (
                    None,
                    None,
                    false,
                    DowngradeInstallMethod::Unavailable(UnavailableReason::NoInternet),
                );
            }
            let install_bytes = crate::linux_updater::appimage_install()
                .map_or(0, |install| directory_bytes(install.install_dir()));
            match head_asset_size(&url) {
                Ok(Some(download_bytes)) => {
                    let expected = download_bytes.unwrap_or(install_bytes);
                    let required = expected
                        .saturating_add(install_bytes)
                        .saturating_add(data_backup_bytes)
                        .saturating_add(SPACE_MARGIN_BYTES);
                    let fits = free_bytes.is_none_or(|free| free >= required);
                    (
                        download_bytes,
                        Some(required),
                        fits,
                        DowngradeInstallMethod::DownloadAndSwap,
                    )
                }
                Ok(None) => (
                    None,
                    None,
                    false,
                    DowngradeInstallMethod::Unavailable(UnavailableReason::AssetMissing),
                ),
                Err(error) => {
                    let reason = if is_no_internet_error(&error) {
                        UnavailableReason::NoInternet
                    } else {
                        UnavailableReason::AssetMissing
                    };
                    (
                        None,
                        None,
                        false,
                        DowngradeInstallMethod::Unavailable(reason),
                    )
                }
            }
        }
        InstallKind::LinuxPackage(manager) => {
            let Some((command, package_url, local_size)) =
                package_downgrade_spec(manager, version, std::env::consts::ARCH, Path::new("/"))
            else {
                let required = data_backup_bytes.saturating_add(SPACE_MARGIN_BYTES);
                let fits = free_bytes.is_none_or(|free| free >= required);
                return (
                    None,
                    Some(required),
                    fits,
                    DowngradeInstallMethod::ManualDownload {
                        release_url: release_page(version),
                    },
                );
            };
            let download_bytes = if let Some(size) = local_size {
                Some(size)
            } else if offline {
                return (
                    None,
                    None,
                    false,
                    DowngradeInstallMethod::Unavailable(UnavailableReason::NoInternet),
                );
            } else if let Some(url) = package_url.as_deref() {
                match head_asset_size(url) {
                    Ok(Some(size)) => size,
                    Ok(None) => {
                        return (
                            None,
                            None,
                            false,
                            DowngradeInstallMethod::Unavailable(UnavailableReason::AssetMissing),
                        );
                    }
                    Err(error) if is_no_internet_error(&error) => {
                        return (
                            None,
                            None,
                            false,
                            DowngradeInstallMethod::Unavailable(UnavailableReason::NoInternet),
                        );
                    }
                    Err(_) => None,
                }
            } else {
                None
            };
            let required = download_bytes
                .unwrap_or(150 * 1024 * 1024)
                .saturating_add(data_backup_bytes)
                .saturating_add(SPACE_MARGIN_BYTES);
            let fits = free_bytes.is_none_or(|free| free >= required);
            let run_in_terminal_id = gxserver_reachable().then(|| "linuxGoBack".to_string());
            (
                download_bytes,
                Some(required),
                fits,
                DowngradeInstallMethod::PackageCommand {
                    command,
                    run_in_terminal_id,
                },
            )
        }
        InstallKind::LinuxManual => {
            let required = data_backup_bytes.saturating_add(SPACE_MARGIN_BYTES);
            let fits = free_bytes.is_none_or(|free| free >= required);
            (
                None,
                Some(required),
                fits,
                DowngradeInstallMethod::ManualDownload {
                    release_url: release_page(version),
                },
            )
        }
        _ => (
            None,
            None,
            false,
            DowngradeInstallMethod::Unavailable(UnavailableReason::AssetMissing),
        ),
    }
}

/// Verifies a locally kept Linux AppImage copy matches `target_version` before backing up data.
pub(crate) fn verify_kept_swap_ready(
    kept_dir: &Path,
    target_version: &str,
) -> Result<(), DowngradeError> {
    let stamp_path = kept_dir.join(APPIMAGE_INSTALL_STAMP);
    let stamp =
        fs::read_to_string(&stamp_path).map_err(|_| DowngradeError::VerificationFailed {
            detail: "Kept Linux version is missing its .ghostex-appimage stamp.".to_string(),
        })?;
    if !appimage_stamp_matches_version(&stamp, target_version) {
        return Err(DowngradeError::VerificationFailed {
            detail: format!(
                "Kept Linux AppImage stamp '{}' does not match chosen version '{target_version}'.",
                stamp.trim()
            ),
        });
    }
    Ok(())
}

/// Returns `true` if a `.ghostex-appimage` payload stamp (`<ver>-<16-hex-digest>`) matches
/// `expected_version`.
pub(crate) fn appimage_stamp_matches_version(stamp: &str, expected_version: &str) -> bool {
    let trimmed = stamp.trim();
    let Some((ver, digest)) = trimmed.split_once('-') else {
        return false;
    };
    ver == expected_version
        && !digest.is_empty()
        && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Verifies that an ALREADY OpenPGP-signature-verified AppImage actually contains `expected_version`
/// (rejecting a signed copy of a different or withdrawn release served at the wrong URL).
/// Uses `--appimage-extract .ghostex-appimage` (no FUSE required, does not execute `AppRun`).
pub(crate) fn verify_signed_appimage_version(
    verified_appimage: &Path,
    work_parent: &Path,
    expected_version: &str,
) -> Result<(), DowngradeError> {
    let extract_dir = work_parent.join(format!(".verify-version-{}", std::process::id()));
    let _ = fs::remove_dir_all(&extract_dir);
    fs::create_dir_all(&extract_dir).map_err(|error| DowngradeError::VerificationFailed {
        detail: format!("Could not create version check folder: {error}"),
    })?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(extract_dir.clone());

    let output = Command::new(verified_appimage)
        .args(["--appimage-extract", APPIMAGE_INSTALL_STAMP])
        .current_dir(&extract_dir)
        .output()
        .map_err(|error| DowngradeError::VerificationFailed {
            detail: format!("Could not inspect downloaded AppImage version: {error}"),
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(DowngradeError::VerificationFailed {
            detail: if stderr.is_empty() {
                "Could not extract version stamp from downloaded AppImage.".to_string()
            } else {
                format!("Could not extract version stamp from downloaded AppImage: {stderr}")
            },
        });
    }
    let stamp_path = extract_dir
        .join("squashfs-root")
        .join(APPIMAGE_INSTALL_STAMP);
    let meta =
        fs::symlink_metadata(&stamp_path).map_err(|_| DowngradeError::VerificationFailed {
            detail: "Downloaded AppImage does not contain a .ghostex-appimage version stamp."
                .to_string(),
        })?;
    if !meta.file_type().is_file() {
        return Err(DowngradeError::VerificationFailed {
            detail: "Downloaded AppImage version stamp is not a regular file.".to_string(),
        });
    }
    let stamp =
        fs::read_to_string(&stamp_path).map_err(|error| DowngradeError::VerificationFailed {
            detail: format!("Could not read downloaded AppImage version stamp: {error}"),
        })?;
    if !appimage_stamp_matches_version(&stamp, expected_version) {
        return Err(DowngradeError::VerificationFailed {
            detail: format!(
                "Downloaded AppImage stamp '{}' does not match chosen version '{expected_version}'.",
                stamp.trim()
            ),
        });
    }
    Ok(())
}

/// Runs a Linux downgrade for `version` (either downloaded AppImage or system package command).
pub(crate) fn run_download_or_package(
    install_kind: InstallKind,
    version: &str,
    cancel: &AtomicBool,
    events: &Sender<DowngradeEvent>,
    server_stopped: &AtomicBool,
) -> Result<bool, DowngradeError> {
    match install_kind {
        InstallKind::LinuxAppImage => {
            run_appimage_download(version, cancel, events, server_stopped)?;
            Ok(true)
        }
        InstallKind::LinuxPackage(manager) => {
            run_package_command(manager, version, cancel, events, server_stopped)?;
            Ok(false)
        }
        InstallKind::LinuxManual => Err(DowngradeError::NotReleaseInstall),
        _ => Err(DowngradeError::NotReleaseInstall),
    }
}

fn run_appimage_download(
    version: &str,
    cancel: &AtomicBool,
    events: &Sender<DowngradeEvent>,
    server_stopped: &AtomicBool,
) -> Result<(), DowngradeError> {
    let install =
        crate::linux_updater::appimage_install().ok_or(DowngradeError::NotReleaseInstall)?;
    let asset = crate::linux_updater::appimage_asset_name(version, std::env::consts::ARCH)
        .ok_or_else(|| DowngradeError::ReleaseAssetMissing {
            version: version.to_string(),
        })?;
    let url = linux_appimage_url(version, std::env::consts::ARCH).ok_or_else(|| {
        DowngradeError::ReleaseAssetMissing {
            version: version.to_string(),
        }
    })?;

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::CheckingSpace));
    let directory = install.update_dir();
    fs::create_dir_all(&directory).map_err(|error| DowngradeError::SwapLaunchFailed {
        detail: format!("Could not create {}: {error}", directory.display()),
    })?;
    let lock = File::create(install.update_lock_path()).map_err(|error| {
        DowngradeError::SwapLaunchFailed {
            detail: format!("Could not create downgrade lock: {error}"),
        }
    })?;
    lock.try_lock()
        .map_err(|_| DowngradeError::AlreadyInProgress)?;

    // Clean earlier partial downloads.
    if let Ok(entries) = fs::read_dir(&directory) {
        for entry in entries.flatten() {
            let _ = fs::remove_file(entry.path());
        }
    }

    let install_bytes = directory_bytes(install.install_dir());
    let backup_bytes = super::backup::estimate_backup_bytes();
    let expected_download = head_asset_size(&url)
        .map_err(|error| {
            if is_no_internet_error(&error) {
                DowngradeError::NoInternet
            } else {
                DowngradeError::DownloadInterrupted {
                    detail: error.to_string(),
                }
            }
        })?
        .ok_or_else(|| DowngradeError::ReleaseAssetMissing {
            version: version.to_string(),
        })?;
    let required = expected_download
        .unwrap_or(install_bytes)
        .saturating_add(install_bytes)
        .saturating_add(backup_bytes)
        .saturating_add(SPACE_MARGIN_BYTES);
    if let Some(available) = free_bytes_at(&directory)
        && available < required
    {
        return Err(DowngradeError::DiskFull {
            required_bytes: required,
            available_bytes: available,
            path: directory,
        });
    }

    let partial = directory.join(format!("{asset}.part"));
    let finished = directory.join(&asset);
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::Downloading {
        received_bytes: 0,
        total_bytes: expected_download,
        progress: Some(0.0),
    }));
    let downloaded = download_to_file_cancellable(
        &url,
        &partial,
        expected_download,
        APPIMAGE_MAX_BYTES,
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
        let _ = fs::remove_file(&partial);
        return Err(error);
    }

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::Verifying));
    let verify_result = (|| -> Result<(), DowngradeError> {
        let mut image =
            File::open(&partial).map_err(|error| DowngradeError::VerificationFailed {
                detail: format!("Could not read downloaded AppImage: {error}"),
            })?;
        crate::appimage_signature::verify_appimage(
            &mut image,
            crate::appimage_signature::GHOSTEX_SIGNING_PUBLIC_KEY,
            crate::appimage_signature::GHOSTEX_SIGNING_FINGERPRINT,
        )
        .map_err(|detail| DowngradeError::VerificationFailed { detail })?;
        drop(image);
        fs::set_permissions(&partial, fs::Permissions::from_mode(0o755)).map_err(|error| {
            DowngradeError::SwapLaunchFailed {
                detail: format!("Could not mark downloaded AppImage executable: {error}"),
            }
        })?;
        // Only after the OpenPGP signature verified against Ghostex's release key, prove the
        // image carries the exact version the user chose (not another signed release).
        verify_signed_appimage_version(&partial, &directory, version)?;
        fs::rename(&partial, &finished).map_err(|error| DowngradeError::SwapLaunchFailed {
            detail: format!("Could not finalize downloaded AppImage: {error}"),
        })?;
        Ok(())
    })();
    if let Err(error) = verify_result {
        let _ = fs::remove_file(&partial);
        let _ = fs::remove_file(&finished);
        return Err(error);
    }

    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_file(&finished);
        return Err(DowngradeError::Cancelled);
    }

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::BackingUpData));
    let backup = match create_data_backup(THIS_VERSION, version, cancel, server_stopped) {
        Ok(backup) => backup,
        Err(error) => {
            let _ = fs::remove_file(&finished);
            return Err(error);
        }
    };

    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_file(&finished);
        return Err(DowngradeError::Cancelled);
    }

    let damaged = !backup.damaged.is_empty();
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::DataCopied {
        damaged,
    }));
    if damaged && let Err(error) = wait_damaged_notice_cancellable(cancel, DAMAGED_NOTICE_PAUSE) {
        let _ = fs::remove_file(&finished);
        return Err(error);
    }

    // Point of no return: sleep incompatible Native chats (if target < 15.1), release lock so
    // the swap script can acquire it, mark skip, spawn swap.
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::PreparingInstall));
    super::downgrade::sleep_running_native_chats_best_effort(version);
    drop(lock);
    swap::start_appimage_downgrade(version, &finished).map_err(|detail| {
        let _ = fs::remove_file(&finished);
        DowngradeError::SwapLaunchFailed { detail }
    })?;
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::ReadyToQuit));
    Ok(())
}

fn run_package_command(
    manager: LinuxPackageManager,
    version: &str,
    cancel: &AtomicBool,
    events: &Sender<DowngradeEvent>,
    server_stopped: &AtomicBool,
) -> Result<(), DowngradeError> {
    let Some((command, _, _)) =
        package_downgrade_spec(manager, version, std::env::consts::ARCH, Path::new("/"))
    else {
        return Err(DowngradeError::ReleaseAssetMissing {
            version: version.to_string(),
        });
    };
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::CheckingSpace));
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::BackingUpData));
    let backup = create_data_backup(THIS_VERSION, version, cancel, server_stopped)?;
    // If a damaged database required stopping gxserver for its raw copy, bring gxserver back up
    // right away before probing `gxserver_reachable()` so "Run in terminal" stays available and
    // closing or copying the command never leaves gxserver off.
    restart_local_gxserver_if_stopped(server_stopped);
    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::DataCopied {
        damaged: !backup.damaged.is_empty(),
    }));
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::PreparingInstall));
    // Note: Do NOT sleep running Native chats here before the user has even seen or run the
    // package command; closing the dialog or copying the command for later must leave active chats
    // untouched. The UI calls `sleep_running_native_chats_best_effort(version)` only when the user
    // clicks "Run in terminal".
    note_going_back(version);
    let run_in_terminal_id = gxserver_reachable().then(|| "linuxGoBack".to_string());
    let _ = events.send(DowngradeEvent::ReadyForPackageCommand {
        backup_path: backup.path,
        command,
        run_in_terminal_id,
    });
    Ok(())
}

/// Returns `(command, remote_asset_url_if_downloaded, local_file_size_if_cached)`.
pub(crate) fn package_downgrade_spec(
    manager: LinuxPackageManager,
    version: &str,
    arch: &str,
    root: &Path,
) -> Option<(String, Option<String>, Option<u64>)> {
    parse_plain_version(version)?;
    let restart = restart_cli_command();
    let downloader = if on_path("curl") {
        "curl -fLO"
    } else if on_path("wget") {
        "wget"
    } else {
        "curl -fLO"
    };
    match manager {
        LinuxPackageManager::Deb => {
            let deb_arch = match arch {
                "x86_64" => "amd64",
                "aarch64" => "arm64",
                _ => return None,
            };
            let file = format!("ghostex_{version}_{deb_arch}.deb");
            let url = format!("{RELEASES_DOWNLOAD_PREFIX}{version}/{file}");
            let cmd = format!(
                "cd \"$(mktemp -d)\" && {downloader} {url} && sudo apt install --allow-downgrades -y ./{file} && {restart}"
            );
            Some((cmd, Some(url), None))
        }
        LinuxPackageManager::Rpm => {
            if !matches!(arch, "x86_64" | "aarch64") {
                return None;
            }
            let file = format!("ghostex-{version}-1.{arch}.rpm");
            let url = format!("{RELEASES_DOWNLOAD_PREFIX}{version}/{file}");
            let install = if root.join("usr/bin/dnf").exists() {
                "sudo dnf downgrade -y"
            } else if root.join("usr/bin/zypper").exists() {
                "sudo zypper --non-interactive install --oldpackage --allow-unsigned-rpm"
            } else {
                return None;
            };
            let cmd = format!(
                "cd \"$(mktemp -d)\" && {downloader} {url} && {install} ./{file} && {restart}"
            );
            Some((cmd, Some(url), None))
        }
        LinuxPackageManager::Pacman => {
            let cache = root.join("var/cache/pacman/pkg");
            let prefix = format!("{AUR_PACKAGE}-{version}-");
            let cached = fs::read_dir(cache)
                .ok()?
                .flatten()
                .map(|e| e.path())
                .find(|path| {
                    path.is_file()
                        && path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|name| {
                                name.starts_with(&prefix)
                                    && name.contains(".pkg.tar.")
                                    && !name.ends_with(".sig")
                            })
                })?;
            let size = fs::metadata(&cached).ok().map(|m| m.len());
            let cached_str = cached.to_str()?;
            if !cached_str
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.+@/".contains(&byte))
            {
                return None;
            }
            let cmd = format!("sudo pacman -U --noconfirm {cached_str} && {restart}");
            Some((cmd, None, size))
        }
    }
}

fn restart_cli_command() -> String {
    let cli = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("gxserver").join("bin").join("ghostex")))
        .filter(|path| path.is_file())
        .and_then(|path| path.to_str().map(str::to_string))
        .filter(|path| {
            path.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.+@/".contains(&byte))
        })
        .unwrap_or_else(|| "ghostex".to_string());
    format!("{cli} app-update restart")
}

fn on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

/// Fast non-blocking-style probe to check if local `gxserver` is alive before offering
/// "Run in terminal". Downgrading never depends on `gxserver` being up.
fn gxserver_reachable() -> bool {
    crate::app::helpers::board_gxserver::gxserver_health_and_daemon::gpui_gxserver_rpc_result(
        "/api/health",
        &serde_json::json!({}),
        Duration::from_millis(500),
    )
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appimage_stamp_matches_exact_version_and_rejects_other_versions() {
        assert!(appimage_stamp_matches_version(
            "15.0.2-31b9333461de676d\n",
            "15.0.2"
        ));
        assert!(appimage_stamp_matches_version(
            "14.3.0-4df76e7fc1e1d40a",
            "14.3.0"
        ));
        assert!(!appimage_stamp_matches_version(
            "15.0.0-abcdef0123456789",
            "15.0.2"
        ));
        assert!(!appimage_stamp_matches_version("15.0.2", "15.0.2"));
        assert!(!appimage_stamp_matches_version("15.0.2-nothex!", "15.0.2"));
    }

    #[test]
    #[ignore]
    fn real_appimage_verifies_signature_and_embedded_version() {
        let path = PathBuf::from(
            std::env::var("GHOSTEX_VERIFY_APPIMAGE").expect("GHOSTEX_VERIFY_APPIMAGE"),
        );
        let expected = std::env::var("GHOSTEX_VERIFY_VERSION").expect("GHOSTEX_VERIFY_VERSION");
        let mut image = File::open(&path).unwrap();
        crate::appimage_signature::verify_appimage(
            &mut image,
            crate::appimage_signature::GHOSTEX_SIGNING_PUBLIC_KEY,
            crate::appimage_signature::GHOSTEX_SIGNING_FINGERPRINT,
        )
        .unwrap();
        let work = std::env::temp_dir().join(format!("ghostex-ai-ver-{}", std::process::id()));
        let _ = fs::create_dir_all(&work);
        verify_signed_appimage_version(&path, &work, &expected).unwrap();
        assert!(verify_signed_appimage_version(&path, &work, "15.0.0").is_err());
        let _ = fs::remove_dir_all(&work);
    }
}
