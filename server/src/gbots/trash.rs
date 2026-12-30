//! Moving a folder or a file to the user's Trash (the macOS Trash, the freedesktop.org Trash on
//! Linux, the Recycle Bin on Windows) under a name of the caller's choosing, so a GBot's folder (its
//! instructions, memory and files) can be put back by hand after the bot is removed, and a file the
//! user deletes in the Library too.

use std::path::Path;

/// A name in `dir` not taken yet: `<name>`, then `<name> 2`, …
fn free_trash_name(dir: &Path, name: &str) -> String {
    (1..)
        .map(|n| {
            if n == 1 {
                name.to_string()
            } else {
                format!("{name} {n}")
            }
        })
        .find(|name| !dir.join(name).exists())
        .unwrap_or_else(|| name.to_string())
}

/// Moves `from` into the Trash as `to`. A file of another disk is copied there, compared, and only
/// then taken away.
#[cfg(unix)]
fn put(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices && from.is_file() => {
            crate::library::copy_as(from, to)?;
            std::fs::remove_file(from)
        }
        moved => moved,
    }
}

/// Moves a folder or file to the user's Trash (macOS `~/.Trash`).
#[cfg(target_os = "macos")]
pub(crate) fn move_to_trash(home: &Path, folder: &Path, name: &str) -> Result<(), String> {
    let trash = home.join(".Trash");
    std::fs::create_dir_all(&trash).map_err(|error| error.to_string())?;
    let target = trash.join(free_trash_name(&trash, name));
    put(folder, &target)
        .map_err(|error| format!("could not move {} to the Trash: {error}", folder.display()))
}

/// Moves a folder or file to the user's Trash (the freedesktop.org Trash, with its `.trashinfo`, so file
/// managers can put it back).
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn move_to_trash(home: &Path, folder: &Path, name: &str) -> Result<(), String> {
    let data_home = ghostex_paths::xdg_dir_for_home(home, "XDG_DATA_HOME", ".local/share");
    let trash = data_home.join("Trash");
    let (files, info) = (trash.join("files"), trash.join("info"));
    std::fs::create_dir_all(&files).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&info).map_err(|error| error.to_string())?;
    let name = free_trash_name(&files, name);
    let deleted_at = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
    std::fs::write(
        info.join(format!("{name}.trashinfo")),
        format!(
            "[Trash Info]\nPath={}\nDeletionDate={deleted_at}\n",
            folder.display()
        ),
    )
    .map_err(|error| error.to_string())?;
    put(folder, &files.join(&name)).map_err(|error| {
        let _ = std::fs::remove_file(info.join(format!("{name}.trashinfo")));
        format!("could not move {} to the Trash: {error}", folder.display())
    })
}

/// Ends with 3 unless Windows keeps the file at `GHOSTEX_TRASH_PATH` in a Recycle Bin. Asked to
/// recycle a file of a USB stick or a network drive, one larger than the bin, or any file while the
/// bin is turned off, Windows deletes it for good and says nothing.
#[cfg(windows)]
const ONLY_WITH_RECYCLE_BIN: &str = r#"
$ErrorActionPreference = 'Stop'
try {
  $file = Get-Item -LiteralPath $env:GHOSTEX_TRASH_PATH -Force
  $volume = Get-Volume -FilePath $file.FullName
  if ("$($volume.DriveType)" -ne 'Fixed' -or -not $volume.Size) { exit 3 }
  foreach ($hive in 'HKCU:', 'HKLM:') {
    $rules = Get-ItemProperty "$hive\Software\Microsoft\Windows\CurrentVersion\Policies\Explorer" -ErrorAction SilentlyContinue
    if ($rules.NoRecycleFiles) { exit 3 }
  }
  $room = $volume.Size / 100
  if ($volume.UniqueId -notmatch '\{[0-9a-fA-F-]+\}') { exit 3 }
  $bin = Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\$($Matches[0])" -ErrorAction SilentlyContinue
  if ($bin.NukeOnDelete) { exit 3 }
  if ($null -ne $bin.MaxCapacity) { $room = $bin.MaxCapacity * 1MB }
  if ($file.Length -ge $room) { exit 3 }
} catch { exit 3 }
"#;

/// Moves a folder or file to the Recycle Bin. A file that Windows would delete for good stays.
#[cfg(windows)]
pub(crate) fn move_to_trash(_home: &Path, folder: &Path, _name: &str) -> Result<(), String> {
    let (delete, check) = if folder.is_file() {
        ("DeleteFile", ONLY_WITH_RECYCLE_BIN)
    } else {
        ("DeleteDirectory", "")
    };
    let command = format!("{check}Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::{delete}($env:GHOSTEX_TRASH_PATH, 'OnlyErrorDialogs', 'SendToRecycleBin')");
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &command])
        .env("GHOSTEX_TRASH_PATH", folder)
        .stdin(std::process::Stdio::null())
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else if status.code() == Some(3) {
        Err("There is no Recycle Bin for this file, so it was not deleted.".to_string())
    } else {
        Err(format!(
            "could not move {} to the Recycle Bin",
            folder.display()
        ))
    }
}
