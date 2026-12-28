//! Where Ghostex goes, and putting it there in one step.
use objc2_foundation::{
    NSFileManager, NSSearchPathDirectory, NSSearchPathDomainMask, NSString, NSURL,
};
use std::{
    ffi::CString,
    fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

pub const APP_NAME: &str = "Ghostex.app";

pub enum Place {
    /// The folder Ghostex goes into.
    Folder(PathBuf),
    /// This account can't change Applications.
    NeedsAdministrator { installed_for_everyone: bool },
}

pub fn everyone() -> PathBuf {
    PathBuf::from("/Applications")
}

/// The Applications folder in the account's own home folder.
pub fn only_me() -> PathBuf {
    PathBuf::from(objc2_foundation::NSHomeDirectory().to_string()).join("Applications")
}

/// Applications, or the account's own Applications folder when that is where its Ghostex already is.
pub fn choose() -> Place {
    let (everyone, only_me) = (everyone(), only_me());
    let installed_for_everyone = everyone.join(APP_NAME).exists();
    if !installed_for_everyone && only_me.join(APP_NAME).exists() {
        return Place::Folder(only_me);
    }
    if can_write(&everyone) && (!installed_for_everyone || can_write(&everyone.join(APP_NAME))) {
        Place::Folder(everyone)
    } else {
        Place::NeedsAdministrator {
            installed_for_everyone,
        }
    }
}

fn can_write(path: &Path) -> bool {
    c_path(path).is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
}

/// An empty folder on the same disk as `folder`, which macOS clears by itself if the installer is stopped halfway.
pub fn staging_folder(folder: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let url = NSFileManager::defaultManager()
        .URLForDirectory_inDomain_appropriateForURL_create_error(
            NSSearchPathDirectory::ItemReplacementDirectory,
            NSSearchPathDomainMask::UserDomainMask,
            Some(&NSURL::fileURLWithPath(&NSString::from_str(
                &folder.to_string_lossy(),
            ))),
            true,
        )
        .map_err(|error| io::Error::other(error.localizedDescription().to_string()))?;
    let path = url
        .path()
        .ok_or_else(|| io::Error::other("the folder for the new app has no path"))?;
    Ok(PathBuf::from(path.to_string()))
}

/// Moves the unpacked app into `folder`.
///
/// CDXC:Release 2026-12-26 WHY: the old and the new app change places in one step, so Applications never holds half an app or none, and a Ghostex server still running from the old one keeps its open files until Ghostex restarts it. That is also what an update does. macOS allows changing another app only when both are signed by the same developer, which the signature check before this made sure of.
pub fn put_in_place(unpacked: &Path, folder: &Path) -> io::Result<()> {
    let installed = folder.join(APP_NAME);
    let flags = if installed.exists() {
        libc::RENAME_SWAP
    } else {
        libc::RENAME_EXCL
    };
    let (from, to) = (c_path(unpacked)?, c_path(&installed)?);
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), flags) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
