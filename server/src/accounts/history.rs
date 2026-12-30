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
    helpers, history_kept,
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
    pub(super) identity: String,
    pub(super) offset: u64,
    pub(super) seam: TranscriptSeam,
    pub(super) parser: Parser,
    pub entries: HashMap<String, Entry>,
    pub partial: bool,
    /// Kept from an earlier start and not compared with the file yet (history_kept.rs).
    pub(super) resume: Option<history_kept::Resume>,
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
    files: history_kept::Files,
    keeping: Keeping,
    /// Each provider's last result, under a fingerprint of the files and day it was merged from.
    merged: BTreeMap<Provider, (u64, Value)>,
    /// The conversations the last scan counted; a scan with another scope starts at once.
    scope: Option<SessionScope>,
}

/// What `Scan::files` share with the disk (history_kept.rs).
#[derive(Default)]
struct Keeping {
    loaded: bool,
    waiting: history_kept::Waiting,
    /// When the kept file was last read or written; `None` writes the next change at once.
    at: Option<Instant>,
    changed: bool,
    /// This scan counts other conversations than the last one.
    scope_changed: bool,
}

/// A start reads at most this much of the newest work again. The file can be tens of megabytes.
const KEEP_EVERY: Duration = Duration::from_secs(60 * 60);

impl Keeping {
    fn load(&mut self, path: &Path) {
        if !std::mem::replace(&mut self.loaded, true) {
            self.waiting = history_kept::load(path, first_day(Local::now().date_naive()));
            self.at = (!self.waiting.is_empty()).then(Instant::now);
        }
    }

    /// Files are gone or no longer counted. Those of a conversation that isn't counted any more
    /// leave the disk at once.
    fn removed(&mut self, at_once: bool) {
        self.changed = true;
        if at_once {
            self.at = None;
        }
    }

    fn save(&mut self, path: &Path, files: &history_kept::Files) {
        self.scope_changed = false;
        if self.changed
            && self.at.is_none_or(|at| at.elapsed() >= KEEP_EVERY)
            && history_kept::save(path, first_day(Local::now().date_naive()), files).is_ok()
        {
            self.at = Some(Instant::now());
            self.changed = false;
        }
    }
}

fn first_day(today: NaiveDate) -> NaiveDate {
    today - chrono::Duration::days(29)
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
    ///
    /// `kept` is the file that holds what was read between two starts.
    pub fn snapshot(self: &Arc<Self>, scope: SessionScope, kept: PathBuf) -> Value {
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
            let mut keeping = std::mem::take(&mut scan.keeping);
            keeping.scope_changed = scope_changed;
            let runtime = Arc::clone(self);
            if std::thread::Builder::new()
                .name("gx-usage-history".to_string())
                .spawn(move || {
                    keeping.load(&kept);
                    for provider in [Provider::Claude, Provider::Codex] {
                        let result =
                            collect(provider, &scope, &mut files, &mut merged, &mut keeping);
                        let mut snapshot =
                            runtime.snapshot.write().unwrap_or_else(|e| e.into_inner());
                        if !snapshot.is_object() {
                            *snapshot = json!({});
                        }
                        snapshot[provider.id()] = result;
                    }
                    keeping.save(&kept, &files);
                    let mut scan = runtime.scan.lock().unwrap_or_else(|e| e.into_inner());
                    scan.files = files;
                    scan.merged = merged;
                    scan.keeping = keeping;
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
    cache: &mut history_kept::Files,
    merged: &mut BTreeMap<Provider, (u64, Value)>,
    keeping: &mut Keeping,
) -> Value {
    let today = Local::now().date_naive();
    let found = transcript_files(provider, scope, first_day(today));
    count(provider, found, today, cache, merged, keeping)
}

/// The chart's days up to `today` from the files `found`, and whether some could not be read.
fn count(
    provider: Provider,
    (files, mut partial): (BTreeMap<PathBuf, fs::Metadata>, bool),
    today: NaiveDate,
    cache: &mut history_kept::Files,
    merged: &mut BTreeMap<Provider, (u64, Value)>,
    keeping: &mut Keeping,
) -> Value {
    let first = first_day(today);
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
    let held = cache.len();
    cache.retain(|(p, path), _| *p != provider || files.contains_key(path));
    if cache.len() != held {
        keeping.removed(keeping.scope_changed);
    }
    let mut unique: HashMap<String, Entry> = HashMap::new();
    for (path, metadata) in files {
        let cached = cache.entry((provider, path.clone())).or_insert_with(|| {
            let kept = (!keeping.waiting.is_empty())
                .then(|| (provider, history_kept::name(&path)))
                .and_then(|name| keeping.waiting.remove(&name));
            kept.unwrap_or_default()
        });
        if cached.size != metadata.len() || cached.modified != metadata.modified().ok() {
            keeping.changed = true;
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
    let held = keeping.waiting.len();
    keeping.waiting.retain(|(p, _), _| *p != provider);
    if keeping.waiting.len() != held {
        // Gone while gxserver was off, or no longer counted.
        keeping.removed(true);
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

/// A change to what this counts needs a new `VERSION` in history_kept.rs.
pub(super) fn update_file(
    source: Source,
    path: &Path,
    size: u64,
    cache: &mut CachedFile,
) -> io::Result<()> {
    let version = read_transcript_file_version(path)?;
    let mut file = File::open(path)?;
    if let Some(resume) = cache.resume.take() {
        // The bytes before the reading place are kept as a digest: take them from the file again.
        match TranscriptSeam::capture(&file, cache.offset) {
            Ok(seam) if resume.is(&version.identity, &seam.digest()) => {
                cache.identity = version.identity.clone();
                cache.seam = seam;
            }
            _ => *cache = CachedFile::default(),
        }
    }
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

    /// A made-up home: Claude and Codex transcripts in one folder each.
    struct Home(tempfile::TempDir);

    impl Home {
        fn file(&self, name: &str) -> PathBuf {
            self.0.path().join("1-someone@example.com").join(name)
        }

        fn add(&self, name: &str, text: &str) {
            let path = self.file(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut file = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .unwrap();
            file.write_all(text.as_bytes()).unwrap();
        }

        fn days(
            &self,
            today: NaiveDate,
            files: &mut history_kept::Files,
            keeping: &mut Keeping,
        ) -> Vec<Value> {
            [(Provider::Claude, "claude"), (Provider::Codex, "codex")]
                .into_iter()
                .map(|(provider, folder)| {
                    let found = jsonl_files(
                        vec![self.file(folder)],
                        false,
                        &SessionScope::all(),
                        first_day(today),
                    );
                    let mut value =
                        count(provider, found, today, files, &mut BTreeMap::new(), keeping);
                    value.as_object_mut().unwrap().remove("updatedAt");
                    value
                })
                .collect()
        }

        /// One restart: the kept numbers must be those of reading everything again.
        fn restart(&self, today: NaiveDate) -> (Vec<Value>, history_kept::Files) {
            let kept = self.file("cache/read.json");
            let mut files = history_kept::Files::new();
            let mut keeping = Keeping {
                waiting: history_kept::load(&kept, first_day(today)),
                ..Keeping::default()
            };
            let now = self.days(today, &mut files, &mut keeping);
            assert!(keeping.waiting.is_empty());
            let again = self.days(
                today,
                &mut history_kept::Files::new(),
                &mut Keeping::default(),
            );
            assert_eq!(now, again);
            history_kept::save(&kept, first_day(today), &files).unwrap();
            (now, files)
        }
    }

    fn at(day: NaiveDate, hour: u32, minute: u32) -> String {
        day.and_hms_opt(hour, minute, 30)
            .unwrap()
            .and_local_timezone(Local)
            .earliest()
            .unwrap()
            .to_rfc3339()
    }

    fn claude(id: &str, at: &str, output: u64) -> String {
        json!({"type":"assistant","timestamp":at,"sessionId":"s1","message":{"id":id,"model":"claude-opus-4-6","content":"private words","usage":{"input_tokens":100,"output_tokens":output}}}).to_string() + "\n"
    }

    fn codex(kind: &str, at: &str, payload: Value) -> String {
        json!({"timestamp":at,"type":kind,"payload":payload}).to_string() + "\n"
    }

    fn codex_total(at: &str, total: u64) -> String {
        codex(
            "event_msg",
            at,
            json!({"type":"token_count","info":{"total_token_usage":{"input_tokens":total,"output_tokens":0}}}),
        )
    }

    fn tokens(value: &Value, day: NaiveDate) -> u64 {
        value["days"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["date"] == day.to_string())
            .map_or(0, |row| row["tokens"].as_u64().unwrap())
    }

    #[test]
    fn kept_numbers_are_those_of_reading_everything_again() {
        let home = Home(tempfile::tempdir().unwrap());
        let today = Local::now().date_naive();
        let yesterday = today - chrono::Duration::days(1);
        home.add("claude/a.jsonl", &claude("m1", &at(yesterday, 23, 59), 10));
        home.add("claude/a.jsonl", &claude("m2", &at(today, 0, 0), 20));
        home.add("claude/copy.jsonl", &claude("m2", &at(today, 0, 0), 20));
        home.add(
            "claude/old.jsonl",
            &claude("m0", &at(first_day(today), 12, 0), 5),
        );
        // A fork repeats its parent's counters until its first own task.
        home.add(
            "codex/fork.jsonl",
            &codex(
                "session_meta",
                &at(yesterday, 10, 0),
                json!({"id":"c1","forked_from_id":"c0"}),
            ),
        );
        home.add("codex/fork.jsonl", &codex_total(&at(yesterday, 10, 1), 900));
        home.add(
            "codex/task.jsonl",
            &codex("session_meta", &at(yesterday, 9, 0), json!({"id":"c2"})),
        );
        home.add("codex/task.jsonl", &codex_total(&at(yesterday, 23, 59), 50));
        // An old log without an id: its records are told apart by its path, so it isn't kept.
        home.add("codex/plain.jsonl", &codex_total(&at(yesterday, 23, 59), 7));

        let (first, _) = home.restart(today);
        assert_eq!(tokens(&first[0], yesterday), 110);
        assert_eq!(tokens(&first[0], today), 120);
        assert_eq!(tokens(&first[0], first_day(today)), 105);
        assert_eq!(tokens(&first[1], yesterday), 57);
        let kept = home.file("cache/read.json");
        let text = fs::read_to_string(&kept).unwrap();
        assert!(!text.contains("private words"));
        assert!(!text.contains("someone@example.com") && !text.contains("jsonl"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&kept).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        // An unchanged file isn't opened after a restart; its place is still the kept one.
        let (_, files) = home.restart(today);
        let read_again: Vec<_> = files
            .iter()
            .filter(|(_, file)| file.resume.is_none())
            .map(|((_, path), _)| path.file_name().unwrap().to_owned())
            .collect();
        assert_eq!((files.len(), read_again), (6, vec!["plain.jsonl".into()]));

        // Grown: a repeated answer with more tokens, and counters that go on from the kept ones.
        home.add("claude/a.jsonl", &claude("m2", &at(today, 0, 1), 60));
        home.add("codex/task.jsonl", &codex_total(&at(today, 0, 1), 80));
        home.add("codex/fork.jsonl", &codex_total(&at(today, 0, 1), 950));
        let started = Local::now().timestamp() + 60;
        home.add(
            "codex/fork.jsonl",
            &codex(
                "event_msg",
                &at(today, 0, 2),
                json!({"type":"task_started","started_at":started}),
            ),
        );
        home.add("codex/fork.jsonl", &codex_total(&at(today, 0, 3), 1000));
        let (grown, _) = home.restart(today);
        assert_eq!(tokens(&grown[0], today), 160);
        assert_eq!(tokens(&grown[1], today), 80);

        // Shortened, and replaced by a file with other text of the same length.
        fs::write(
            home.file("claude/a.jsonl"),
            claude("m1", &at(yesterday, 23, 59), 10),
        )
        .unwrap();
        let other = home.file("claude/other");
        fs::write(&other, claude("m9", &at(first_day(today), 12, 0), 7)).unwrap();
        fs::rename(&other, home.file("claude/old.jsonl")).unwrap();
        home.add("claude/old.jsonl", &claude("m8", &at(today, 0, 0), 1));
        let (changed, _) = home.restart(today);
        assert_eq!(tokens(&changed[0], today), 221);
        assert_eq!(tokens(&changed[0], first_day(today)), 107);

        // Gone from the folder, gone from the kept file.
        let copy = fs::canonicalize(home.file("claude/copy.jsonl")).unwrap();
        let gone = history_kept::name(&copy);
        assert!(fs::read_to_string(&kept).unwrap().contains(&gone));
        fs::remove_file(copy).unwrap();
        home.restart(today);
        assert!(!fs::read_to_string(&kept).unwrap().contains(&gone));

        // The next day the calendar moves on; a clock set back reads everything again.
        let (tomorrow, _) = home.restart(today + chrono::Duration::days(1));
        assert_eq!(tokens(&tomorrow[0], first_day(today)), 0);
        assert!(history_kept::load(&kept, first_day(today)).is_empty());
        home.restart(today);
    }

    #[test]
    fn a_kept_file_that_cannot_be_used_is_read_again() {
        let home = Home(tempfile::tempdir().unwrap());
        let today = Local::now().date_naive();
        home.add("claude/a.jsonl", &claude("m1", &at(today, 0, 0), 10));
        home.restart(today);
        let kept = home.file("cache/read.json");
        let good = fs::read_to_string(&kept).unwrap();
        assert_eq!(history_kept::load(&kept, first_day(today)).len(), 1);
        for broken in [
            Vec::new(),
            good.as_bytes()[..good.len() / 2].to_vec(),
            good.replace("110", "999").into_bytes(),
            history_kept::with_sum(
                good.split_once('\n')
                    .unwrap()
                    .1
                    .replace("\"version\":", "\"version\":9")
                    .as_bytes(),
            ),
        ] {
            assert_ne!(broken, good.as_bytes());
            fs::write(&kept, broken).unwrap();
            assert!(history_kept::load(&kept, first_day(today)).is_empty());
            home.restart(today);
        }
        fs::remove_file(&kept).unwrap();
        home.restart(today);
        assert_eq!(history_kept::load(&kept, first_day(today)).len(), 1);
    }
}
