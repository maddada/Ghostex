//! Shared building blocks for incremental JSONL transcript scanners:
//! - `TranscriptSeam`: head + tail byte verification at `consumed_to` so appends and same-size
//!   mtime/ctime bumps reuse cached state while in-place rewrites, truncations, and swaps reset.
//! - `read_bounded_jsonl_line`: chunked `BufRead` line scanner that skips complete oversized lines
//!   cleanly without allocating past `max_bytes` or retrying them forever, and leaves unterminated
//!   trailing lines for the next append.
//! - `PathSlots`: per-path LRU mutex slots so concurrent readers of one transcript serialize
//!   without holding a global cache lock across file I/O.
//!
//! CDXC:ServerDaemon 2026-12-28 WHY:
//! Transcript readers across session details, fleet status, task replay, and usage history each
//! rolled their own cache caps (16-32 entries with `.clear()` or tiny LRU), 8 KB `BufReader::new`,
//! unbounded `read_until`, or strict `size <` checks. With 50+ open sessions and 150-500 MB Claude
//! transcripts, eviction thrashing and oversized-line retry storms drove 100-182 MB/s and 36k
//! `read()` syscalls/s on Tokio workers (W130, Refs #2587, #2864).

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::session_chat::read_exact_at;

/// Bytes compared at the start of the file to detect full-file in-place rewrites.
pub(crate) const TRANSCRIPT_HEAD_SEAM_BYTES: u64 = 64;
/// Bytes compared immediately before `consumed_to` to detect tail rewrites or truncation+rewrite.
pub(crate) const TRANSCRIPT_TAIL_SEAM_BYTES: u64 = 256;

/// Upper/lower bounds for adaptive `BufReader` capacity when scanning new transcript bytes.
const MIN_BUF_READER_BYTES: usize = 4 * 1024;
const MAX_BUF_READER_BYTES: usize = 256 * 1024;

/// Picks a `BufReader` capacity sized to the bytes about to be read: small for 1-turn appends,
/// 256 KiB for cold/large scans so `read()` syscall count drops ~32x vs Rust's 8 KiB default.
pub(crate) fn adaptive_buf_reader_capacity(remaining: u64) -> usize {
    remaining.clamp(MIN_BUF_READER_BYTES as u64, MAX_BUF_READER_BYTES as u64) as usize
}

/// The file's own number in a `TranscriptFileVersion::identity`, without the disk's: Linux numbers
/// a btrfs disk anew at each start of the computer. For what is kept on disk between two starts.
pub(crate) fn file_number(identity: &str) -> &str {
    identity.rsplit(':').next().unwrap_or(identity)
}

/// Removes the files in `folder` that nobody wrote for `unused_for`.
pub(crate) fn forget_unused_files(folder: &Path, unused_for: std::time::Duration) {
    let Ok(files) = std::fs::read_dir(folder) else {
        return;
    };
    for file in files.flatten() {
        let unused = file
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > unused_for);
        if unused {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// Captured edge bytes of a transcript prefix `0..consumed_to`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TranscriptSeam {
    head: Vec<u8>,
    tail: Vec<u8>,
}

impl TranscriptSeam {
    /// Captures the head (`0..min(consumed_to, 64)`) and tail
    /// (`consumed_to.saturating_sub(256)..consumed_to`) bytes via `read_exact_at`. On Unix this
    /// uses `pread` and leaves `file`'s cursor unchanged; on Windows `seek_read` advances the file
    /// cursor, so callers must seek explicitly before subsequent sequential reads.
    pub(crate) fn capture(file: &File, consumed_to: u64) -> io::Result<Self> {
        if consumed_to == 0 {
            return Ok(Self::default());
        }
        let tail_start = consumed_to.saturating_sub(TRANSCRIPT_TAIL_SEAM_BYTES);
        let tail_len = (consumed_to - tail_start) as usize;
        let mut tail = vec![0u8; tail_len];
        read_exact_at(file, &mut tail, tail_start)?;

        let head_len = consumed_to.min(TRANSCRIPT_HEAD_SEAM_BYTES) as usize;
        let head = if tail_start == 0 {
            tail[..head_len].to_vec()
        } else {
            let mut head = vec![0u8; head_len];
            read_exact_at(file, &mut head, 0)?;
            head
        };
        Ok(Self { head, tail })
    }

    /// The seam without its text, to compare it after a restart.
    pub(crate) fn digest(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update((self.head.len() as u64).to_le_bytes());
        hasher.update(&self.head);
        hasher.update(&self.tail);
        hex::encode(hasher.finalize())
    }

    /// Returns `true` iff `file` still matches this seam at `consumed_to`.
    pub(crate) fn matches(&self, file: &File, consumed_to: u64) -> bool {
        if consumed_to == 0 {
            return self.head.is_empty() && self.tail.is_empty();
        }
        let tail_start = consumed_to.saturating_sub(TRANSCRIPT_TAIL_SEAM_BYTES);
        let tail_len = (consumed_to - tail_start) as usize;
        let head_len = consumed_to.min(TRANSCRIPT_HEAD_SEAM_BYTES) as usize;
        if self.tail.len() != tail_len || self.head.len() != head_len {
            return false;
        }
        let mut tail = vec![0u8; tail_len];
        if read_exact_at(file, &mut tail, tail_start).is_err() || tail != self.tail {
            return false;
        }
        if tail_start == 0 {
            return tail[..head_len] == self.head[..];
        }
        let mut head = vec![0u8; head_len];
        read_exact_at(file, &mut head, 0).is_ok() && head == self.head
    }
}

/// Outcome of reading one complete `\n`-terminated JSONL line with a byte cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoundedLine {
    /// Reached EOF (or reader limit) without seeing `\n`. The caller must NOT advance its cursor
    /// so a partial write (including mid-UTF-8 codepoint) is retried cleanly once `\n` arrives.
    Eof,
    /// Read a complete `\n`-terminated line of length `bytes_read` (`<= max_bytes`) into `buf`.
    Line { bytes_read: u64 },
    /// Skipped a complete `\n`-terminated line whose length exceeded `max_bytes`; `buf` is empty
    /// and the reader sits immediately after `\n`.
    Oversized { bytes_read: u64 },
}

/// Reads the next complete `\n`-terminated line from `reader` into `buf` without ever allocating
/// more than `max_bytes`.
pub(crate) fn read_bounded_jsonl_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<BoundedLine> {
    buf.clear();
    let mut total = 0u64;
    let mut oversized = false;
    loop {
        let chunk = match reader.fill_buf() {
            Ok(chunk) => chunk,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if chunk.is_empty() {
            buf.clear();
            return Ok(BoundedLine::Eof);
        }
        let newline = chunk.iter().position(|&byte| byte == b'\n');
        let take = newline.map_or(chunk.len(), |pos| pos + 1);
        total += take as u64;
        if !oversized {
            if buf.len().saturating_add(take) > max_bytes {
                oversized = true;
                buf.clear();
                // Release huge transient allocation if a previous normal line grew `buf`.
                if buf.capacity() > 64 * 1024 {
                    buf.shrink_to(64 * 1024);
                }
            } else {
                buf.extend_from_slice(&chunk[..take]);
            }
        }
        reader.consume(take);
        if newline.is_some() {
            return Ok(if oversized {
                BoundedLine::Oversized { bytes_read: total }
            } else {
                BoundedLine::Line { bytes_read: total }
            });
        }
    }
}

/// Per-path LRU table of mutex-guarded slots so readers serialize per transcript without holding
/// the table lock across disk I/O, and active slots are never evicted while in use.
pub(crate) struct PathSlots<T> {
    capacity: usize,
    clock: u64,
    entries: HashMap<PathBuf, (Arc<Mutex<T>>, u64)>,
}

impl<T: Default> PathSlots<T> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            clock: 0,
            entries: HashMap::new(),
        }
    }

    pub(crate) fn slot(&mut self, path: &Path) -> Arc<Mutex<T>> {
        self.clock += 1;
        let now = self.clock;
        if let Some((slot, used)) = self.entries.get_mut(path) {
            *used = now;
            return Arc::clone(slot);
        }
        while self.entries.len() >= self.capacity {
            let Some(oldest) = self
                .entries
                .iter()
                .filter(|(_, (slot, _))| Arc::strong_count(slot) == 1)
                .min_by_key(|(_, (_, used))| *used)
                .map(|(path, _)| path.clone())
            else {
                break;
            };
            self.entries.remove(&oldest);
        }
        let slot = Arc::new(Mutex::new(T::default()));
        self.entries
            .insert(path.to_path_buf(), (Arc::clone(&slot), now));
        slot
    }
}

/// Compares what is kept on disk with the copy of the same format number in testdata/kept.
///
/// CDXC:ServerDaemon 2026-12-30 WHY:
/// A kept file is used after an update too, so its format number is all that tells an old one apart. When this fails, raise the number in the code: the next run then writes a new copy to commit, and the old one can go. Never change a copy whose number stays the same.
#[cfg(test)]
pub(crate) fn assert_kept_format(name: &str, format: u32, kept: &serde_json::Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../testdata/kept")
        .join(format!("{name}.{format}.json"));
    let Ok(expected) = std::fs::read(&path) else {
        let text = serde_json::to_string_pretty(kept).unwrap() + "\n";
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        panic!(
            "{} is new: read it, run the test again and commit it",
            path.display()
        );
    };
    let expected: serde_json::Value = serde_json::from_slice(&expected).unwrap();
    assert!(
        &expected == kept,
        "what {name} keeps has changed, so files kept before would be read wrongly: raise its format number (now {format}).\nIt was {expected:#}\nand is {kept:#}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor, Seek, SeekFrom, Write};

    #[test]
    fn transcript_seam_detects_head_tail_rewrites_and_shrinks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("seam.jsonl");
        let mut content = vec![b'a'; 1024];
        content[0..4].copy_from_slice(b"HEAD");
        content[1020..1024].copy_from_slice(b"TAIL");
        std::fs::write(&path, &content).expect("write");

        let file = File::open(&path).expect("open");
        let seam = TranscriptSeam::capture(&file, 1024).expect("capture");
        assert!(seam.matches(&file, 1024));

        // Appending more bytes keeps the seam at 1024 valid.
        let mut appended = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("append");
        appended.write_all(b"MORE_DATA\n").expect("write append");
        appended.flush().expect("flush");
        let file = File::open(&path).expect("reopen");
        assert!(seam.matches(&file, 1024));

        // Same-size in-place rewrite at byte 0 (head) invalidates the seam.
        let mut head_changed = content.clone();
        head_changed[0] = b'Z';
        std::fs::write(&path, &head_changed).expect("rewrite head");
        let file = File::open(&path).expect("reopen head");
        assert!(!seam.matches(&file, 1024));

        // Same-size in-place rewrite near consumed_to (tail) invalidates the seam.
        let mut tail_changed = content.clone();
        tail_changed[1023] = b'Z';
        std::fs::write(&path, &tail_changed).expect("rewrite tail");
        let file = File::open(&path).expect("reopen tail");
        assert!(!seam.matches(&file, 1024));

        // Shrinking below consumed_to invalidates the seam.
        std::fs::write(&path, &content[..512]).expect("shrink");
        let file = File::open(&path).expect("reopen shrink");
        assert!(!seam.matches(&file, 1024));

        // Short files (<= 64 bytes and 65..256 bytes) capture and match cleanly.
        for short_len in [0usize, 12, 64, 150, 256] {
            let short = vec![b'x'; short_len];
            std::fs::write(&path, &short).expect("write short");
            let file = File::open(&path).expect("open short");
            let s = TranscriptSeam::capture(&file, short_len as u64).expect("capture short");
            assert!(s.matches(&file, short_len as u64));
            if short_len > 0 {
                let mut mutated = short.clone();
                mutated[0] = b'y';
                std::fs::write(&path, &mutated).expect("mutate short");
                let file = File::open(&path).expect("reopen mutated short");
                assert!(!s.matches(&file, short_len as u64));
            }
        }
    }

    #[test]
    fn bounded_jsonl_line_handles_partial_utf8_and_oversized_lines() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("stream.jsonl");
        let emoji_line = "{\"msg\":\"hello 🚀 日本語\"}\n";
        // Split right inside the 4-byte UTF-8 rocket emoji.
        let split_at = emoji_line.find('🚀').expect("emoji") + 2;
        std::fs::write(&path, &emoji_line.as_bytes()[..split_at]).expect("write partial");

        let mut file = File::open(&path).expect("open");
        let mut reader = BufReader::with_capacity(8, &mut file);
        let mut buf = Vec::new();
        assert_eq!(
            read_bounded_jsonl_line(&mut reader, &mut buf, 1024).expect("read partial"),
            BoundedLine::Eof
        );
        assert!(buf.is_empty());

        // Complete the UTF-8 line and append an oversized line + a valid trailing line.
        let mut out = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open append");
        out.write_all(&emoji_line.as_bytes()[split_at..])
            .expect("finish utf8");
        let huge = format!("{{\"blob\":\"{}\"}}\n", "A".repeat(400));
        out.write_all(huge.as_bytes()).expect("write huge");
        let after = "{\"ok\":true}\n";
        out.write_all(after.as_bytes()).expect("write after");
        out.flush().expect("flush");

        file.seek(SeekFrom::Start(0)).expect("seek 0");
        let mut reader = BufReader::with_capacity(16, file);
        assert_eq!(
            read_bounded_jsonl_line(&mut reader, &mut buf, 128).expect("line 1"),
            BoundedLine::Line {
                bytes_read: emoji_line.len() as u64
            }
        );
        assert_eq!(std::str::from_utf8(&buf).expect("valid utf8"), emoji_line);

        assert_eq!(
            read_bounded_jsonl_line(&mut reader, &mut buf, 128).expect("line 2 oversized"),
            BoundedLine::Oversized {
                bytes_read: huge.len() as u64
            }
        );
        assert!(buf.is_empty());

        assert_eq!(
            read_bounded_jsonl_line(&mut reader, &mut buf, 128).expect("line 3"),
            BoundedLine::Line {
                bytes_read: after.len() as u64
            }
        );
        assert_eq!(buf.as_slice(), after.as_bytes());

        // Unterminated oversized line returns Eof without advancing.
        let unterminated = vec![b'X'; 300];
        let mut cursor = BufReader::with_capacity(16, Cursor::new(unterminated));
        assert_eq!(
            read_bounded_jsonl_line(&mut cursor, &mut buf, 64).expect("unterminated huge"),
            BoundedLine::Eof
        );
    }
}
