//! The packed app: one .tar.xz made of two xz streams, the programs first and everything else after them.
use std::{
    error::Error,
    fmt,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

/// The packed app's name in the installer's Resources folder.
pub const ARCHIVE_NAME: &str = "Ghostex.tar.xz";

/// Where the installer's own packed app is, from the program inside `Contents/MacOS`.
pub fn bundled_archive() -> io::Result<PathBuf> {
    let program = std::env::current_exe()?;
    let contents = program
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| io::Error::other("the installer is not inside an app"))?;
    Ok(contents.join("Resources").join(ARCHIVE_NAME))
}

/// Shared between the thread that unpacks and the window.
#[derive(Default)]
pub struct Progress {
    unpacked: AtomicU64,
    cancelled: AtomicBool,
}

impl Progress {
    pub fn unpacked(&self) -> u64 {
        self.unpacked.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

#[derive(Debug)]
pub enum UnpackError {
    Cancelled,
    /// The packed app itself can't be read.
    Damaged(String),
    NoSpace(String),
    /// Writing the files failed.
    Write(String),
}

impl fmt::Display for UnpackError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => formatter.write_str("cancelled"),
            Self::Damaged(reason) => write!(formatter, "reading the packed app: {reason}"),
            Self::NoSpace(reason) => write!(formatter, "the disk is full: {reason}"),
            Self::Write(reason) => write!(formatter, "writing the app: {reason}"),
        }
    }
}

/// Unpacks `archive` into the existing folder `into`.
pub fn unpack(archive: &Path, into: &Path, progress: &Progress) -> Result<(), UnpackError> {
    let file = File::open(archive).map_err(|error| UnpackError::Damaged(error.to_string()))?;
    let mut read_failed = false;
    let result = unpack_stream(file, into, progress, &mut read_failed);
    match result {
        Ok(()) => Ok(()),
        Err(_) if progress.is_cancelled() => Err(UnpackError::Cancelled),
        Err(error) if read_failed => Err(UnpackError::Damaged(whole_reason(&error))),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
            ) =>
        {
            Err(UnpackError::NoSpace(whole_reason(&error)))
        }
        Err(error) => Err(UnpackError::Write(whole_reason(&error))),
    }
}

fn unpack_stream(
    file: File,
    into: &Path,
    progress: &Progress,
    read_failed: &mut bool,
) -> io::Result<()> {
    let reader = Watched {
        inner: liblzma::read::XzDecoder::new_multi_decoder(file),
        progress,
        failed: read_failed,
    };
    let mut archive = tar::Archive::new(reader);
    archive.set_preserve_permissions(true);
    archive.set_preserve_mtime(true);
    archive.set_overwrite(false);
    archive.unpack(into)?;
    // tar stops at its end mark; xz compares its checksum only when the stream is read to the end.
    io::copy(&mut archive.into_inner(), &mut io::sink())?;
    Ok(())
}

/// Counts what was unpacked, stops when cancelled, and remembers that reading (not writing) failed.
struct Watched<'a, R> {
    inner: R,
    progress: &'a Progress,
    failed: &'a mut bool,
}

impl<R: Read> Read for Watched<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.progress.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        match self.inner.read(buffer) {
            Ok(count) => {
                self.progress
                    .unpacked
                    .fetch_add(count as u64, Ordering::Relaxed);
                Ok(count)
            }
            Err(error) => {
                *self.failed = true;
                Err(error)
            }
        }
    }
}

/// tar names the file in the outer error and the cause in the one inside it.
fn whole_reason(error: &io::Error) -> String {
    let mut reason = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !reason.ends_with(&cause_text) {
            reason.push_str(": ");
            reason.push_str(&cause_text);
        }
        source = cause.source();
    }
    reason
}
