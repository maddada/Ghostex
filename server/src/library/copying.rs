//! One file's copy: made beside its place under a name of its own, checked, and only then given
//! its name, so a stop halfway leaves the original whole and at most a part file, which the next
//! start removes.
//!
//! CDXC:Library 2026-12-30 WHY:
//! Nothing is moved and no old path changes: the folder gets a copy, so chats, Live pages, shares and the picture preview read what they always read, and a stop at any moment leaves the originals whole. Where the file system can (Btrfs, XFS, APFS) the copy shares its space with the original, so it costs nothing until one of them changes. A second name for the same file (a hard link) would cost nothing on every system, but then an agent that writes over `report.pdf`, or the user editing the picture in the folder, would change both; so elsewhere it is a real copy, read back and compared, and only while the disk keeps room (`keep.rs`).

use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ghostex_paths::agents_folder::{numbered_name, take_free_name};
use sha2::{Digest as _, Sha256};

/// How a file being copied is called until it is whole: hidden, and never listed.
pub(super) const PART_ENDING: &str = ".ghostex-part";

/// A file opened to be copied. Everything after the open reads this handle, never the path again,
/// so what was checked is what is copied.
pub(super) struct Opened {
    file: File,
    /// Its real path.
    pub(super) path: PathBuf,
    pub(super) bytes: u64,
    pub(super) modified: SystemTime,
}

#[derive(Debug)]
pub(super) enum Trouble {
    /// The original is gone, no plain file, or changed while it was read.
    Gone,
    /// The copy needs `bytes` of its own and the disk has to keep room.
    NoRoom { bytes: u64 },
    /// The folder can't be written.
    Folder(io::Error),
}

impl Opened {
    /// Opens the real file behind `path`. `None` when it is no plain file, or is another one by
    /// the time it is open.
    pub(super) fn of(path: &Path) -> Option<Self> {
        let real = std::fs::canonicalize(path).ok()?;
        if !std::fs::symlink_metadata(&real).ok()?.is_file() {
            return None;
        }
        let mut options = OpenOptions::new();
        options.read(true);
        // A pipe put there in between would wait for a writer for ever.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(
            &mut options,
            libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        );
        let file = options.open(&real).ok()?;
        let metadata = file.metadata().ok()?;
        let now = std::fs::symlink_metadata(&real).ok()?;
        if !metadata.is_file()
            || !same_file(&metadata, &now)
            || std::fs::canonicalize(&real).ok().as_ref() != Some(&real)
        {
            return None;
        }
        Some(Self {
            bytes: metadata.len(),
            modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            path: super::place::real_place(&real),
            file,
        })
    }

    /// Whether `named`, by which it was opened, is only a link to it. Links among the folders above
    /// don't count (macOS's `/tmp` is one). It looks at the opened file, so nothing can be put in
    /// its place in between.
    #[cfg(unix)]
    pub(super) fn is_only_linked(&self, named: &Path) -> bool {
        let named = std::fs::symlink_metadata(named);
        let own = self.file.metadata();
        !named.is_ok_and(|named| own.is_ok_and(|own| same_file(&named, &own)))
    }

    #[cfg(not(unix))]
    pub(super) fn is_only_linked(&self, named: &Path) -> bool {
        let lower = |path: &Path| path.to_string_lossy().to_lowercase();
        let itself = named
            .parent()
            .zip(named.file_name())
            .map(|(folder, name)| super::place::real_place(folder).join(name));
        itself.is_none_or(|itself| lower(&itself) != lower(&self.path))
    }

    /// When it came to be as it is here: its last change, or its arrival at this place, whichever
    /// is later (a copy can keep the old file's time). New rights alone make no file new.
    pub(super) fn made_at(&self) -> SystemTime {
        let arrived = self.file.metadata().and_then(|metadata| metadata.created());
        arrived.map_or(self.modified, |arrived| arrived.max(self.modified))
    }

    /// Width and height, when it is a picture.
    pub(super) fn picture_size(&mut self) -> Option<(u32, u32)> {
        self.file.seek(SeekFrom::Start(0)).ok()?;
        image::ImageReader::new(io::BufReader::new(&self.file))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()
    }

    /// The first `most` bytes.
    pub(super) fn head(&mut self, most: u64) -> io::Result<Vec<u8>> {
        self.file.seek(SeekFrom::Start(0))?;
        let mut head = Vec::new();
        (&self.file).take(most).read_to_end(&mut head)?;
        Ok(head)
    }

    fn is_unchanged(&self) -> bool {
        self.file.metadata().is_ok_and(|metadata| {
            metadata.len() == self.bytes && metadata.modified().ok() == Some(self.modified)
        })
    }
}

#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.len() == b.len()
        && a.modified().ok() == b.modified().ok()
        && a.created().ok() == b.created().ok()
}

/// Removes the part file when the copy ends early.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Copies `source` into `folder` as `name`, or as `name (1)` and on when that is taken. A copy
/// that needs space of its own is made only when `has_room` says so.
pub(super) fn place(
    source: &mut Opened,
    folder: &Path,
    name: &str,
    has_room: impl Fn(u64) -> bool,
) -> Result<PathBuf, Trouble> {
    super::place::make_folder(folder).map_err(Trouble::Folder)?;
    let part = Part(part_path(folder));
    let copy = match share_space(&source.file, &part.0) {
        Some(copy) => copy,
        None => {
            let _ = std::fs::remove_file(&part.0);
            if !has_room(source.bytes) {
                return Err(Trouble::NoRoom {
                    bytes: source.bytes,
                });
            }
            copy_and_compare(source, &part.0)?
        }
    };
    let whole = copy
        .metadata()
        .is_ok_and(|metadata| metadata.len() == source.bytes);
    if !whole || !source.is_unchanged() {
        return Err(Trouble::Gone);
    }
    // The date a file manager sorts by.
    let _ = copy.set_modified(source.modified);
    copy.sync_all().map_err(Trouble::Folder)?;
    drop(copy);
    give_name(&part.0, folder, name).map_err(Trouble::Folder)
}

/// Writes bytes Ghostex has at hand (a Live page's file) as a file of the folder.
pub(super) fn write(
    bytes: &[u8],
    folder: &Path,
    name: &str,
    has_room: impl Fn(u64) -> bool,
) -> Result<PathBuf, Trouble> {
    if !has_room(bytes.len() as u64) {
        return Err(Trouble::NoRoom {
            bytes: bytes.len() as u64,
        });
    }
    super::place::make_folder(folder).map_err(Trouble::Folder)?;
    let part = Part(part_path(folder));
    let written = new_file(&part.0).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    written
        .and_then(|()| give_name(&part.0, folder, name))
        .map_err(Trouble::Folder)
}

/// Copies `from` to the free name `to`, compared, for the Trash of another disk.
pub(crate) fn copy_as(from: &Path, to: &Path) -> io::Result<()> {
    let gone = || io::Error::from(io::ErrorKind::NotFound);
    let mut file = Opened::of(from).ok_or_else(gone)?;
    let (folder, name) = to.parent().zip(to.file_name()).ok_or_else(gone)?;
    match place(&mut file, folder, &name.to_string_lossy(), |_| true) {
        Ok(_) => Ok(()),
        Err(Trouble::Folder(error)) => Err(error),
        Err(_) => Err(gone()),
    }
}

fn part_path(folder: &Path) -> PathBuf {
    folder.join(format!(".{}{PART_ENDING}", uuid::Uuid::new_v4().simple()))
}

fn new_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

fn copy_and_compare(source: &mut Opened, part: &Path) -> Result<File, Trouble> {
    let mut copy = new_file(part).map_err(Trouble::Folder)?;
    source
        .file
        .seek(SeekFrom::Start(0))
        .map_err(|_| Trouble::Gone)?;
    let mut read = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let count = match source.file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(Trouble::Gone),
        };
        read.update(&buffer[..count]);
        copy.write_all(&buffer[..count]).map_err(Trouble::Folder)?;
    }
    copy.sync_all().map_err(Trouble::Folder)?;
    copy.seek(SeekFrom::Start(0)).map_err(Trouble::Folder)?;
    let mut written = Sha256::new();
    loop {
        match copy.read(&mut buffer).map_err(Trouble::Folder)? {
            0 => break,
            count => written.update(&buffer[..count]),
        }
    }
    if read.finalize() != written.finalize() {
        return Err(Trouble::Folder(io::Error::other(
            "the copy is not what was written",
        )));
    }
    Ok(copy)
}

/// A copy at `part` that shares its space with `source`; `None` where the file system can't.
#[cfg(target_os = "linux")]
fn share_space(source: &File, part: &Path) -> Option<File> {
    let copy = new_file(part).ok()?;
    rustix::fs::ioctl_ficlone(&copy, source).ok()?;
    Some(copy)
}

#[cfg(target_os = "macos")]
fn share_space(source: &File, part: &Path) -> Option<File> {
    use std::os::fd::AsRawFd as _;
    use std::os::unix::ffi::OsStrExt as _;
    let target = std::ffi::CString::new(part.as_os_str().as_bytes()).ok()?;
    // SAFETY: an open file and a path that ends in NUL, both alive for the call.
    let done =
        unsafe { libc::fclonefileat(source.as_raw_fd(), libc::AT_FDCWD, target.as_ptr(), 0) };
    if done != 0 {
        return None;
    }
    OpenOptions::new().read(true).write(true).open(part).ok()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn share_space(_source: &File, _part: &Path) -> Option<File> {
    None
}

/// Gives the finished `part` its name without ever replacing a file: a second name is made only
/// where none is, then the first one goes. File systems without second names (exFAT) take the
/// name with an empty file first.
pub(super) fn give_name(part: &Path, folder: &Path, name: &str) -> io::Result<PathBuf> {
    for number in 0..10_000 {
        let path = folder.join(numbered_name(name, number));
        match std::fs::hard_link(part, &path) {
            Ok(()) => {
                std::fs::remove_file(part)?;
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(_) => {
                let path = take_free_name(folder, name)?;
                if let Err(error) = std::fs::rename(part, &path) {
                    let _ = std::fs::remove_file(&path);
                    return Err(error);
                }
                return Ok(path);
            }
        }
    }
    Err(io::Error::other("too many files of this name"))
}

/// Free bytes of the disk `folder` is on, or of the nearest folder above it that exists.
pub(super) fn free_bytes(folder: &Path) -> Option<u64> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("GHOSTEX_LIBRARY_TEST_FREE_DISK_FILE") {
        return std::fs::read_to_string(path).ok()?.trim().parse().ok();
    }
    let folder = folder.ancestors().find(|folder| folder.is_dir())?;
    crate::platform::disk_space::available_bytes(folder)
}
