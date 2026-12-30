use std::{
    collections::{hash_map::DefaultHasher, BTreeMap, HashMap, HashSet},
    fs::{self, File},
    hash::{Hash, Hasher},
    io::{self, BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime},
};

use chrono::{Local, NaiveDate};
use serde_json::{json, Value};

use ghostex_find::scan::SessionScope;

use super::{
    helpers,
    history_parser::{Entry, Parser, Source},
    model::Provider,
};
use crate::session_chat::read_transcript_file_version;
use crate::transcript_incremental::{adaptive_buf_reader_capacity, TranscriptSeam};

/// One transcript's records as read so far; a later read goes on from `offset`. Shared with the
/// Usage window's scan (usage_summary.rs), which keeps its own copies over a longer window.
#[derive(Default)]
pub(super) struct CachedFile {
    pub modified: Option<SystemTime>,
    pub size: u64,
    identity: String,
    offset: u64,
    seam: TranscriptSeam,
    parser: Parser,
    pub entries: HashMap<String, Entry>,
    pub partial: bool,
}

#[derive(Default)]
pub(crate) struct HistoryRuntime {
    snapshot: RwLock<Value>,
    scan: Mutex<Scan>,
}

#[derive(Default)]
struct Scan {
    started: Option<Instant>,
    running: bool,
    files: BTreeMap<(Provider, PathBuf), CachedFile>,
    /// Each provider's last result, under a fingerprint of the files and day it was merged from.
    merged: BTreeMap<Provider, (u64, Value)>,
    /// The conversations the last scan counted; a scan with another scope starts at once.
    scope: Option<SessionScope>,
}

/// CDXC:AgentProviders 2026-11-08 WHY:
/// The titlebar asks for usage every 30 seconds, and each ask older than a minute rescanned the
/// history: a walk over about 4,900 transcripts and a merge of every usage record, about 0.5 s of
/// CPU a minute (1% of a core) for a 30-day calendar of daily totals that only the usage panel
/// shows. It is rescanned every five minutes, and a scan that finds the same files, sizes and
/// modification times on the same day keeps the last merge instead of redoing it.
const RESCAN_EVERY: Duration = Duration::from_secs(5 * 60);

impl HistoryRuntime {
    /// CDXC:AgentProviders 2026-09-11 DECISION:
    /// User keeps separate account buttons but shares conversations across accounts of each provider (since 2026-12-30 except the ones they keep apart, the DECISION in apart.rs). History is therefore provider-wide on each computer, while live limits remain per login.
    /// SEE-ALSO: apps/desktop/src/app/window/account_usage/history.rs consumes only this server snapshot.
    ///
    /// `scope` is the conversations it may count: every one, or only the chats Ghostex started
    /// while Read chats from outside Ghostex is off (CDXC:AgentDataAccess 2026-11-29 in
    /// agent_data_access.rs).
    pub fn snapshot(self: &Arc<Self>, scope: SessionScope) -> Value {
        let mut scan = self.scan.lock().unwrap_or_else(|e| e.into_inner());
        let scope_changed = scan.scope.as_ref() != Some(&scope);
        if !scan.running
            && (scope_changed || scan.started.is_none_or(|t| t.elapsed() >= RESCAN_EVERY))
        {
            scan.running = true;
            scan.started = Some(Instant::now());
            scan.scope = Some(scope.clone());
            let mut files = std::mem::take(&mut scan.files);
            let mut merged = std::mem::take(&mut scan.merged);
            let runtime = Arc::clone(self);
            if std::thread::Builder::new()
                .name("gx-usage-history".to_string())
                .spawn(move || {
                    for provider in [Provider::Claude, Provider::Codex] {
                        let result = collect(provider, &scope, &mut files, &mut merged);
                        let mut snapshot =
                            runtime.snapshot.write().unwrap_or_else(|e| e.into_inner());
                        if !snapshot.is_object() {
                            *snapshot = json!({});
                        }
                        snapshot[provider.id()] = result;
                    }
                    let mut scan = runtime.scan.lock().unwrap_or_else(|e| e.into_inner());
                    scan.files = files;
                    scan.merged = merged;
                    scan.running = false;
                })
                .is_err()
            {
                scan.running = false;
            }
        }
        self.snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

fn roots(provider: Provider) -> (Vec<PathBuf>, bool) {
    let home = crate::resume_lookup::home_dir();
    if provider == Provider::Claude {
        // Every account profile and CLAUDE_CONFIG_DIR, each folder once.
        return (crate::agent_transcripts::claude_project_roots(), false);
    }
    let mut homes = crate::resume_lookup::codex_homes();
    let mut partial = false;
    // Don't allow: the chart reads the Codex home alone, not the saved accounts' (agent_data_access.rs).
    if crate::agent_data_access::sign_ins_allowed() && helpers::executable(&home, "xswap").is_some()
    {
        match helpers::json_command(&home, "xswap", &["list", "--json"]) {
            Ok(value) => {
                for row in value["accounts"].as_array().into_iter().flatten() {
                    if let Some(path) = row["home"]
                        .as_str()
                        .map(PathBuf::from)
                        .filter(|p| p.is_absolute())
                    {
                        homes.push(path);
                    }
                }
            }
            Err(_) => partial = true,
        }
    }
    (
        homes
            .into_iter()
            .flat_map(|p| [p.join("sessions"), p.join("archived_sessions")])
            .collect(),
        partial,
    )
}

/// Whether a transcript belongs to a conversation `scope` counts: its file is named after the
/// conversation, or it sits in the conversation's folder (Claude's subagent transcripts).
fn in_scope(scope: &SessionScope, path: &Path) -> bool {
    scope.is_all()
        || scope.allows_file(path)
        || path
            .ancestors()
            .skip(1)
            .filter_map(|folder| folder.file_name().and_then(|name| name.to_str()))
            .any(|name| scope.allows(name))
}

/// Every transcript of `provider` that `scope` counts and that was written to on or after `first`,
/// with whether some folder or file could not be read.
pub(super) fn transcript_files(
    provider: Provider,
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    let (roots, partial) = roots(provider);
    jsonl_files(roots, partial, scope, first)
}

/// Every `.jsonl` file under `roots` (followed through symlinks, each folder once) that `scope`
/// counts and that was written to on or after `first`, with whether something could not be read;
/// `partial` starts it. A root that does not exist is skipped quietly.
pub(super) fn jsonl_files(
    roots: Vec<PathBuf>,
    mut partial: bool,
    scope: &SessionScope,
    first: NaiveDate,
) -> (BTreeMap<PathBuf, fs::Metadata>, bool) {
    // Each path with whether it is known to be canonical already.
    let mut pending: Vec<(PathBuf, bool)> = roots.into_iter().map(|root| (root, false)).collect();
    let mut directories = HashSet::new();
    let mut files = BTreeMap::new();
    /*
    CDXC:AgentProviders 2026-11-05 WHY:
    Every minute the walk resolved each of about 4,900 transcripts with `canonicalize` (a `realpath`, one lookup per path component), half of the pass's CPU (measured 2026-11-05, issues-1027/macos-perf). Only the roots and symlinks need it: an entry of a canonical folder that is not a symlink is canonical as it is. A transcript reached twice through a symlinked file is still counted once, because usage records are kept by message id (`merge`).
    */
    while let Some((path, known_canonical)) = pending.pop() {
        let canonical = if known_canonical {
            path
        } else {
            match fs::canonicalize(&path) {
                Ok(path) => path,
                Err(error) => {
                    partial |= error.kind() != io::ErrorKind::NotFound;
                    continue;
                }
            }
        };
        let metadata = match fs::metadata(&canonical) {
            Ok(value) => value,
            Err(_) => {
                partial = true;
                continue;
            }
        };
        if metadata.is_dir() {
            if !directories.insert(canonical.clone()) {
                continue;
            }
            match fs::read_dir(&canonical) {
                Ok(entries) => {
                    for entry in entries {
                        match entry {
                            Ok(entry) => {
                                let plain = entry.file_type().is_ok_and(|kind| !kind.is_symlink());
                                pending.push((entry.path(), plain));
                            }
                            Err(_) => partial = true,
                        }
                    }
                }
                Err(_) => partial = true,
            }
        } else if canonical.extension().is_some_and(|s| s == "jsonl") {
            if !in_scope(scope, &canonical) {
                continue;
            }
            // Idle old transcripts cannot add usage to the displayed calendar window.
            if metadata
                .modified()
                .ok()
                .is_some_and(|t| chrono::DateTime::<Local>::from(t).date_naive() < first)
            {
                continue;
            }
            files.insert(canonical, metadata);
        }
    }
    (files, partial)
}

fn collect(
    provider: Provider,
    scope: &SessionScope,
    cache: &mut BTreeMap<(Provider, PathBuf), CachedFile>,
    merged: &mut BTreeMap<Provider, (u64, Value)>,
) -> Value {
    let today = Local::now().date_naive();
    let first = today - chrono::Duration::days(29);
    let (files, mut partial) = transcript_files(provider, scope, first);
    let fingerprint = {
        let mut hasher = DefaultHasher::new();
        (today, partial).hash(&mut hasher);
        for (path, metadata) in &files {
            (path, metadata.len(), metadata.modified().ok()).hash(&mut hasher);
        }
        hasher.finish()
    };
    if let Some((_, value)) = merged
        .get(&provider)
        .filter(|(previous, _)| *previous == fingerprint)
    {
        let mut value = value.clone();
        value["updatedAt"] = json!(Local::now().to_rfc3339());
        return value;
    }
    cache.retain(|(p, path), _| *p != provider || files.contains_key(path));
    let mut unique: HashMap<String, Entry> = HashMap::new();
    for (path, metadata) in files {
        let cached = cache.entry((provider, path.clone())).or_default();
        if cached.size != metadata.len() || cached.modified != metadata.modified().ok() {
            if update_file(provider.into(), &path, metadata.len(), cached).is_err() {
                partial = true;
            } else {
                cached.size = metadata.len();
                cached.modified = metadata.modified().ok();
            }
        }
        partial |= cached.partial;
        cached.entries.retain(|_, entry| entry.day >= first);
        for entry in cached.entries.values() {
            merge(&mut unique, entry.clone());
        }
    }
    let has_data = !unique.is_empty();
    let mut days = BTreeMap::<NaiveDate, u64>::new();
    for entry in unique.values().filter(|entry| entry.day <= today) {
        let total = days.entry(entry.day).or_default();
        *total = total.saturating_add(entry.tokens);
    }
    let daily: Vec<_> = (0..30)
        .map(|n| {
            let day = first + chrono::Duration::days(n);
            json!({"date":day.to_string(),"tokens":days.get(&day).copied().unwrap_or(0)})
        })
        .collect();
    let value = json!({"status":if partial {"partial"} else {"ready"},"hasData":has_data,"days":daily,"updatedAt":Local::now().to_rfc3339(),"timeZone":Local::now().format("%Z").to_string()});
    // A partial result (a file that failed to read) is read again next time.
    if partial {
        merged.remove(&provider);
    } else {
        merged.insert(provider, (fingerprint, value.clone()));
    }
    value
}

pub(super) fn merge(entries: &mut HashMap<String, Entry>, entry: Entry) {
    let replace = entries.get(&entry.key).is_none_or(|old| {
        if old.sidechain != entry.sidechain {
            old.sidechain
        } else {
            entry.tokens > old.tokens
        }
    });
    if replace {
        entries.insert(entry.key.clone(), entry);
    }
}

pub(super) fn update_file(
    source: Source,
    path: &Path,
    size: u64,
    cache: &mut CachedFile,
) -> io::Result<()> {
    let version = read_transcript_file_version(path)?;
    let mut file = File::open(path)?;
    // Append-only logs retain their parser's cumulative baseline across appends and same-size
    // mtime bumps when the file identity and head+tail seam still hold; shrinks, swaps, and
    // in-place rewrites restart cleanly from byte 0.
    if cache.offset > 0
        && (cache.identity != version.identity
            || size < cache.offset
            || !cache.seam.matches(&file, cache.offset))
    {
        *cache = CachedFile::default();
    }
    cache.identity = version.identity;
    let remaining = size.saturating_sub(cache.offset);
    if remaining == 0 {
        return Ok(());
    }
    file.seek(SeekFrom::Start(cache.offset))?;
    let mut reader = BufReader::with_capacity(
        adaptive_buf_reader_capacity(remaining),
        std::io::Read::take(&mut file, remaining),
    );
    let mut line = Vec::new();
    let file_key = path.to_string_lossy();
    let mut consumed = 0u64;
    let mut oversized = false;
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        let newline = bytes.iter().position(|b| *b == b'\n');
        let len = newline.map(|n| n + 1).unwrap_or(bytes.len());
        consumed += len as u64;
        if line.len() + len > 8 * 1024 * 1024 {
            oversized = true;
        }
        if !oversized {
            line.extend_from_slice(&bytes[..len]);
        }
        reader.consume(len);
        if newline.is_some() {
            if oversized {
                // Only the first 8 MB of an oversized line is kept, so a Claude, Antigravity or Pi
                // record whose token fields sit past it would be lost without a sign: mark it.
                cache.partial |= source.claude_format()
                    || source.pi_format()
                    || source == Source::Antigravity
                    || Parser::relevant(source, &line);
            } else if let Some(entry) = cache.parser.observe(source, &line, &file_key) {
                merge(&mut cache.entries, entry);
            }
            cache.offset += consumed;
            consumed = 0;
            line.clear();
            oversized = false;
        }
    }
    cache.seam = TranscriptSeam::capture(&file, cache.offset)?;
    // An unterminated final record may still be getting written. Retry it on the next append.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn claude_usage_line(id: &str, input_tokens: u64) -> String {
        format!(
            "{{\"type\":\"assistant\",\"timestamp\":\"2026-12-28T10:00:00.000Z\",\"message\":{{\"id\":\"{id}\",\"model\":\"claude-opus-4-6\",\"usage\":{{\"input_tokens\":{input_tokens},\"output_tokens\":10}}}}}}\n"
        )
    }

    #[test]
    fn update_file_keeps_offset_on_mtime_bump_and_resets_on_rewrite_swap_and_shrink() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("usage.jsonl");
        let line1 = claude_usage_line("msg_1111", 100);
        std::fs::write(&path, &line1).unwrap();

        let mut cached = CachedFile::default();
        update_file(Source::Claude, &path, line1.len() as u64, &mut cached).unwrap();
        assert_eq!(cached.offset, line1.len() as u64);
        assert_eq!(cached.entries.len(), 1);
        let first_offset = cached.offset;

        // Same-size mtime bump with identical bytes keeps offset without restarting.
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_798_405_000))
            .unwrap();
        update_file(Source::Claude, &path, line1.len() as u64, &mut cached).unwrap();
        assert_eq!(cached.offset, first_offset);
        assert_eq!(cached.entries.len(), 1);

        // Append adds the second entry incrementally.
        let line2 = claude_usage_line("msg_2222", 200);
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(line2.as_bytes()).unwrap();
        }
        let grown_len = (line1.len() + line2.len()) as u64;
        update_file(Source::Claude, &path, grown_len, &mut cached).unwrap();
        assert_eq!(cached.offset, grown_len);
        assert_eq!(cached.entries.len(), 2);

        // Rewind (shrink) resets and drops msg_2222.
        std::fs::write(&path, &line1).unwrap();
        update_file(Source::Claude, &path, line1.len() as u64, &mut cached).unwrap();
        assert_eq!(cached.entries.len(), 1);
        assert!(cached.entries.values().all(|e| e.tokens == 110));

        // Same-size in-place rewrite caught by seam check.
        let rewritten = claude_usage_line("msg_3333", 500);
        assert_eq!(rewritten.len(), line1.len());
        std::fs::write(&path, &rewritten).unwrap();
        update_file(Source::Claude, &path, rewritten.len() as u64, &mut cached).unwrap();
        assert_eq!(cached.entries.len(), 1);
        assert!(cached.entries.values().all(|e| e.tokens == 510));

        // Atomic rename (inode swap) with identical size resets cleanly.
        let swapped = claude_usage_line("msg_4444", 700);
        assert_eq!(swapped.len(), rewritten.len());
        let tmp = dir.path().join("usage-swap.tmp");
        std::fs::write(&tmp, &swapped).unwrap();
        std::fs::rename(&tmp, &path).unwrap();
        update_file(Source::Claude, &path, swapped.len() as u64, &mut cached).unwrap();
        assert_eq!(cached.entries.len(), 1);
        assert!(cached.entries.values().all(|e| e.tokens == 710));
    }
}
