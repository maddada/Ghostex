//! Going back: a small script, started detached, waits for Ghostex to quit, puts the kept or
//! newly verified older app where Ghostex runs from and starts it. If the swap can't finish, the
//! version that was running is put back, a failure marker (`go-back-failed.json`) is written so
//! `launch_story()` surfaces `LaunchStory::GoBackFailed`, and the running version is started again
//! so a failed go back never leaves no Ghostex. What happened goes to `go-back.log` in the logs
//! folder.
//!
//! The caller quits right after `start` / `start_staged` / `start_appimage_downgrade` returns Ok.
use super::keep::kept_app_path;
use super::{
    GoBackHow, GoBackOffer, clear_failed_marker, failed_marker_path, kept_dir, note_going_back,
    revert_going_back,
};
use std::path::{Path, PathBuf};

const LOG_FILE: &str = "go-back.log";

fn log_path() -> PathBuf {
    crate::support_logs::logs_directory().join(LOG_FILE)
}

/// Starts going back to `offer.previous`. Only for `GoBackHow::Swap`; the other ways are the
/// caller's (copy the command, open the page).
pub(crate) fn start(offer: &GoBackOffer) -> Result<(), String> {
    if offer.how != GoBackHow::Swap {
        return Err("This computer can't go back by itself.".to_string());
    }
    let kept = kept_app_path().ok_or("The previous version is no longer on this computer.")?;
    // CDXC:Release 2026-12-30 WHY:
    // Sparkle installs an update that is ready, held for later or left in its window, as soon as
    // Ghostex quits: the newer version would land on the one gone back to while the script swaps.
    #[cfg(target_os = "macos")]
    super::downgrade_macos::prepare_kept_swap();
    let started = start_staged(&offer.previous, &kept, true, None);
    #[cfg(target_os = "macos")]
    if started.is_err() {
        super::downgrade_macos::restore_after_swap_launch_failure();
    }
    started
}

/// Starts swapping a verified older app at `staged_app` into the running install's location once
/// Ghostex quits. Only called at `DowngradeStage::PreparingInstall` (or crash-recovery `start`).
pub(crate) fn start_staged(
    target_version: &str,
    staged_app: &Path,
    is_kept_swap: bool,
    cleanup_dir: Option<&Path>,
) -> Result<(), String> {
    let _ = std::fs::create_dir_all(crate::support_logs::logs_directory());
    clear_failed_marker();
    note_going_back(target_version);
    if let Err(error) = spawn_swap(target_version, staged_app, is_kept_swap, cleanup_dir) {
        revert_going_back();
        return Err(error);
    }
    crate::support_logs::append(
        crate::support_logs::GpuiSupportLog::HostLifecycle,
        "goBack.started",
        serde_json::json!({
            "from": super::THIS_VERSION,
            "to": target_version,
            "keptSwap": is_kept_swap,
        }),
    );
    Ok(())
}

/// Linux AppImage: swaps in a newly downloaded, OpenPGP-verified older AppImage once Ghostex quits.
#[cfg(target_os = "linux")]
pub(crate) fn start_appimage_downgrade(
    target_version: &str,
    verified_appimage: &Path,
) -> Result<(), String> {
    use std::os::unix::process::CommandExt as _;
    let install = crate::linux_updater::appimage_install()
        .ok_or_else(|| "This copy of Ghostex was not installed from the AppImage.".to_string())?;
    let source = crate::linux_updater::recorded_appimage_source(&install);
    let _ = std::fs::create_dir_all(crate::support_logs::logs_directory());
    clear_failed_marker();
    note_going_back(target_version);

    let mut command = std::process::Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(APPIMAGE_DOWNGRADE_SCRIPT)
        .arg("ghostex-downgrade-appimage")
        .arg(std::process::id().to_string())
        .arg(verified_appimage)
        .arg(install.install_dir())
        .arg(source.as_deref().unwrap_or(Path::new("")))
        .arg(log_path())
        .arg(install.update_lock_path())
        .arg(install.source_record_path())
        .arg(failed_marker_path())
        .arg(target_version)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::linux_updater::prepare_relaunch_environment(&mut command);
    // SAFETY: setsid only detaches the child from this process's session; it allocates nothing.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    if let Err(error) = command.spawn() {
        revert_going_back();
        return Err(format!("Could not start going back: {error}"));
    }
    crate::support_logs::append(
        crate::support_logs::GpuiSupportLog::HostLifecycle,
        "goBack.started",
        serde_json::json!({
            "from": super::THIS_VERSION,
            "to": target_version,
            "keptSwap": false,
        }),
    );
    Ok(())
}

/// macOS: `$1` Ghostex's pid, `$2` running bundle, `$3` staged/kept bundle, `$4` kept folder,
/// `$5` log, `$6` bundle id, `$7` running build number to skip (may be empty), `$8` failed marker
/// JSON path, `$9` target version, `$10` is_kept_swap (`1` or `0`), `$11` optional staging parent
/// folder to remove after swap.
///
/// The skip is Sparkle's own "Skip This Version" (`SUSkippedVersion`), keeping the numerically
/// highest build so chained downgrades (15.1.0 -> 15.0.2 -> 14.3.0) never lower the skip floor.
#[cfg(target_os = "macos")]
const SWAP_SCRIPT: &str = r#"
set -u
pid=$1 app=$2 kept=$3 keep_dir=$4 log=$5 bundle_id=$6 skip_build=$7 failed_marker=$8 target_ver=$9 is_kept=${10} cleanup_dir=${11}
exec >>"$log" 2>&1
echo "$(date '+%F %T') going back to $target_ver: $kept -> $app"
write_failed() {
	code=$1 detail=$2
	mkdir -p "$(dirname "$failed_marker")" 2>/dev/null || true
	esc=$(printf '%s' "$detail" | sed 's/\\/\\\\/g; s/"/\\"/g')
	printf '{"to":"%s","code":"%s","detail":"%s"}\n' "$target_ver" "$code" "$esc" >"$failed_marker"
}
cleanup_staged() {
	if [ "$is_kept" != "1" ] && [ -n "$cleanup_dir" ] && [ -d "$cleanup_dir" ]; then
		rm -rf "$cleanup_dir"
	fi
}
waited=0
while kill -0 "$pid" 2>/dev/null; do
	sleep 0.2
	waited=$((waited + 1))
	[ "$waited" -lt 900 ] || { echo "Ghostex did not quit; nothing changed"; write_failed swapRollback "Ghostex did not quit in time."; cleanup_staged; exit 1; }
done
mkdir -p "$keep_dir"
aside="$keep_dir/going-back-from.app"
rm -rf "$aside"
if ! mv "$app" "$aside"; then
	echo "could not move the running app aside; nothing changed"
	write_failed swapRollback "Could not replace the installed Ghostex app."
	cleanup_staged
	open "$app"
	exit 1
fi
if ! mv "$kept" "$app"; then
	echo "could not put the older app in place; putting the running one back"
	mv "$aside" "$app"
	write_failed swapRollback "Could not move the chosen version into place."
	cleanup_staged
	open "$app"
	exit 1
fi
if [ "$is_kept" = "1" ]; then
	rm -f "$keep_dir/kept.json"
fi
cleanup_staged
if [ -n "$bundle_id" ] && [ -n "$skip_build" ]; then
	existing=$(defaults read "$bundle_id" SUSkippedVersion 2>/dev/null || true)
	best=$skip_build
	case "$existing" in
	''|*[!0-9]*) ;;
	*)
		case "$skip_build" in
		''|*[!0-9]*) ;;
		*) [ "$existing" -gt "$skip_build" ] && best=$existing ;;
		esac
		;;
	esac
	defaults write "$bundle_id" SUSkippedVersion "$best" || true
fi
echo "went back to $target_ver; starting $app"
open "$app"
rm -rf "$aside"
"#;

#[cfg(target_os = "macos")]
fn spawn_swap(
    target_version: &str,
    kept: &Path,
    is_kept_swap: bool,
    cleanup_dir: Option<&Path>,
) -> Result<(), String> {
    use std::ffi::OsString;
    let app = super::keep::running_app_bundle().ok_or("can't tell where Ghostex runs from")?;
    let bundle_id = bundle_identifier(&app).unwrap_or_default();
    // The build to skip is the running one: the kept file names the one going back to.
    let skip_build = running_build(&app).unwrap_or_default();
    let args: Vec<OsString> = vec![
        "-c".into(),
        SWAP_SCRIPT.into(),
        "ghostex-go-back".into(),
        std::process::id().to_string().into(),
        app.into_os_string(),
        kept.as_os_str().to_owned(),
        kept_dir().into_os_string(),
        log_path().into_os_string(),
        bundle_id.into(),
        skip_build.into(),
        failed_marker_path().into_os_string(),
        target_version.into(),
        if is_kept_swap { "1" } else { "0" }.into(),
        cleanup_dir.map_or_else(OsString::new, |dir| dir.as_os_str().to_owned()),
    ];
    // Its own session, started without forking the app (spawn_without_fork.rs).
    crate::spawn_without_fork::spawn_detached_session(std::path::Path::new("/bin/sh"), &args)
        .map(|_| ())
        .map_err(|error| format!("Could not start going back: {error}"))
}

#[cfg(target_os = "macos")]
pub(crate) fn plist_value(app: &std::path::Path, key: &str) -> Option<String> {
    let output = std::process::Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    let value = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (output.status.success() && !value.is_empty()).then_some(value)
}

#[cfg(target_os = "macos")]
pub(crate) fn bundle_identifier(app: &std::path::Path) -> Option<String> {
    plist_value(app, "CFBundleIdentifier")
}

#[cfg(target_os = "macos")]
pub(crate) fn running_build(app: &std::path::Path) -> Option<String> {
    plist_value(app, "CFBundleVersion")
}

/// Windows: `-ProcessId` Ghostex's pid, `-App` the folder it runs from (Velopack's `current`),
/// `-Kept` the kept or staged folder, `-Log`, `-Pause` the tray helper's pause file,
/// `-FailedMarker` path for `go-back-failed.json`, `-TargetVersion`, `-IsKeptSwap`, `-CleanupDir`.
///
/// CDXC:Release 2026-11-30 WHY:
/// The script waited only for Ghostex itself. After the swap the folder moved aside still held
/// GhostexEditor.exe and gxserver.exe: the editor helper of the version gone back from kept
/// running with nobody using it, Windows would not delete a running program's file, and the
/// leftover folder made the next Go back fail to move the app aside. What still runs from the
/// moved folder is now stopped before the kept version starts, found by the path of its program
/// and never by its name, so nothing outside it is touched. The session hosts
/// (`resources\native\wmx.exe`) and the agent hosts and connectors they start
/// (`resources\native\ghostex.exe`) are the exception: they keep running so sessions survive.
#[cfg(target_os = "windows")]
const SWAP_SCRIPT: &str = r#"
param(
  [int]$ProcessId,
  [string]$App,
  [string]$Kept,
  [string]$Log,
  [string]$Pause,
  [string]$FailedMarker,
  [string]$TargetVersion,
  [int]$IsKeptSwap,
  [string]$CleanupDir
)
function Note($text) { Add-Content -LiteralPath $Log -Value ("{0} {1}" -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $text) }
function WriteFailed($code, $detail) {
  if (-not $FailedMarker) { return }
  try {
    $parent = Split-Path -Parent $FailedMarker
    if ($parent) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
    $obj = [ordered]@{ to = $TargetVersion; code = $code; detail = $detail }
    $json = $obj | ConvertTo-Json -Compress
    [IO.File]::WriteAllText($FailedMarker, $json, (New-Object System.Text.UTF8Encoding($false)))
  } catch {}
}
function CleanupStaged {
  if ($IsKeptSwap -ne 1 -and $CleanupDir -and (Test-Path -LiteralPath $CleanupDir)) {
    Remove-Item -LiteralPath $CleanupDir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
$sep = [IO.Path]::DirectorySeparatorChar
$trayHelper = [IO.Path]::Combine($App, 'resources', 'native', 'ghostex-tray.exe')
function PauseTray {
  if ($Pause) { Set-Content -LiteralPath $Pause -NoNewline -Value ([DateTimeOffset]::UtcNow.AddMinutes(10).ToUnixTimeMilliseconds()) -ErrorAction SilentlyContinue }
  @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.Equals($trayHelper, [StringComparison]::OrdinalIgnoreCase) }) | ForEach-Object { Note "stopping the tray icon ($($_.Id))"; Stop-Process -InputObject $_ -Force -ErrorAction SilentlyContinue; Wait-Process -InputObject $_ -Timeout 5 -ErrorAction SilentlyContinue }
}
function StartGhostex {
  if ($Pause) { Remove-Item -LiteralPath $Pause -Force -ErrorAction SilentlyContinue }
  Start-Process -FilePath (Join-Path $App 'Ghostex.exe')
}
function RunningFrom($folder) {
  $inside = $folder.TrimEnd($sep) + $sep
  @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($inside, [StringComparison]::OrdinalIgnoreCase) })
}
function LeftOver($folder) {
  $native = $folder.TrimEnd($sep) + $sep + 'resources' + $sep + 'native' + $sep
  $keep = @(($native + 'wmx.exe'), ($native + 'ghostex.exe'))
  @(RunningFrom $folder | Where-Object { $p = $_.Path; -not ($keep | Where-Object { $p.Equals($_, [StringComparison]::OrdinalIgnoreCase) }) })
}
Note "going back to ${TargetVersion}: $Kept -> $App"
try { Wait-Process -Id $ProcessId -Timeout 180 -ErrorAction Stop } catch { if (Get-Process -Id $ProcessId -ErrorAction SilentlyContinue) { Note 'Ghostex did not quit; nothing changed'; WriteFailed 'swapRollback' 'Ghostex did not quit in time.'; CleanupStaged; exit 1 } }
PauseTray
$asideName = (Split-Path -Leaf $App) + '.going-back-from'
Get-ChildItem -LiteralPath (Split-Path -Parent $App) -Directory -ErrorAction SilentlyContinue | Where-Object { $_.Name.StartsWith($asideName, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { Remove-Item -LiteralPath $_.FullName -Recurse -Force -ErrorAction SilentlyContinue }
$aside = "$App.going-back-from"
for ($n = 2; Test-Path -LiteralPath $aside; $n++) { $aside = "$App.going-back-from-$n" }
$moved = $false
for ($i = 0; $i -lt 40 -and -not $moved; $i++) {
  try { Rename-Item -LiteralPath $App -NewName (Split-Path -Leaf $aside) -ErrorAction Stop; $moved = $true }
  catch {
    if ($i -eq 10) {
      RunningFrom $App | ForEach-Object { Note "stopping $($_.Name) ($($_.Id))"; Stop-Process -InputObject $_ -Force -ErrorAction SilentlyContinue }
    }
    Start-Sleep -Milliseconds 500
  }
}
if (-not $moved) { Note 'could not move the running app aside; nothing changed'; WriteFailed 'swapRollback' 'Could not replace the installed Ghostex folder.'; CleanupStaged; StartGhostex; exit 1 }
try { Move-Item -LiteralPath $Kept -Destination $App -ErrorAction Stop }
catch { Note "could not put the older app in place ($_); putting the running one back"; Rename-Item -LiteralPath $aside -NewName (Split-Path -Leaf $App); WriteFailed 'swapRollback' "Could not move the chosen version into place ($($_))."; CleanupStaged; StartGhostex; exit 1 }
if ($IsKeptSwap -eq 1) {
  Remove-Item -LiteralPath (Join-Path (Split-Path -Parent $Kept) 'kept.json') -Force -ErrorAction SilentlyContinue
}
CleanupStaged
function OldVersion { @(LeftOver $App) + @(LeftOver $aside) }
OldVersion | ForEach-Object { Note "stopping $($_.Name) ($($_.Id)), left running by the version gone back from"; Stop-Process -InputObject $_ -Force -ErrorAction SilentlyContinue }
for ($i = 0; $i -lt 40 -and (OldVersion).Count -gt 0; $i++) { Start-Sleep -Milliseconds 250 }
Note "went back to $TargetVersion; starting $App"
StartGhostex
for ($i = 0; $i -lt 10 -and (Test-Path -LiteralPath $aside); $i++) {
  Remove-Item -LiteralPath $aside -Recurse -Force -ErrorAction SilentlyContinue
  if (Test-Path -LiteralPath $aside) { Start-Sleep -Milliseconds 500 }
}
if (Test-Path -LiteralPath $aside) { Note "kept $aside for now: a program still runs from it (session and agent hosts keep their sessions)" }
"#;

/// CDXC:Release 2026-11-30 WHY:
/// The script was started with DETACHED_PROCESS next to CREATE_NO_WINDOW. Windows ignores
/// CREATE_NO_WINDOW beside it, so PowerShell had no console at all and exited with 0 without
/// running the `-File` script. CREATE_NO_WINDOW alone runs headless and outlives Ghostex.
#[cfg(target_os = "windows")]
fn spawn_swap(
    target_version: &str,
    kept: &Path,
    is_kept_swap: bool,
    cleanup_dir: Option<&Path>,
) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let app = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .ok_or("can't tell where Ghostex runs from")?;
    let script_dir = kept_dir();
    let _ = std::fs::create_dir_all(&script_dir);
    let script = script_dir.join("go-back.ps1");
    std::fs::write(&script, SWAP_SCRIPT).map_err(|error| error.to_string())?;
    let mut command = std::process::Command::new("powershell.exe");
    // The older Ghostex this starts needs its own Chromium runtime, not this version's
    // (CDXC:CefRuntime 2026-11-30 in cef_component_window.rs).
    crate::cef_component_window::clear_cef_runtime_folder_for_next_launch(Some(&mut command));
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script)
        .arg("-ProcessId")
        .arg(std::process::id().to_string())
        .arg("-App")
        .arg(&app)
        .arg("-Kept")
        .arg(kept)
        .arg("-Log")
        .arg(log_path())
        .arg("-Pause")
        .arg(ghostex_paths::windows_tray_pause::pause_file(&app).unwrap_or_default())
        .arg("-FailedMarker")
        .arg(failed_marker_path())
        .arg("-TargetVersion")
        .arg(target_version)
        .arg("-IsKeptSwap")
        .arg(if is_kept_swap { "1" } else { "0" })
        .arg("-CleanupDir")
        .arg(cleanup_dir.unwrap_or(Path::new("")))
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not start going back: {error}"))
}

/// Linux AppImage kept-copy swap: `$1` Ghostex's pid, `$2` install copy, `$3` kept copy,
/// `$4` kept folder, `$5` log, `$6` failed marker JSON path, `$7` target version, `$8` is_kept_swap.
#[cfg(target_os = "linux")]
const SWAP_SCRIPT: &str = r#"
set -u
pid=$1 install=$2 kept=$3 keep_dir=$4 log=$5 failed_marker=$6 target_ver=$7 is_kept=$8
exec >>"$log" 2>&1
echo "$(date '+%F %T') going back to $target_ver: $kept -> $install"
write_failed() {
	code=$1 detail=$2
	mkdir -p "$(dirname "$failed_marker")" 2>/dev/null || true
	esc=$(printf '%s' "$detail" | sed 's/\\/\\\\/g; s/"/\\"/g')
	printf '{"to":"%s","code":"%s","detail":"%s"}\n' "$target_ver" "$code" "$esc" >"$failed_marker"
}
start_installed() {
	if [ -x "$install/ghostex-gpui-runtime" ]; then
		exec "$install/ghostex-gpui-runtime" >/dev/null 2>&1
	else
		exec "$install/Ghostex" >/dev/null 2>&1
	fi
}
waited=0
while kill -0 "$pid" 2>/dev/null; do
	sleep 0.2
	waited=$((waited + 1))
	[ "$waited" -lt 900 ] || { echo "Ghostex did not quit; nothing changed"; write_failed swapRollback "Ghostex did not quit in time."; exit 1; }
done
aside="$install.going-back-from"
rm -rf "$aside"
if ! mv "$install" "$aside"; then
	echo "could not move the install copy aside; nothing changed"
	write_failed swapRollback "Could not replace the installed Ghostex folder."
	start_installed
fi
if ! mv "$kept" "$install"; then
	echo "could not put the kept copy in place; putting the running one back"
	mv "$aside" "$install"
	write_failed swapRollback "Could not move the chosen version into place."
	start_installed
fi
if [ "$is_kept" = "1" ]; then
	rm -f "$keep_dir/kept.json"
fi
rm -rf "$aside"
echo "went back to $target_ver; starting $install"
start_installed
"#;

/// Linux AppImage downloaded-version swap: `$1` pid, `$2` verified older AppImage, `$3` install
/// copy, `$4` recorded user AppImage path (empty if unknown), `$5` log, `$6` lock, `$7` source
/// record file, `$8` failed marker JSON path, `$9` target version.
#[cfg(target_os = "linux")]
const APPIMAGE_DOWNGRADE_SCRIPT: &str = r#"
set -u
pid=$1 new=$2 install=$3 source=$4 log=$5 lock=$6 record=$7 failed_marker=$8 target_ver=$9
exec >>"$log" 2>&1
echo "$(date '+%F %T') downgrade to $target_ver ($(basename "$new"))"
write_failed() {
	code=$1 detail=$2
	mkdir -p "$(dirname "$failed_marker")" 2>/dev/null || true
	esc=$(printf '%s' "$detail" | sed 's/\\/\\\\/g; s/"/\\"/g')
	printf '{"to":"%s","code":"%s","detail":"%s"}\n' "$target_ver" "$code" "$esc" >"$failed_marker"
}
start_installed() {
	if [ -x "$install/ghostex-gpui-runtime" ]; then
		exec "$install/ghostex-gpui-runtime" >/dev/null 2>&1
	else
		exec "$install/Ghostex" >/dev/null 2>&1
	fi
}
wait_for_exit() {
	waited=0
	while kill -0 "$pid" 2>/dev/null; do
		sleep 0.2
		waited=$((waited + 1))
		[ "$waited" -lt 900 ] || return 1
	done
	return 0
}
if command -v flock >/dev/null 2>&1; then
	exec 9>"$lock"
	if ! flock -n 9; then
		echo "another update or downgrade is running; restoring Ghostex after exit"
		wait_for_exit || { echo "Ghostex did not quit; nothing changed"; write_failed swapRollback "Ghostex did not quit in time."; rm -f "$new"; exit 1; }
		write_failed swapRollback "Another Ghostex update or downgrade was already in progress."
		rm -f "$new"
		exec 9>&-
		start_installed
	fi
fi
if ! wait_for_exit; then
	echo "Ghostex did not quit; nothing changed"
	write_failed swapRollback "Ghostex did not quit in time."
	rm -f "$new"
	exit 1
fi
stamp="$install/.ghostex-appimage"
old_id=$(cat "$stamp" 2>/dev/null || true)
snapshot="$install.downgrade-previous"
rm -rf "$snapshot"
if ! cp -al "$install" "$snapshot"; then
	echo "could not snapshot the install copy; nothing changed"
	rm -rf "$snapshot"
	write_failed swapRollback "Could not snapshot the running Ghostex copy."
	rm -f "$new"
	exec 9>&-
	start_installed
fi
installed() { id=$(cat "$stamp" 2>/dev/null || true); [ -n "$id" ] && [ "$id" != "$old_id" ]; }
wait_installed() {
	launcher=$1
	while ! installed; do
		if ! kill -0 "$launcher" 2>/dev/null; then
			installed && return 0
			return 1
		fi
		sleep 0.3
	done
	return 0
}
run_direct() {
	"$new" 9>&- >/dev/null 2>&1 &
	wait_installed "$!"
}
extract_dir="$install.downgrade-extract"
run_extracted() {
	rm -rf "$extract_dir"
	mkdir -p "$extract_dir" || return 1
	(cd "$extract_dir" && "$new" --appimage-extract >/dev/null 2>&1) || { rm -rf "$extract_dir"; return 1; }
	apprun="$extract_dir/squashfs-root/AppRun"
	[ -x "$apprun" ] || { rm -rf "$extract_dir"; return 1; }
	# Run extracted AppRun directly with a clean environment (no APPIMAGE_EXTRACT_AND_RUN leaked
	# into the started Ghostex, gxserver, or user terminals).
	"$apprun" 9>&- >/dev/null 2>&1 &
	if ! wait_installed "$!"; then
		rm -rf "$extract_dir"
		return 1
	fi
	# Wait for AppRun's appimage.lock to release so install_desktop_entry finishes before cleanup.
	appimage_lock="$(dirname "$install")/appimage.lock"
	if command -v flock >/dev/null 2>&1; then
		flock -w 5 "$appimage_lock" true 2>/dev/null || sleep 1
	else
		sleep 1
	fi
	rm -rf "$extract_dir"
	return 0
}
if ! run_direct; then
	echo "direct AppImage launch exited before installing; retrying via --appimage-extract"
	if ! run_extracted; then
		echo "the chosen version did not install; putting $old_id back"
		rm -rf "$extract_dir" "$install" && mv "$snapshot" "$install"
		write_failed swapRollback "The older AppImage could not install (missing FUSE or full disk)."
		rm -f "$new"
		exec 9>&-
		start_installed
	fi
fi
echo "installed $(cat "$stamp")"
rm -rf "$snapshot"
if [ -n "$source" ] && [ -f "$source" ]; then
	dir=$(dirname "$source")
	case "$(basename "$source")" in
	ghostex-*-linux-*.AppImage) target="$dir/$(basename "$new")" ;;
	*) target="$source" ;;
	esac
	if [ -w "$dir" ] && cp "$new" "$dir/.ghostex-downgrade.part" && chmod 755 "$dir/.ghostex-downgrade.part" && mv -f "$dir/.ghostex-downgrade.part" "$target"; then
		printf '%s' "$target" >"$record.part" && mv -f "$record.part" "$record" || rm -f "$record.part"
		echo "replaced $source with $target"
		[ "$target" = "$source" ] || rm -f "$source"
	else
		rm -f "$dir/.ghostex-downgrade.part"
		echo "left $source as it was"
	fi
fi
rm -f "$new"
"#;

#[cfg(target_os = "linux")]
fn spawn_swap(
    target_version: &str,
    kept: &Path,
    is_kept_swap: bool,
    _cleanup_dir: Option<&Path>,
) -> Result<(), String> {
    use std::os::unix::process::CommandExt as _;
    let install = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        .ok_or("can't tell where Ghostex runs from")?;
    let mut command = std::process::Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(SWAP_SCRIPT)
        .arg("ghostex-go-back")
        .arg(std::process::id().to_string())
        .arg(&install)
        .arg(kept)
        .arg(kept_dir())
        .arg(log_path())
        .arg(failed_marker_path())
        .arg(target_version)
        .arg(if is_kept_swap { "1" } else { "0" })
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::linux_updater::prepare_relaunch_environment(&mut command);
    // SAFETY: setsid only detaches the child from this process's session; it allocates nothing.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not start going back: {error}"))
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn spawn_swap(
    _target_version: &str,
    _kept: &Path,
    _is_kept_swap: bool,
    _cleanup_dir: Option<&Path>,
) -> Result<(), String> {
    Err("Going back isn't available here.".to_string())
}
