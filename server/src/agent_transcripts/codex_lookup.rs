use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::resume_lookup::{codex_homes, codex_transcript_paths};

const FOUND_TTL: Duration = Duration::from_secs(10);
const MISSING_TTL: Duration = Duration::from_secs(2);
const MAX_LOOKUPS: usize = 256;
const MAX_CANDIDATES: usize = 32;

struct Lookup {
    homes: Vec<PathBuf>,
    scoped: bool,
    session_id: String,
    result: Arc<Mutex<Option<LookupResult>>>,
}

struct LookupResult {
    fetched_at: Instant,
    candidates: Vec<PathBuf>,
}

/// CDXC:SessionChat 2026-09-13 WHY:
/// HTTP reads and the question watcher repeatedly searched every Codex history directory for the same identity.
/// Cache only the fallback lookup, with configured homes in the key, file validation on hits, and short negative expiry for newly created rollouts.
pub(super) fn find(session_id: &str) -> Option<PathBuf> {
    lookup(session_id, codex_homes(), false)
}

/// Moving a rollout into or out of Archive keeps its Codex home. In particular,
/// two xswap profiles can share sessions/ but have different archived_sessions/.
/// Keep the lexical home of the saved path, including when it was a .zst mirror.
pub(crate) fn from_saved_path(session_id: &str, path: &Path) -> Option<PathBuf> {
    let source = crate::codex_rollout_archive::source_rollout_path(path);
    if let Some(file) = crate::codex_rollout_archive::readable_rollout(&source)
        .filter(|file| matches_session(file, session_id))
    {
        return Some(file);
    }
    let root = source.ancestors().skip(1).find(|root| {
        matches!(
            root.file_name().and_then(|name| name.to_str()),
            Some("sessions" | "archived_sessions")
        )
    })?;
    lookup(session_id, vec![root.parent()?.to_owned()], true)
}

fn filename_id(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let stem = name
        .strip_suffix(".jsonl.zst")
        .or_else(|| name.strip_suffix(".jsonl"))?;
    crate::session_chat_successor::codex_rollout_session_id(stem)
}

pub(crate) fn saved_identity(path: &Path) -> Option<String> {
    let id = filename_id(path)?;
    from_saved_path(&id, path)?;
    Some(id)
}

// A pathless chat has no authority to search another profile's archive. The workers' history is
// Ghostex's own.
pub(crate) fn in_current_home(session_id: &str) -> Option<PathBuf> {
    let home = ghostex_paths::agent_homes::codex_home(&crate::resume_lookup::home_dir(), true);
    let mut homes = vec![home];
    homes.extend(crate::resume_lookup::codex_worker_history());
    lookup(session_id, homes, true)
}

/// In this one Codex home, its Archive included.
pub(crate) fn in_home(session_id: &str, codex_home: &Path) -> Option<PathBuf> {
    lookup(session_id, vec![codex_home.to_owned()], true)
}

/// A long base_instructions can extend past the successor scan's 128 KiB head.
/// Deserialize only the identity fields, skipping instructions. Cache successful
/// checks by file version so a replaced file at the same path is verified again.
fn matches_session(path: &Path, session_id: &str) -> bool {
    use crate::session_chat::{read_transcript_file_version, TranscriptFileVersion};
    use std::io::{BufReader, Read};

    #[derive(serde::Deserialize)]
    struct Header {
        r#type: String,
        payload: Identity,
    }
    #[derive(serde::Deserialize)]
    struct Identity {
        session_id: Option<String>,
        id: Option<String>,
    }
    static VERIFIED: Mutex<VecDeque<(TranscriptFileVersion, String)>> = Mutex::new(VecDeque::new());
    if filename_id(path).as_deref() != Some(session_id) {
        return false;
    }
    let Ok(version) = read_transcript_file_version(path) else {
        return false;
    };
    if VERIFIED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .any(|(stamp, id)| stamp == &version && id == session_id)
    {
        return true;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut records =
        serde_json::Deserializer::from_reader(BufReader::new(file.take(16 * 1024 * 1024)))
            .into_iter::<Header>();
    let Some(Ok(header)) = records.next() else {
        return false;
    };
    if header.r#type != "session_meta"
        || header.payload.session_id.or(header.payload.id).as_deref() != Some(session_id)
    {
        return false;
    }
    let mut cache = VERIFIED.lock().unwrap_or_else(|p| p.into_inner());
    if cache.len() >= MAX_LOOKUPS {
        cache.pop_front();
    }
    cache.push_back((version, session_id.to_owned()));
    true
}

fn lookup(session_id: &str, homes: Vec<PathBuf>, scoped: bool) -> Option<PathBuf> {
    static CACHE: OnceLock<Mutex<VecDeque<Lookup>>> = OnceLock::new();
    let flight = {
        let mut cache = CACHE
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(index) = cache.iter().position(|entry| {
            entry.session_id == session_id && entry.homes == homes && entry.scoped == scoped
        }) {
            let entry = cache.remove(index).unwrap();
            let result = entry.result.clone();
            cache.push_back(entry);
            result
        } else {
            if cache.len() >= MAX_LOOKUPS {
                cache.pop_front();
            }
            let result = Arc::new(Mutex::new(None));
            cache.push_back(Lookup {
                scoped,
                homes: homes.clone(),
                session_id: session_id.to_owned(),
                result: result.clone(),
            });
            result
        }
    };
    // A slow directory scan blocks only a duplicate request for this identity.
    let mut cached = flight
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(entry) = cached.as_ref().filter(|entry| {
        entry.fetched_at.elapsed()
            < if entry.candidates.is_empty() {
                MISSING_TTL
            } else {
                FOUND_TTL
            }
    }) {
        if entry.candidates.iter().all(|path| {
            path.is_file()
                && !crate::codex_rollout_archive::is_superseded_mirror(path)
                && matches_session(path, session_id)
        }) {
            return super::newest_file(entry.candidates.clone());
        }
    }
    let mut candidates = homes
        .iter()
        .flat_map(|home| codex_transcript_paths(home, session_id, None))
        .filter(|path| matches_session(path, session_id))
        .collect::<Vec<_>>();
    // Archive moves a rollout out of sessions/. An old path must not turn a saved
    // conversation into an empty draft on the next read or send.
    if scoped && candidates.is_empty() {
        for home in &homes {
            let Ok(entries) = std::fs::read_dir(home.join("archived_sessions")) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if filename_id(&path).as_deref() == Some(session_id)
                    && entry.file_type().is_ok_and(|t| t.is_file())
                {
                    candidates.extend(
                        crate::codex_rollout_archive::readable_rollout(&path)
                            .filter(|file| matches_session(file, session_id)),
                    );
                }
            }
        }
    }
    let result = super::newest_file(candidates.clone());
    *cached = (candidates.len() <= MAX_CANDIDATES).then(|| LookupResult {
        fetched_at: Instant::now(),
        candidates,
    });
    result
}
