//! What the usage chart read from the transcripts, kept on disk between two starts of gxserver.
//!
//! CDXC:AgentProviders 2026-12-30 WHY:
//! The chart kept what it had read in memory only, so every start read each transcript of the last 30 days from its first byte: 58 GB in 2,500 files on the user's computer, 280 to 480 MB/s for two and a half minutes. Now a start reads only what was added since.
//!
//! CDXC:AgentProviders 2026-12-30 DECISION:
//! The file holds sizes, times, token numbers and the ids that keep a repeated record from counting twice. No chat text and no names of accounts or projects: a Claude Swap profile's folder is called after the account's email address, so a transcript's path is kept as a digest, and so are the bytes compared before reading on. A file that is missing, broken or from another version only means that everything is read again.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

use chrono::{DateTime, Local, NaiveDate};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    history::CachedFile,
    history_parser::{Entry, KeptParser, Parser, Parts},
    model::Provider,
};

pub(super) type Files = BTreeMap<(Provider, PathBuf), CachedFile>;
/// Files as they were kept, by [`name`], until a scan finds them again.
pub(super) type Waiting = BTreeMap<(Provider, String), CachedFile>;

/// Raise it when `Parser` counts Claude's or Codex's records differently or this format changes:
/// numbers counted the old way are then read again.
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Kept<S> {
    version: u32,
    /// When the first day of the calendar it was kept for began; older records are not in it. A
    /// moment and not a date: the same date begins later in another time zone.
    first: i64,
    files: Vec<KeptFile<S>>,
}

#[derive(Serialize, Deserialize)]
struct KeptFile<S> {
    provider: S,
    path: String,
    size: u64,
    /// Seconds and nanoseconds since 1970.
    modified: (u64, u32),
    file: S,
    offset: u64,
    seam: String,
    partial: bool,
    parser: KeptParser<S>,
    /// Id, time in Unix seconds, tokens, whether a subagent wrote it.
    entries: Vec<(S, i64, u64, bool)>,
}

/// Where a kept file's reading goes on, until it is compared with the file itself.
pub(super) struct Resume {
    file: String,
    seam: String,
}

impl Resume {
    /// Whether the file `identity` names, with `seam` as its bytes before the reading place, is
    /// the one that was read.
    pub(super) fn is(&self, identity: &str, seam: &str) -> bool {
        self.file == file_number(identity) && self.seam == seam
    }
}

/// The file's own number, without the disk's: Linux numbers a btrfs disk anew at each start.
fn file_number(identity: &str) -> &str {
    identity.rsplit(':').next().unwrap_or(identity)
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// What a transcript is kept under.
pub(super) fn name(path: &Path) -> String {
    digest(path.as_os_str().as_encoded_bytes())
}

/// When `day` begins here. Its first hours can be missing where the clocks go forward.
fn beginning(day: NaiveDate) -> Option<i64> {
    (0..24).find_map(|hour| {
        let time = day.and_hms_opt(hour, 0, 0)?.and_local_timezone(Local);
        Some(time.earliest()?.timestamp())
    })
}

pub(super) fn path(paths: &crate::paths::GxserverPaths) -> PathBuf {
    paths.app_cache_dir.join("usage-history").join("read.json")
}

/// What was read before for a calendar that starts on `first`; nothing when the file can't be used.
pub(super) fn load(path: &Path, first: NaiveDate) -> Waiting {
    read(path)
        .filter(|kept: &Kept<String>| {
            kept.version == VERSION && Some(kept.first) <= beginning(first)
        })
        .and_then(|kept| kept.files.into_iter().map(restore).collect())
        .unwrap_or_default()
}

/// The first line is the digest of the rest.
fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    let (sum, body) = (&bytes[..end], &bytes[end + 1..]);
    if sum != digest(body).as_bytes() {
        return None;
    }
    serde_json::from_slice(body).ok()
}

pub(super) fn with_sum(body: &[u8]) -> Vec<u8> {
    let mut bytes = digest(body).into_bytes();
    bytes.push(b'\n');
    bytes.extend_from_slice(body);
    bytes
}

fn restore(kept: KeptFile<String>) -> Option<((Provider, String), CachedFile)> {
    let provider = [Provider::Claude, Provider::Codex]
        .into_iter()
        .find(|provider| provider.id() == kept.provider)?;
    let mut entries = HashMap::with_capacity(kept.entries.len());
    for (key, at, tokens, sidechain) in kept.entries {
        let entry = Entry {
            key: key.clone(),
            // From the time, so a computer taken to another time zone counts its days there.
            day: DateTime::from_timestamp(at, 0)?
                .with_timezone(&Local)
                .date_naive(),
            tokens,
            sidechain,
            at,
            model: String::new(),
            session: String::new(),
            parts: Parts::default(),
            own_cost: None,
        };
        entries.insert(key, entry);
    }
    let (seconds, nanos) = kept.modified;
    let cached = CachedFile {
        modified: UNIX_EPOCH.checked_add(Duration::new(seconds, nanos)),
        size: kept.size,
        offset: kept.offset,
        parser: Parser::from_kept(kept.parser),
        entries,
        partial: kept.partial,
        resume: Some(Resume {
            file: kept.file,
            seam: kept.seam,
        }),
        ..CachedFile::default()
    };
    Some(((provider, kept.path), cached))
}

/// Keeps `files` for a calendar that starts on `first`, readable by this user only.
pub(super) fn save(path: &Path, first: NaiveDate, files: &Files) -> io::Result<()> {
    let kept = Kept {
        version: VERSION,
        first: beginning(first).ok_or(io::ErrorKind::InvalidInput)?,
        files: files
            .iter()
            .filter_map(|((provider, path), cached)| keep(*provider, path, cached))
            .collect(),
    };
    let body = serde_json::to_vec(&kept)?;
    let bytes = with_sum(&body);
    drop(body);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    super::hub::launch::write_private(path, &bytes)
}

/// `None` for a file that has to be read again: one that isn't read to its end yet, or an old Codex
/// log without an id, whose records are told apart by their file's path.
fn keep<'a>(
    provider: Provider,
    path: &'a Path,
    cached: &'a CachedFile,
) -> Option<KeptFile<&'a str>> {
    let modified = cached.modified?.duration_since(UNIX_EPOCH).ok()?;
    let own_path = path.to_string_lossy();
    if cached
        .entries
        .keys()
        .any(|key| key.starts_with(own_path.as_ref()))
    {
        return None;
    }
    let (file, seam) = match &cached.resume {
        Some(resume) => (resume.file.as_str(), resume.seam.clone()),
        None => (file_number(&cached.identity), cached.seam.digest()),
    };
    Some(KeptFile {
        provider: provider.id(),
        path: name(path),
        size: cached.size,
        modified: (modified.as_secs(), modified.subsec_nanos()),
        file,
        offset: cached.offset,
        seam,
        partial: cached.partial,
        parser: cached.parser.kept(),
        entries: cached
            .entries
            .values()
            .map(|entry| (entry.key.as_str(), entry.at, entry.tokens, entry.sidechain))
            .collect(),
    })
}
