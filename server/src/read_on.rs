//! Reads a file that only grows from where the last look ended.
//!
//! CDXC:ServerDaemon 2026-12-27 WHY:
//! Antigravity keeps one log per conversation and adds a line for each step; a long one is 58 MB. The chat's mirror and the search for the newest prompt each read and parsed all of it again after every new step, which was about 430 MB a minute for one such chat at work (measured on a real server, 2026-12-27). Anything but added lines (another file, a shorter one, other bytes before the place) starts over from the beginning.

use std::{
    fs::{File, Metadata},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

/// Bytes before the place that must still be the same.
const SEAM_BYTES: usize = 256;

/// The place in one file up to which its lines were read.
#[derive(Default)]
pub(crate) struct ReadOn {
    path: PathBuf,
    file: Option<(u64, u64)>,
    read_to: u64,
    /// The bytes just before `read_to`.
    seam: Vec<u8>,
}

/// Whole lines, each with its line end.
pub(crate) struct Lines {
    pub(crate) bytes: Vec<u8>,
    /// They are all the file has; otherwise the ones added since the last look.
    pub(crate) from_start: bool,
}

impl ReadOn {
    /// BLOCKING. The lines of the file at `path` that the last call did not give. A last line
    /// without its line end is the next look's.
    pub(crate) fn lines(&mut self, path: &Path) -> io::Result<Lines> {
        let mut file = File::open(path)?;
        let metadata = file.metadata()?;
        let identity = identity(&metadata);
        let goes_on = self.read_to > 0
            && self.path == path
            && self.file == identity
            && metadata.len() >= self.read_to;
        let mut bytes = Vec::new();
        if goes_on {
            file.seek(SeekFrom::Start(self.read_to - self.seam.len() as u64))?;
            file.read_to_end(&mut bytes)?;
        }
        let from_start = !goes_on || !bytes.starts_with(&self.seam);
        if from_start {
            *self = Self {
                path: path.to_path_buf(),
                file: identity,
                ..Self::default()
            };
            bytes.clear();
            file.seek(SeekFrom::Start(0))?;
            file.read_to_end(&mut bytes)?;
        }
        let known = self.seam.len();
        let end = bytes[known..]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(known, |end| known + end + 1);
        self.read_to += (end - known) as u64;
        self.seam = bytes[end.saturating_sub(SEAM_BYTES)..end].to_vec();
        bytes.truncate(end);
        bytes.drain(..known);
        Ok(Lines { bytes, from_start })
    }
}

/// The file itself, so one put in its place is read afresh.
#[cfg(unix)]
fn identity(metadata: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn identity(_metadata: &Metadata) -> Option<(u64, u64)> {
    None
}
