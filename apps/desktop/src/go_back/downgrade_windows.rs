//! Windows downgrade engine: Velopack full `.nupkg` download, SHA-256 + `.nuspec` + Authenticode
//! verification, pre-switch data backup, and session-preserving folder swap (W1559).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read as _;
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use super::backup::{
    DAMAGED_NOTICE_PAUSE, SPACE_MARGIN_BYTES, create_data_backup, directory_bytes, free_bytes_at,
    wait_damaged_notice_cancellable,
};
use super::downgrade::{
    DowngradeError, DowngradeEvent, DowngradeInstallMethod, DowngradeStage, InstallKind,
    UnavailableReason, download_to_file_cancellable,
};
use super::releases::{
    fetch_text, is_no_internet_error, windows_latest_feed_url, windows_nupkg_url,
    windows_version_feed_url,
};
use super::verify_windows::{
    MAX_NUPKG_BYTES, WINDOWS_PUBLISHER_CN, WINDOWS_REQUIRED_SIGNED_BINARIES, WindowsReleaseAsset,
    parse_all_windows_feed_assets, parse_windows_feed_asset, safe_nupkg_app_relative_path,
    validate_nuspec_xml, verify_nupkg_file_checksum, windows_channel,
};
use super::{THIS_VERSION, stage_dir, swap};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const FEED_MAX_BYTES: u64 = 4 * 1024 * 1024;

pub(crate) fn detect_install_kind() -> InstallKind {
    if super::release_install() {
        InstallKind::WindowsVelopack
    } else {
        InstallKind::DevBuild
    }
}

pub(crate) fn storage_probe_path() -> PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .data_dir
        .clone()
}

/// Fetches Windows full-package sizes for all candidate versions without calling `api.github.com`
/// (latest feed first, then per-version release download feeds for older entries).
pub(crate) fn fetch_catalog_assets(
    versions: &[String],
    offline: bool,
) -> HashMap<String, Option<WindowsReleaseAsset>> {
    let mut map: HashMap<String, Option<WindowsReleaseAsset>> = HashMap::new();
    if offline {
        return map;
    }
    let Some(channel) = windows_channel(std::env::consts::ARCH) else {
        return map;
    };
    if let Ok(latest_feed) = fetch_text(
        &windows_latest_feed_url(channel),
        Duration::from_secs(12),
        FEED_MAX_BYTES,
    ) {
        for asset in parse_all_windows_feed_assets(&latest_feed, channel) {
            map.insert(asset.version.clone(), Some(asset));
        }
    }
    for version in versions {
        if map.contains_key(version) {
            continue;
        }
        let Some(url) = windows_version_feed_url(version, channel) else {
            map.insert(version.clone(), None);
            continue;
        };
        match fetch_text(&url, Duration::from_secs(12), FEED_MAX_BYTES) {
            Ok(feed_text) => {
                let parsed = parse_windows_feed_asset(&feed_text, version, channel).ok();
                map.insert(version.clone(), parsed);
            }
            Err(ureq::Error::StatusCode(404)) => {
                map.insert(version.clone(), None);
            }
            Err(_) => {}
        }
    }
    map
}

pub(crate) fn resolve_version_plan(
    version: &str,
    asset: Option<&Option<WindowsReleaseAsset>>,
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
    if windows_channel(std::env::consts::ARCH).is_none() {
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
    let _ = version;
    match asset {
        Some(Some(entry)) => {
            let current_app_bytes = current_app_dir()
                .map_or(0, |dir| directory_bytes(&dir))
                .max(entry.size.saturating_mul(2));
            let required = entry
                .size
                .saturating_add(current_app_bytes)
                .saturating_add(data_backup_bytes)
                .saturating_add(SPACE_MARGIN_BYTES);
            let fits = free_bytes.is_none_or(|free| free >= required);
            (
                Some(entry.size),
                Some(required),
                fits,
                DowngradeInstallMethod::DownloadAndSwap,
            )
        }
        Some(None) => (
            None,
            None,
            false,
            DowngradeInstallMethod::Unavailable(UnavailableReason::AssetMissing),
        ),
        None => (
            None,
            None,
            false,
            DowngradeInstallMethod::Unavailable(UnavailableReason::NoInternet),
        ),
    }
}

/// Verifies a locally kept Windows app folder matches `target_version` before backing up data.
pub(crate) fn verify_kept_swap_ready(
    kept_dir: &Path,
    target_version: &str,
) -> Result<(), DowngradeError> {
    let sq_version = fs::read_to_string(kept_dir.join("sq.version")).map_err(|_| {
        DowngradeError::VerificationFailed {
            detail: "Kept Windows version is missing sq.version.".to_string(),
        }
    })?;
    validate_nuspec_xml(&sq_version, target_version)
        .map_err(|detail| DowngradeError::VerificationFailed { detail })?;
    if !kept_dir.join("Ghostex.exe").is_file() {
        return Err(DowngradeError::VerificationFailed {
            detail: "Kept Windows version is missing Ghostex.exe.".to_string(),
        });
    }
    Ok(())
}

/// Downloads, checksum-verifies, unpacks, Authenticode-verifies, backs up data, and starts the
/// session-preserving Windows folder swap.
pub(crate) fn run_download_and_swap(
    version: &str,
    cancel: &AtomicBool,
    events: &Sender<DowngradeEvent>,
    server_stopped: &AtomicBool,
) -> Result<(), DowngradeError> {
    let channel = windows_channel(std::env::consts::ARCH).ok_or_else(|| {
        DowngradeError::ReleaseAssetMissing {
            version: version.to_string(),
        }
    })?;
    let current_dir = current_app_dir().ok_or(DowngradeError::NotReleaseInstall)?;
    if !current_dir.join("sq.version").is_file() {
        return Err(DowngradeError::NotReleaseInstall);
    }

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::CheckingSpace));
    let feed_url = windows_version_feed_url(version, channel).ok_or_else(|| {
        DowngradeError::ReleaseAssetMissing {
            version: version.to_string(),
        }
    })?;
    let feed_text =
        fetch_text(&feed_url, Duration::from_secs(15), FEED_MAX_BYTES).map_err(|e| match e {
            ureq::Error::StatusCode(404) => DowngradeError::ReleaseAssetMissing {
                version: version.to_string(),
            },
            other if is_no_internet_error(&other) => DowngradeError::NoInternet,
            other => DowngradeError::DownloadInterrupted {
                detail: other.to_string(),
            },
        })?;
    let asset = parse_windows_feed_asset(&feed_text, version, channel)
        .map_err(|detail| DowngradeError::VerificationFailed { detail })?;
    let nupkg_url =
        windows_nupkg_url(version, channel).ok_or_else(|| DowngradeError::ReleaseAssetMissing {
            version: version.to_string(),
        })?;

    let stage_root = stage_dir();
    let app_bytes = directory_bytes(&current_dir).max(asset.size.saturating_mul(2));
    let backup_bytes = super::backup::estimate_backup_bytes();
    let required = asset
        .size
        .saturating_add(app_bytes)
        .saturating_add(backup_bytes)
        .saturating_add(SPACE_MARGIN_BYTES);
    if let Some(available) = free_bytes_at(&stage_root)
        && available < required
    {
        return Err(DowngradeError::DiskFull {
            required_bytes: required,
            available_bytes: available,
            path: stage_root,
        });
    }

    fs::create_dir_all(&stage_root).map_err(|error| DowngradeError::SwapLaunchFailed {
        detail: format!("Could not create downgrade staging directory: {error}"),
    })?;
    let nupkg_partial = stage_root.join(format!("{}.part", asset.file_name));
    let nupkg_file = stage_root.join(&asset.file_name);
    let _ = fs::remove_file(&nupkg_partial);
    let _ = fs::remove_file(&nupkg_file);

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::Downloading {
        received_bytes: 0,
        total_bytes: Some(asset.size),
        progress: Some(0.0),
    }));
    let downloaded = download_to_file_cancellable(
        &nupkg_url,
        &nupkg_partial,
        Some(asset.size),
        MAX_NUPKG_BYTES,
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
        let _ = fs::remove_file(&nupkg_partial);
        return Err(error);
    }
    fs::rename(&nupkg_partial, &nupkg_file).map_err(|error| {
        let _ = fs::remove_file(&nupkg_partial);
        DowngradeError::SwapLaunchFailed {
            detail: format!("Could not finalize downloaded Windows package: {error}"),
        }
    })?;

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::Verifying));
    if let Err(detail) = verify_nupkg_file_checksum(&nupkg_file, asset.size, &asset.sha256) {
        let _ = fs::remove_file(&nupkg_file);
        return Err(DowngradeError::VerificationFailed { detail });
    }
    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_file(&nupkg_file);
        return Err(DowngradeError::Cancelled);
    }

    let app_partial = stage_root.join("app.partial");
    let app_staged = stage_root.join("app");
    let _ = fs::remove_dir_all(&app_partial);
    let _ = fs::remove_dir_all(&app_staged);
    let extract_result = extract_and_verify_nupkg(&nupkg_file, &app_partial, version, cancel);
    let _ = fs::remove_file(&nupkg_file);
    if let Err(error) = extract_result {
        let _ = fs::remove_dir_all(&app_partial);
        return Err(error);
    }

    if let Err(error) = verify_windows_authenticode(&app_partial, &current_dir) {
        let _ = fs::remove_dir_all(&app_partial);
        return Err(error);
    }
    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_dir_all(&app_partial);
        return Err(DowngradeError::Cancelled);
    }

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::BackingUpData));
    let backup = match create_data_backup(THIS_VERSION, version, cancel, server_stopped) {
        Ok(backup) => backup,
        Err(error) => {
            let _ = fs::remove_dir_all(&app_partial);
            return Err(error);
        }
    };
    if cancel.load(Ordering::Acquire) {
        let _ = fs::remove_dir_all(&app_partial);
        return Err(DowngradeError::Cancelled);
    }
    let damaged = !backup.damaged.is_empty();
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::DataCopied {
        damaged,
    }));
    if damaged && let Err(error) = wait_damaged_notice_cancellable(cancel, DAMAGED_NOTICE_PAUSE) {
        let _ = fs::remove_dir_all(&app_partial);
        return Err(error);
    }

    fs::rename(&app_partial, &app_staged).map_err(|error| {
        let _ = fs::remove_dir_all(&app_partial);
        DowngradeError::SwapLaunchFailed {
            detail: format!("Could not stage Windows app folder: {error}"),
        }
    })?;

    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::PreparingInstall));
    super::downgrade::sleep_running_native_chats_best_effort(version);
    if let Err(detail) = swap::start_staged(version, &app_staged, false, Some(&stage_root)) {
        let _ = fs::remove_dir_all(&app_staged);
        return Err(DowngradeError::SwapLaunchFailed { detail });
    }
    let _ = events.send(DowngradeEvent::Stage(DowngradeStage::ReadyToQuit));
    Ok(())
}

fn current_app_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

fn extract_and_verify_nupkg(
    nupkg_path: &Path,
    dest_dir: &Path,
    expected_version: &str,
    cancel: &AtomicBool,
) -> Result<(), DowngradeError> {
    let file = File::open(nupkg_path).map_err(|error| DowngradeError::VerificationFailed {
        detail: format!("Could not open downloaded Windows package: {error}"),
    })?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| DowngradeError::VerificationFailed {
            detail: format!("Downloaded Windows package is not a valid archive: {error}"),
        })?;

    // Validate Ghostex.nuspec first before extracting a single file.
    {
        let mut nuspec =
            archive
                .by_name("Ghostex.nuspec")
                .map_err(|_| DowngradeError::VerificationFailed {
                    detail: "Downloaded Windows package is missing Ghostex.nuspec.".to_string(),
                })?;
        let mut xml = String::new();
        nuspec
            .by_ref()
            .take(256 * 1024)
            .read_to_string(&mut xml)
            .map_err(|error| DowngradeError::VerificationFailed {
                detail: format!("Could not read Ghostex.nuspec: {error}"),
            })?;
        validate_nuspec_xml(&xml, expected_version)
            .map_err(|detail| DowngradeError::VerificationFailed { detail })?;
    }

    fs::create_dir_all(dest_dir).map_err(|error| DowngradeError::SwapLaunchFailed {
        detail: format!("Could not create staging directory: {error}"),
    })?;
    let mut extracted_any = false;
    for index in 0..archive.len() {
        if cancel.load(Ordering::Acquire) {
            return Err(DowngradeError::Cancelled);
        }
        let mut entry =
            archive
                .by_index(index)
                .map_err(|error| DowngradeError::VerificationFailed {
                    detail: format!("Could not read package entry: {error}"),
                })?;
        if entry.is_dir() {
            continue;
        }
        let entry_name = entry
            .name()
            .map_err(|error| DowngradeError::VerificationFailed {
                detail: format!("Downloaded Windows package has an unreadable entry name: {error}"),
            })?;
        let Some(relative) = safe_nupkg_app_relative_path(entry_name.as_ref()) else {
            continue;
        };
        let target = dest_dir.join(&relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| DowngradeError::SwapLaunchFailed {
                detail: format!("Could not create folder in staging directory: {error}"),
            })?;
        }
        let mut out = File::create(&target).map_err(|error| DowngradeError::SwapLaunchFailed {
            detail: format!("Could not write {}: {error}", relative.display()),
        })?;
        std::io::copy(&mut entry, &mut out).map_err(|error| DowngradeError::SwapLaunchFailed {
            detail: format!("Could not extract {}: {error}", relative.display()),
        })?;
        extracted_any = true;
    }
    if !extracted_any {
        return Err(DowngradeError::VerificationFailed {
            detail: "Downloaded Windows package contained no application files.".to_string(),
        });
    }

    // Verify extracted sq.version matches expected version as well.
    let sq_version = fs::read_to_string(dest_dir.join("sq.version")).map_err(|_| {
        DowngradeError::VerificationFailed {
            detail: "Extracted Windows package is missing sq.version.".to_string(),
        }
    })?;
    validate_nuspec_xml(&sq_version, expected_version)
        .map_err(|detail| DowngradeError::VerificationFailed { detail })?;
    Ok(())
}

/// Checks Valid, timestamped Authenticode signatures on EVERY `.exe`, `.dll`, and `.node` inside
/// `staged_dir` outside `code-server/` (matching `tooling/release-gpui/certum-verify-package.ps1`),
/// requires all core executables to be present, and requires each signer certificate to match
/// either the running `Ghostex.exe`'s valid signer thumbprint or the exact Certum Common Name
/// (`WINDOWS_PUBLISHER_CN`).
fn verify_windows_authenticode(
    staged_dir: &Path,
    current_dir: &Path,
) -> Result<(), DowngradeError> {
    const SCRIPT: &str = r#"
param(
  [Parameter(Mandatory = $true)][string]$StagedDir,
  [string]$CurrentExe,
  [Parameter(Mandatory = $true)][string]$PublisherCn,
  [Parameter(ValueFromRemainingArguments = $true)][string[]]$RequiredRelative
)
$ErrorActionPreference = 'Stop'
$expectedThumb = $null
if ($CurrentExe -and (Test-Path -LiteralPath $CurrentExe)) {
  $cur = Get-AuthenticodeSignature -LiteralPath $CurrentExe
  if ($cur.Status -eq 'Valid' -and $cur.SignerCertificate -and $cur.TimeStamperCertificate) {
    $expectedThumb = $cur.SignerCertificate.Thumbprint
  }
}
$root = (Resolve-Path -LiteralPath $StagedDir).Path.TrimEnd('\', '/')
foreach ($rel in $RequiredRelative) {
  $full = Join-Path $root ($rel -replace '/', '\')
  if (-not (Test-Path -LiteralPath $full)) {
    Write-Error "Missing required Windows executable: $rel"
    exit 2
  }
}
$files = @(Get-ChildItem -LiteralPath $root -Recurse -File | Where-Object {
  $rel = $_.FullName.Substring($root.Length)
  ($_.Extension -match '^\.(exe|dll|node)$') -and ($rel -notmatch '[\\/]code-server[\\/]')
})
if ($files.Count -eq 0) {
  Write-Error "No Windows executables found to verify."
  exit 2
}
foreach ($item in $files) {
  $sig = Get-AuthenticodeSignature -LiteralPath $item.FullName
  if ($sig.Status -ne 'Valid' -or -not $sig.SignerCertificate -or -not $sig.TimeStamperCertificate) {
    Write-Error "Invalid Authenticode signature on $($item.FullName) (status=$($sig.Status))"
    exit 3
  }
  $thumbOk = $expectedThumb -and ($sig.SignerCertificate.Thumbprint -eq $expectedThumb)
  $cn = $sig.SignerCertificate.GetNameInfo([System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false)
  $cnOk = $cn -ceq $PublisherCn
  if (-not ($thumbOk -or $cnOk)) {
    Write-Error "Untrusted Authenticode signer on $($item.FullName) (CN=$cn)"
    exit 4
  }
}
exit 0
"#;
    let script_path = stage_dir().join("verify-authenticode.ps1");
    fs::write(&script_path, SCRIPT).map_err(|error| DowngradeError::VerificationFailed {
        detail: format!("Could not write Authenticode verification helper: {error}"),
    })?;

    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script_path)
        .arg("-StagedDir")
        .arg(staged_dir)
        .arg("-CurrentExe")
        .arg(current_dir.join("Ghostex.exe"))
        .arg("-PublisherCn")
        .arg(WINDOWS_PUBLISHER_CN);
    for rel in WINDOWS_REQUIRED_SIGNED_BINARIES {
        command.arg(rel);
    }
    let output = command
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| DowngradeError::VerificationFailed {
            detail: format!("Could not run Authenticode signature check: {error}"),
        });
    let _ = fs::remove_file(&script_path);
    let output = output?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(DowngradeError::VerificationFailed {
            detail: if stderr.is_empty() {
                "Extracted Windows binaries failed Authenticode signature verification.".to_string()
            } else {
                stderr
            },
        });
    }
    Ok(())
}
