//! What a worker left behind that only its transcript tells: Ghostex records the folder a session
//! runs in, not the worktrees, clones and branches its agent makes, the files it changes, or the pull
//! requests it opens in another repository. session_keep_open.rs asks, before a finished worker
//! closes, whether any of it is not merged.
//!
//! CDXC:Coordinators 2026-12-24 WHY:
//! Most workers run in the project's own folder and make their worktree with a command, so looking
//! at a session's folder alone would close chats with unmerged work. The reading leans to "it made
//! that": a wrong guess only leaves a chat open.

use super::*;

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use super::session_keep_open::{
    branch_is_merged, folder_is_merged, git_root, is_merged, link_is_finished,
};
use crate::session_git_status::run_git_probe_command_with_status;

const SCAN_CACHE_MAX_ENTRIES: usize = 512;
const SCAN_CACHE_MAX_EDITED_PER_ENTRY: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TranscriptFingerprint {
    path: PathBuf,
    len: u64,
    modified_ns: u128,
    edge_hash: u64,
}

#[derive(Clone, Debug)]
struct RawCheckoutSegment {
    is_worktree_add: bool,
    is_copy: bool,
    unread: bool,
    candidate_folders: Vec<String>,
}

#[derive(Clone, Debug)]
struct RawCheckoutCommand {
    candidate_bases: Vec<PathBuf>,
    segments: Vec<RawCheckoutSegment>,
}

/// Pure transcript-extracted facts (no live filesystem checks). Live filesystem state
/// (`git_root`, `canonicalize`, `is_dir`, `is_linked_worktree`, `.git`) is resolved on every
/// `left_work` call so deleted worktrees or visited clones never stick in the cache.
#[derive(Clone, Default)]
struct RawTranscriptFacts {
    cwds: Vec<String>,
    checkout_commands: Vec<RawCheckoutCommand>,
    branches: BTreeSet<String>,
    pulls: BTreeSet<String>,
    branch_unsure: bool,
}

#[derive(Clone)]
struct CachedScan {
    key: TranscriptFingerprint,
    raw: RawTranscriptFacts,
    worktrees_named: Option<(Vec<(PathBuf, String)>, BTreeSet<PathBuf>)>,
    edited_by_files: HashMap<(PathBuf, u64), Option<String>>,
}

fn scan_cache() -> &'static Mutex<VecDeque<CachedScan>> {
    static CACHE: OnceLock<Mutex<VecDeque<CachedScan>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn hash_file_list(files: &[String]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    files.len().hash(&mut hasher);
    for file in files {
        file.hash(&mut hasher);
    }
    hasher.finish()
}

/// Fingerprints `path` using `(len, mtime)` plus a 1 KiB head+tail content hash so unchanged
/// multi-hundred-MB finished-worker transcripts are never re-read on every 5m/30m retry pass,
/// while same-length edits within coarse filesystem timestamp ticks still invalidate cleanly.
fn open_and_fingerprint(path: &Path) -> Option<(std::fs::File, TranscriptFingerprint)> {
    let mut file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let len = meta.len();
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| elapsed.as_nanos());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut buf = [0u8; 512];
    let head = file.read(&mut buf).ok()?;
    buf[..head].hash(&mut hasher);
    if len > 512 {
        let tail_start = len.saturating_sub(512);
        file.seek(SeekFrom::Start(tail_start)).ok()?;
        let tail = file.read(&mut buf).ok()?;
        buf[..tail].hash(&mut hasher);
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    Some((
        file,
        TranscriptFingerprint {
            path: path.to_path_buf(),
            len,
            modified_ns,
            edge_hash: hasher.finish(),
        },
    ))
}

fn cache_get(key: &TranscriptFingerprint) -> Option<CachedScan> {
    let mut cache = scan_cache().lock().ok()?;
    let pos = cache.iter().position(|entry| entry.key == *key)?;
    let entry = cache.remove(pos)?;
    cache.push_back(entry.clone());
    Some(entry)
}

fn cache_put(entry: CachedScan) {
    let Ok(mut cache) = scan_cache().lock() else {
        return;
    };
    cache.retain(|existing| existing.key != entry.key);
    while cache.len() >= SCAN_CACHE_MAX_ENTRIES {
        cache.pop_front();
    }
    cache.push_back(entry);
}

/// Commands that make another checkout.
const MAKES_CHECKOUT: &[&str] = &["worktree add", "git clone", "cp -", "rsync -"];
/// Commands that make or take a branch.
const TAKES_BRANCH: &[&str] = &["git checkout", "git switch", "worktree add"];
/// Marks of a line that changes files: the agents' edit tools, and commands that write one.
const EDITS: &[&str] = &[
    "\"Edit\"",
    "\"Write\"",
    "\"MultiEdit\"",
    "\"NotebookEdit\"",
    "apply_patch",
    "*** Update File",
    "*** Add File",
    "sed -i",
    "perl -",
    "cat >",
    "tee ",
    "cp ",
    "mv ",
    "'w'",
    "\\\"w\\\"",
    "write_text",
    "writeFileSync",
];
/// How many transcript lines after `gh pr create` may hold its answer.
const PULL_ANSWER_LINES: u8 = 8;

/// The work the session left that is not merged or not committed, or that can't be told, in words for
/// its coordinator; `None` when there is none. `shared` is the project's own folder, which it may
/// share with other sessions: a change there counts only when this session made it, and a commit on
/// its main branch is where it belongs. `main` is the checkout the project came from, which knows the
/// branches of a worktree that is gone.
pub(super) fn left_work(
    session: &Value,
    shared: Option<&str>,
    main: Option<&str>,
) -> Option<String> {
    let shared_root = match shared.map(git_root) {
        None | Some(Ok(None)) => None,
        Some(Ok(Some(root))) => Some(root),
        Some(Err(_)) => return Some("its project folder can't be read".into()),
    };
    let transcript = transcript_of(session);
    let open = || {
        transcript
            .as_ref()
            .and_then(|path| std::fs::File::open(path).ok())
            .map(|file| std::io::BufReader::with_capacity(256 * 1024, file))
    };
    let Some((file, fingerprint)) = transcript.as_deref().and_then(open_and_fingerprint) else {
        // What it did can't be read, so any uncommitted file may be its own.
        return shared_root
            .as_deref()
            .filter(|root| uncommitted_files(root).is_none_or(|files| !files.is_empty()))
            .map(|root| {
                format!(
                    "its work can't be read, and {} has uncommitted changes",
                    root.display()
                )
            });
    };
    let main_root = match main.map(git_root) {
        None | Some(Ok(None)) => None,
        Some(Ok(Some(root))) => Some(root),
        Some(Err(_)) => return Some("its project folder can't be read".into()),
    };
    let from: Vec<PathBuf> = [session["cwd"].as_str(), shared]
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .collect();
    let unread = || Some("its history can't be read".to_string());
    // CDXC:Coordinators 2026-12-26 WHY:
    // Finished-worker retries ran every 5m/30m and re-scanned unchanged 150-260 MB transcripts
    // 2 to 3 times from byte 0 to EOF (~78 MB/s disk reads, 0.64 cores during bursts). Cache only
    // pure transcript-extracted facts, unsure-worktree hits, and uncommitted-file checks by
    // transcript fingerprint (resolving all live filesystem paths on every call so deleted
    // worktrees/clones never block close), and fold `shared_root`'s uncommitted-file check into
    // the initial single pass.
    let mut cached_dirty = false;
    let mut cached = match cache_get(&fingerprint) {
        Some(hit) => {
            drop(file);
            hit
        }
        None => {
            let initial_uncommitted = shared_root
                .as_deref()
                .and_then(|root| uncommitted_files(root).map(|files| (root.to_path_buf(), files)));
            let mut initial_edited: Option<String> = None;
            let mut extractor = TranscriptExtractor::default();
            let reader = std::io::BufReader::with_capacity(256 * 1024, file);
            if !each_line(reader, |line| {
                extractor.read(line);
                if initial_edited.is_none() {
                    if let Some((_, files)) = initial_uncommitted.as_ref() {
                        if !files.is_empty() && !is_output(line) {
                            initial_edited = edits_one_of(line, files).map(str::to_string);
                        }
                    }
                }
                true
            }) {
                return unread();
            }
            let mut edited_by_files = HashMap::new();
            if let Some((root, files)) = initial_uncommitted {
                if !files.is_empty() {
                    edited_by_files.insert((root, hash_file_list(&files)), initial_edited);
                }
            }
            cached_dirty = true;
            CachedScan {
                key: fingerprint,
                raw: extractor.facts,
                worktrees_named: None,
                edited_by_files,
            }
        }
    };
    let made = cached
        .raw
        .resolve(&from, shared_root.as_deref(), main_root.as_deref());
    let mut folders = made.folders;
    if made.unsure {
        // A name kept in a variable or a script: the project's worktrees it names anywhere count.
        let Some(worktrees) = shared_root
            .as_deref()
            .map_or(Some(Vec::new()), worktrees_of)
        else {
            if cached_dirty {
                cache_put(cached);
            }
            return unread();
        };
        let named = match cached.worktrees_named.as_ref() {
            Some((cached_wt, cached_named)) if *cached_wt == worktrees => cached_named.clone(),
            _ => {
                let Some(reader) = open() else {
                    if cached_dirty {
                        cache_put(cached);
                    }
                    return unread();
                };
                let mut named = BTreeSet::new();
                if !each_line(reader, |line| {
                    if !is_output(line) {
                        named.extend(
                            worktrees
                                .iter()
                                .filter(|(_, name)| line.contains(name.as_str()))
                                .map(|(folder, _)| folder.clone()),
                        );
                    }
                    true
                }) {
                    if cached_dirty {
                        cache_put(cached);
                    }
                    return unread();
                }
                cached.worktrees_named = Some((worktrees, named.clone()));
                cached_dirty = true;
                named
            }
        };
        if named.is_empty() && folders.is_empty() {
            if cached_dirty {
                cache_put(cached);
            }
            return Some("it made a folder or a branch whose name can't be read".into());
        }
        folders.extend(named);
    }
    for folder in &folders {
        if !folder_is_merged(&folder.to_string_lossy(), true) && !was_only_read(folder) {
            if cached_dirty {
                cache_put(cached);
            }
            return Some(format!(
                "{} has changes that are not merged or not committed",
                folder.display()
            ));
        }
    }
    if let Some(pull) = made
        .pulls
        .iter()
        .find(|pull| !link_is_finished(session, pull))
    {
        let message = open_pull_request(pull);
        if cached_dirty {
            cache_put(cached);
        }
        return Some(message);
    }
    let shared_repos: BTreeSet<PathBuf> = shared_root
        .into_iter()
        .chain(made.visited)
        .filter(|root| !folders.contains(root))
        .collect();
    for branch in &made.branches {
        if shared_repos
            .iter()
            .chain(&main_root)
            .chain(&folders)
            .any(|repo| !branch_is_merged(&repo.to_string_lossy(), branch, true))
        {
            let message = format!("its branch {branch} is not merged");
            if cached_dirty {
                cache_put(cached);
            }
            return Some(message);
        }
    }
    for repo in &shared_repos {
        let Some(files) = uncommitted_files(repo) else {
            if cached_dirty {
                cache_put(cached);
            }
            return Some(format!("git can't read {}", repo.display()));
        };
        if files.is_empty() {
            continue;
        }
        let files_key = (repo.clone(), hash_file_list(&files));
        let edited = if let Some(hit) = cached.edited_by_files.get(&files_key) {
            hit.clone()
        } else {
            let mut edited = None;
            let read = open().is_some_and(|reader| {
                each_line(reader, |line| {
                    if !is_output(line) {
                        edited = edits_one_of(line, &files).map(str::to_string);
                    }
                    edited.is_none()
                })
            });
            if !read {
                if cached_dirty {
                    cache_put(cached);
                }
                return unread();
            }
            if cached.edited_by_files.len() >= SCAN_CACHE_MAX_EDITED_PER_ENTRY {
                cached.edited_by_files.clear();
            }
            cached.edited_by_files.insert(files_key, edited.clone());
            cached_dirty = true;
            edited
        };
        if let Some(file) = edited {
            if cached_dirty {
                cache_put(cached);
            }
            return Some(format!(
                "it changed {file} in {}, which is not committed",
                repo.display()
            ));
        }
    }
    if cached_dirty {
        cache_put(cached);
    }
    None
}

/// Where a session's own work is, for one that goes to another computer (coordinator_move/).
#[derive(Debug, Default)]
pub(crate) struct OwnWork {
    /// The worktrees, clones and copies of a checkout it made or worked in.
    pub(crate) folders: BTreeSet<PathBuf>,
    pub(crate) branches: BTreeSet<String>,
    /// A file it changed and didn't commit in the project's own folder, which others share.
    pub(crate) edited: Option<String>,
}

/// Reads the whole transcript once. An error says what can't be told.
pub(crate) fn own_work(
    session: &Value,
    shared: Option<&str>,
    main: Option<&str>,
) -> std::result::Result<OwnWork, String> {
    let unread = |_| "its history can't be read".to_string();
    let root = |folder: Option<&str>| match folder.map(git_root) {
        None => Ok(None),
        Some(Ok(root)) => Ok(root),
        Some(Err(_)) => Err("its project folder can't be read".to_string()),
    };
    let (shared_root, main_root) = (root(shared)?, root(main)?);
    let uncommitted = match shared_root.as_deref() {
        None => Vec::new(),
        Some(root) => {
            uncommitted_files(root).ok_or_else(|| format!("git can't read {}", root.display()))?
        }
    };
    let Some(path) = transcript_of(session) else {
        // Kept in a database, or gone: only files nobody committed could be its own.
        return match uncommitted.is_empty() {
            true => Ok(OwnWork::default()),
            false => Err("nobody can tell which open changes in the project are its own".into()),
        };
    };
    let read = |take: &mut dyn FnMut(&str)| {
        let file = std::fs::File::open(&path).map_err(|_| unread(()))?;
        let reader = std::io::BufReader::with_capacity(256 * 1024, file);
        match each_line(reader, |line| {
            take(line);
            true
        }) {
            true => Ok(()),
            false => Err(unread(())),
        }
    };
    let mut extractor = TranscriptExtractor::default();
    let mut edited = None;
    read(&mut |line| {
        extractor.read(line);
        if edited.is_none() && !uncommitted.is_empty() && !is_output(line) {
            edited = edits_one_of(line, &uncommitted).map(str::to_string);
        }
    })?;
    let from: Vec<PathBuf> = [session["cwd"].as_str(), shared]
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .collect();
    let made = (extractor.facts).resolve(&from, shared_root.as_deref(), main_root.as_deref());
    let mut folders = made.folders;
    if made.unsure {
        // A name kept in a variable or a script: the project's worktrees it names anywhere count.
        let worktrees = (shared_root.as_deref())
            .map_or(Some(Vec::new()), worktrees_of)
            .ok_or_else(|| unread(()))?;
        read(&mut |line| {
            if !is_output(line) {
                let named = worktrees
                    .iter()
                    .filter(|(_, name)| line.contains(name.as_str()));
                folders.extend(named.map(|(folder, _)| folder.clone()));
            }
        })?;
        if folders.is_empty() {
            return Err("it made a folder or a branch whose name can't be read".into());
        }
    }
    Ok(OwnWork {
        folders,
        branches: made.branches,
        edited,
    })
}

/// A clean checkout nobody ever committed in: made to read or run something.
fn was_only_read(folder: &Path) -> bool {
    let git = |args: &[&str]| {
        run_git_probe_command_with_status(&folder.to_string_lossy(), args)
            .filter(|(code, _)| *code == 0)
            .map(|(_, output)| output)
    };
    uncommitted_files(folder).is_some_and(|files| files.is_empty())
        && git(&["log", "-g", "--format==%gs", "HEAD"]).is_some_and(|steps| {
            !steps.trim().is_empty()
                && steps.lines().all(|step| {
                    // An empty step made the worktree; the runner trims an empty line away.
                    let step = step.trim_start_matches('=');
                    [
                        "clone:",
                        "checkout:",
                        "reset:",
                        "branch: Created",
                        "Branch: ",
                    ]
                    .iter()
                    .any(|start| step.starts_with(start))
                        || step.ends_with(": Fast-forward")
                        || step.is_empty()
                })
        })
}

/// "its pull request shop/phone#12 is still open".
pub(super) fn open_pull_request(key: &str) -> String {
    format!(
        "its pull request {} is still open",
        key.split_once(':').map_or(key, |(_, name)| name)
    )
}

/// The linked worktrees of the repository at `root`, each with the folder name that tells it apart.
fn worktrees_of(root: &Path) -> Option<Vec<(PathBuf, String)>> {
    let (_, output) = run_git_probe_command_with_status(
        &root.to_string_lossy(),
        &["worktree", "list", "--porcelain"],
    )
    .filter(|(code, _)| *code == 0)?;
    Some(
        output
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .filter_map(|folder| std::fs::canonicalize(folder).ok())
            .filter(|folder| folder != root)
            .filter_map(|folder| {
                let name = folder.file_name()?.to_str()?.to_string();
                // A short one ("app") is in every transcript, so its whole path must be.
                let name = if name.len() >= 6 {
                    name
                } else {
                    folder.to_str()?.to_string()
                };
                Some((folder, name))
            })
            .collect(),
    )
}

/// The session's transcript when it is a file of its own; a database holds everyone's.
fn transcript_of(session: &Value) -> Option<PathBuf> {
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(
        crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
    )?;
    crate::session_chat::resolve_session_chat_transcript_path(
        agent,
        crate::presentation::read_runtime_text(session, "agentSessionId").as_deref(),
        crate::presentation::read_runtime_text(session, "agentSessionPath").as_deref(),
    )
    .filter(|path| {
        path.extension()
            .is_some_and(|kind| kind == "jsonl" || kind == "json")
    })
}

/// Reads line by line while `take` wants more. Whether nothing failed.
fn each_line(mut reader: impl BufRead, mut take: impl FnMut(&str) -> bool) -> bool {
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => return true,
            Ok(_) if !take(&String::from_utf8_lossy(&line)) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
}

/// A command's output or a file's text, which may quote any command.
fn is_output(line: &str) -> bool {
    line.contains("\"tool_result\"") || line.contains("_call_output\"")
}

#[derive(Default)]
struct Made {
    /// Worktrees, clones and copies of a checkout it made or worked in, that are still there.
    folders: BTreeSet<PathBuf>,
    /// Other people's checkouts it worked in.
    visited: BTreeSet<PathBuf>,
    branches: BTreeSet<String>,
    /// Pull requests it opened (`pr:owner/repo#12`).
    pulls: BTreeSet<String>,
    /// It made something whose name can't be read.
    unsure: bool,
}

#[derive(Default)]
struct TranscriptExtractor {
    facts: RawTranscriptFacts,
    seen_cwds: HashSet<String>,
    awaits_pull: u8,
}

impl TranscriptExtractor {
    fn read(&mut self, line: &str) {
        for mark in ["\"cwd\":\"", "\"workdir\":\"", "\\\"workdir\\\":\\\""] {
            for (at, mark) in line.match_indices(mark) {
                let rest = &line[at + mark.len()..];
                let folder = &rest[..rest.find(['"', '\\']).unwrap_or(rest.len())];
                if !folder.is_empty() && self.seen_cwds.insert(folder.to_string()) {
                    self.facts.cwds.push(folder.to_string());
                }
            }
        }
        if let Some((_, rest)) = line.split_once("\"gitBranch\":\"") {
            self.add_branch(rest.split('"').next().unwrap_or_default());
        }
        if self.awaits_pull > 0 {
            self.awaits_pull -= 1;
            for (at, _) in line.match_indices("https://github.com/") {
                let url = &line[at..];
                let end = url
                    .find(|c: char| {
                        c.is_whitespace() || matches!(c, '"' | '\\' | ')' | '>' | '\'' | '`')
                    })
                    .unwrap_or(url.len());
                if url[..end].contains("/pull/") {
                    if let Some(link) = crate::session_links::parse_github_url(&url[..end]) {
                        self.facts.pulls.insert(link.key());
                    }
                }
            }
        }
        if is_output(line) {
            return;
        }
        if line.contains("gh pr create") {
            self.awaits_pull = PULL_ANSWER_LINES;
        }
        if MAKES_CHECKOUT
            .iter()
            .chain(TAKES_BRANCH)
            .any(|command| line.contains(command))
        {
            self.read_commands(&plain_text(line));
        }
    }

    fn add_branch(&mut self, branch: &str) {
        let branch = branch.trim_start_matches("refs/heads/");
        if !branch.is_empty() && !matches!(branch, "HEAD" | "main" | "master") {
            self.facts.branches.insert(branch.to_string());
        }
    }

    fn read_commands(&mut self, text: &str) {
        let mut values: HashMap<&str, String> = HashMap::new();
        let mut candidate_bases: Vec<PathBuf> = Vec::new();
        for word in text.split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(')) {
            let word = trimmed(word);
            // The first word of a command still has `{"command":"` before it.
            let assigned = word.split_once('=').map(|(name, value)| {
                let start = name
                    .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .map_or(0, |at| {
                        at + name[at..].chars().next().map_or(1, char::len_utf8)
                    });
                (&name[start..], trimmed(value))
            });
            let value = match assigned {
                Some((name, value)) if !name.is_empty() && !value.is_empty() => {
                    let value = resolved(value, &values);
                    if let Some(value) = value.clone() {
                        values.insert(name, value);
                    }
                    value
                }
                _ => resolved(word, &values),
            };
            // `cd /elsewhere && git worktree add ../x`. Defer `is_dir()` to live resolution.
            if let Some(folder) = value.map(PathBuf::from).filter(|path| path.is_absolute()) {
                if !candidate_bases.contains(&folder) {
                    candidate_bases.push(folder);
                }
            }
        }
        let mut checkout_segments = Vec::new();
        for command in MAKES_CHECKOUT {
            for words in segments(text, command) {
                if let Some(seg) = self.extract_checkout(command, &words, &values) {
                    checkout_segments.push(seg);
                }
            }
        }
        if !checkout_segments.is_empty() {
            self.facts.checkout_commands.push(RawCheckoutCommand {
                candidate_bases,
                segments: checkout_segments,
            });
        }
        for command in TAKES_BRANCH {
            for words in segments(text, command) {
                let new = words
                    .iter()
                    .position(|word| matches!(*word, "-b" | "-B" | "-c" | "-C" | "--orphan"));
                if let Some(name) = new.and_then(|at| words.get(at + 1)) {
                    match resolved(name, &values) {
                        Some(name) => self.add_branch(&name),
                        None => self.facts.branch_unsure = true,
                    }
                }
            }
        }
    }

    fn extract_checkout(
        &mut self,
        command: &str,
        words: &[&str],
        values: &HashMap<&str, String>,
    ) -> Option<RawCheckoutSegment> {
        let mut unread = false;
        let words: Vec<&str> = words
            .iter()
            .copied()
            .filter(|word| !word.starts_with('-'))
            .collect();
        // A copy's destination; its source is someone else's.
        let is_copy = command == "cp -" || command == "rsync -";
        let is_worktree_add = command == "worktree add";
        let mut candidate_folders = Vec::new();
        for word in &words[if is_copy {
            words.len().saturating_sub(1)
        } else {
            0
        }..]
        {
            let Some(word) = resolved(word, values) else {
                unread = true;
                continue;
            };
            let name = Path::new(&word)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string();
            if is_worktree_add {
                // Without -b the branch is called after the folder, or is the word itself.
                self.add_branch(&word);
                self.add_branch(&name);
            }
            if !candidate_folders.contains(&word) {
                candidate_folders.push(word.clone());
            }
            if command == "git clone" {
                // Without a folder a clone takes the repository's name.
                let repo_dir = name.trim_end_matches(".git").to_string();
                if !candidate_folders.contains(&repo_dir) {
                    candidate_folders.push(repo_dir);
                }
            }
        }
        if candidate_folders.is_empty() && !(unread && !is_copy) {
            return None;
        }
        Some(RawCheckoutSegment {
            is_worktree_add,
            is_copy,
            unread,
            candidate_folders,
        })
    }
}

impl RawTranscriptFacts {
    fn resolve(
        &self,
        from: &[PathBuf],
        shared_root: Option<&Path>,
        main_root: Option<&Path>,
    ) -> Made {
        let mut made = Made {
            folders: BTreeSet::new(),
            visited: BTreeSet::new(),
            branches: self.branches.clone(),
            pulls: self.pulls.clone(),
            unsure: self.branch_unsure,
        };
        for cwd in &self.cwds {
            let Ok(Some(root)) = git_root(Path::new(cwd)) else {
                continue;
            };
            if shared_root.is_some_and(|shared| shared == root.as_path()) {
                continue;
            }
            if is_linked_worktree(&root) {
                made.folders.insert(root);
            } else {
                made.visited.insert(root);
            }
        }
        let own_from: Vec<PathBuf> = from
            .iter()
            .filter_map(|own| std::fs::canonicalize(own).ok())
            .collect();
        for cmd in &self.checkout_commands {
            let mut bases: Vec<&Path> = from.iter().map(PathBuf::as_path).collect();
            for base in &cmd.candidate_bases {
                if base.is_dir() {
                    bases.push(base.as_path());
                }
            }
            for seg in &cmd.segments {
                let mut found = false;
                for base in &bases {
                    for folder in &seg.candidate_folders {
                        let Ok(folder) = std::fs::canonicalize(base.join(folder)) else {
                            continue;
                        };
                        let own = shared_root.is_some_and(|shared| shared == folder.as_path())
                            || own_from.iter().any(|own| own == &folder);
                        let is_one = if seg.is_worktree_add {
                            is_linked_worktree(&folder)
                        } else {
                            folder.join(".git").exists()
                        };
                        if own || !is_one {
                            continue;
                        }
                        found = true;
                        // The project's checkout and what is inside it were there before.
                        let was_there = main_root.is_some_and(|main| folder.starts_with(main))
                            && !is_linked_worktree(&folder);
                        if was_there {
                            made.visited.insert(folder);
                        } else {
                            made.folders.insert(folder);
                        }
                    }
                }
                if seg.unread && !found && !seg.is_copy {
                    made.unsure = true;
                }
            }
        }
        made
    }
}

/// The words after each `command` in `text`, up to the end of that command.
fn segments<'a>(text: &'a str, command: &str) -> Vec<Vec<&'a str>> {
    text.match_indices(command)
        .map(|(at, command)| {
            let rest = &text[at + command.len()..];
            let end = rest
                .find(|c| matches!(c, ';' | '&' | '|' | '\n'))
                .unwrap_or(rest.len());
            rest[..end]
                .split_whitespace()
                .map(trimmed)
                .filter(|word| !word.is_empty())
                .collect()
        })
        .collect()
}

fn trimmed(word: &str) -> &str {
    let outside = |c| matches!(c, '"' | '\'' | ',' | '}' | ')' | '(' | '`');
    let start = word.trim_start_matches(outside);
    let text = start.trim_end_matches(outside);
    // The brace of `${WT}` is its own.
    match text.rfind("${") {
        Some(at) if !text[at..].contains('}') && start[text.len()..].starts_with('}') => {
            &start[..text.len() + 1]
        }
        _ => text,
    }
}

/// A word with `~`, `$HOME` and the command's own variables filled in; `None` when one is unknown.
fn resolved(word: &str, values: &HashMap<&str, String>) -> Option<String> {
    let home = || std::env::var("HOME").ok();
    let mut text = match word.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", home()?),
        None => word.to_string(),
    };
    while let Some(at) = text.find('$') {
        let rest = &text[at + 1..];
        let (name, after) = match rest.strip_prefix('{') {
            Some(inner) => {
                let end = inner.find('}')?;
                (&inner[..end], &inner[end + 1..])
            }
            None => {
                let end = rest
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(rest.len());
                (&rest[..end], &rest[end..])
            }
        };
        let value = match values.get(name) {
            // One that names itself would never end.
            Some(value) if !value.contains('$') => value.clone(),
            _ if name == "HOME" => home()?,
            _ => return None,
        };
        text = format!("{}{value}{after}", &text[..at]);
    }
    Some(text)
}

/// A transcript line with its JSON escapes undone, however often they were escaped.
fn plain_text(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        while chars.next_if_eq(&'\\').is_some() {}
        match chars.next() {
            Some('n' | 'r') => text.push('\n'),
            Some('t') => text.push(' '),
            Some('"') => text.push('"'),
            // A Windows path.
            Some(other) => text.extend(['/', other]),
            None => {}
        }
    }
    text
}

/// A `git worktree`, or a submodule in one: its `.git` is a file that names the worktree. A
/// submodule of an ordinary checkout belongs to that checkout.
fn is_linked_worktree(root: &Path) -> bool {
    std::fs::read_to_string(root.join(".git"))
        .is_ok_and(|text| text.replace('\\', "/").contains("/worktrees/"))
}

/// The files `git status` lists in `folder`, or `None` when git can't say. A submodule stands for the
/// files changed in it, and for itself only when it is on a commit that is not merged.
fn uncommitted_files(folder: &Path) -> Option<Vec<String>> {
    // Version 2 starts no line with a space, which the runner would trim, and `-z` quotes no name.
    let (_, output) = run_git_probe_command_with_status(
        &folder.to_string_lossy(),
        &["status", "--porcelain=v2", "-z", "--untracked-files=all"],
    )
    .filter(|(code, _)| *code == 0)?;
    let mut files = Vec::new();
    let mut entries = output.split('\0');
    while let Some(entry) = entries.next() {
        let fields = match entry.chars().next() {
            Some('?') => 2,
            Some('1') => 9,
            Some('2') => 10,
            Some('u') => 11,
            _ => continue,
        };
        let Some(file) = entry.splitn(fields, ' ').last() else {
            continue;
        };
        let submodule = folder.join(file);
        if fields == 9
            && entry
                .split(' ')
                .nth(2)
                .is_some_and(|kind| kind.starts_with('S'))
            && submodule.join(".git").exists()
        {
            files.extend(
                uncommitted_files(&submodule)?
                    .iter()
                    .map(|inside| format!("{file}/{inside}")),
            );
            if !is_merged(&submodule.to_string_lossy(), "HEAD", true) {
                files.push(file.to_string());
            }
            continue;
        }
        files.push(file.to_string());
        if fields == 10 {
            // What a renamed file was called.
            files.extend(entries.next().map(str::to_string));
        }
    }
    files.retain(|file| !file.is_empty());
    Some(files)
}

/// The one of `files` a transcript line edits, or names in a command that writes files.
fn edits_one_of<'a>(line: &str, files: &'a [String]) -> Option<&'a str> {
    if !EDITS.iter().any(|edit| line.contains(edit)) {
        return None;
    }
    let text = plain_text(line);
    files
        .iter()
        .find(|file| {
            text.match_indices(file.as_str()).any(|(at, _)| {
                text[..at].chars().next_back().is_none_or(|before| {
                    matches!(before, '/' | ' ' | '\'' | '"' | '=' | '\n' | '`')
                })
            })
        })
        .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(folder: &Path, args: &[&str]) {
        let done = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(folder)
            .output()
            .unwrap();
        assert!(done.status.success(), "{args:?}: {done:?}");
    }

    /// A checkout whose one commit is on `origin/main`.
    fn checkout(root: &Path) -> PathBuf {
        let origin = root.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        std::fs::write(origin.join("a.txt"), "a").unwrap();
        git(&origin, &["add", "."]);
        git(&origin, &["commit", "-qm", "one"]);
        git(root, &["clone", "-q", "origin", "app"]);
        std::fs::canonicalize(root.join("app")).unwrap()
    }

    fn made(folder: &Path, lines: &[&str]) -> Made {
        let mut extractor = TranscriptExtractor::default();
        for line in lines {
            extractor.read(line);
        }
        extractor
            .facts
            .resolve(&[folder.to_path_buf()], Some(folder), None)
    }

    /// Whether a session in `folder` with this transcript left work.
    fn leaves(folder: &Path, lines: &[String]) -> bool {
        let transcript = folder.parent().unwrap().join("transcript.jsonl");
        std::fs::write(&transcript, lines.join("\n")).unwrap();
        left_work(
            &json!({
                "agentId": "claude",
                "cwd": folder,
                "runtimeSettings": { "agentName": "claude", "agentSessionPath": transcript }
            }),
            folder.to_str(),
            folder.to_str(),
        )
        .is_some()
    }

    #[test]
    fn every_uncommitted_file_is_read_with_its_whole_name() {
        let root = tempfile::tempdir().unwrap();
        let folder = checkout(root.path());
        assert_eq!(uncommitted_files(&folder), Some(vec![]));
        // One changed file is the case whose leading space the runner trims.
        std::fs::write(folder.join("a.txt"), "changed").unwrap();
        assert_eq!(uncommitted_files(&folder).unwrap(), ["a.txt"]);
        std::fs::write(folder.join("né w.txt"), "n").unwrap();
        assert_eq!(uncommitted_files(&folder).unwrap(), ["a.txt", "né w.txt"]);
        git(&folder, &["mv", "-f", "a.txt", "b.txt"]);
        let renamed = uncommitted_files(&folder).unwrap();
        assert!(renamed.contains(&"b.txt".to_string()), "{renamed:?}");
        assert_eq!(uncommitted_files(&root.path().join("nowhere")), None);
    }

    #[test]
    fn a_change_of_its_own_in_the_shared_folder_counts_and_anothers_does_not() {
        let root = tempfile::tempdir().unwrap();
        let folder = checkout(root.path());
        let edit = |file: &str| {
            format!(r#"{{"type":"tool_use","name":"Edit","input":{{"file_path":"{file}"}}}}"#)
        };
        let own = edit(&folder.join("a.txt").to_string_lossy());
        assert!(!leaves(&folder, &[own.clone()]));
        std::fs::write(folder.join("a.txt"), "changed").unwrap();
        assert!(leaves(&folder, &[own]));
        assert!(!leaves(&folder, &[edit("/elsewhere/b.txt")]));
        assert!(leaves(
            &folder,
            &[r#"{"type":"tool_use","input":{"command":"sed -i s/a/b/ a.txt"}}"#.into()]
        ));
    }

    #[test]
    fn a_checkout_is_found_however_the_command_names_it() {
        let root = tempfile::tempdir().unwrap();
        let folder = checkout(root.path());
        git(&folder, &["worktree", "add", "-q", "-b", "x", "../wt-x"]);
        let worktree = std::fs::canonicalize(root.path().join("wt-x")).unwrap();
        let path = worktree.display();
        for line in [
            format!(
                r#"{{"command":"git worktree add -b x {path} origin/main 2>&1 | tail -1\ncd q"}}"#
            ),
            format!(r#"{{"command":"WT={path}; git worktree add \"$WT\" -b x"}}"#),
            format!(r#"{{"arguments":"{{\\"cmd\\":\\"W={path}\\ngit worktree add ${{W}}\\"}}"}}"#),
            r#"{"command":"git worktree add ../wt-x"}"#.to_string(),
            format!(r#"{{"command":"cd {path} && git worktree add ../wt-x"}}"#),
            format!(r#"{{"type":"user","cwd":"{path}","message":{{}}}}"#),
        ] {
            let made = made(&folder, &[&line]);
            assert_eq!(
                made.folders.iter().collect::<Vec<_>>(),
                [&worktree],
                "{line}"
            );
            assert!(!made.unsure, "{line}");
        }
        assert!(made(&folder, &[r#"{"command":"git worktree add $ELSEWHERE"}"#]).unsure);
        // The project's own checkout named in the command is not one it made.
        let from_main = format!(
            r#"{{"command":"cd /tmp && git worktree add {}"}}"#,
            root.path().join("origin").display()
        );
        assert!(made(&folder, &[&from_main]).folders.is_empty());
        // Only quoted in what a command printed.
        let printed = format!(r#"{{"type":"tool_result","content":"git worktree add {path}"}}"#);
        assert!(made(&folder, &[&printed]).folders.is_empty());
    }

    #[test]
    fn a_worktree_whose_path_is_in_a_variable_is_found_by_its_name() {
        let root = tempfile::tempdir().unwrap();
        let folder = checkout(root.path());
        git(
            &folder,
            &["worktree", "add", "-q", "-b", "x", "../coat-photos"],
        );
        let lines = [
            r#"{"command":"git worktree add \"$WHERE\""}"#.to_string(),
            r#"{"command":"ls ../coat-photos"}"#.to_string(),
        ];
        assert!(leaves(&folder, &lines[..1]));
        assert!(!leaves(&folder, &lines));
        std::fs::write(root.path().join("coat-photos/new.txt"), "n").unwrap();
        assert!(leaves(&folder, &lines));
    }

    #[test]
    fn work_on_a_branch_counts_until_it_is_merged_also_without_its_folder() {
        let root = tempfile::tempdir().unwrap();
        let folder = checkout(root.path());
        let line = r#"{"command":"git worktree add ../wt-x -b fix/x"}"#.to_string();
        git(
            &folder,
            &["worktree", "add", "-q", "-b", "fix/x", "../wt-x"],
        );
        let worktree = root.path().join("wt-x");
        assert!(!leaves(&folder, &[line.clone()]));
        std::fs::write(worktree.join("new.txt"), "n").unwrap();
        assert!(leaves(&folder, &[line.clone()]));
        git(&worktree, &["add", "."]);
        git(&worktree, &["commit", "-qm", "two"]);
        assert!(leaves(&folder, &[line.clone()]));
        git(&folder, &["worktree", "remove", "../wt-x"]);
        assert!(leaves(&folder, &[line.clone()]));
        git(&folder, &["push", "-q", "origin", "fix/x:landed"]);
        git(&root.path().join("origin"), &["merge", "-q", "landed"]);
        git(&folder, &["fetch", "-q"]);
        assert!(!leaves(&folder, &[line]));
    }

    #[test]
    fn a_checkout_it_only_read_is_no_work() {
        let root = tempfile::tempdir().unwrap();
        let folder = checkout(root.path());
        git(&root.path().join("origin"), &["checkout", "-qb", "other"]);
        std::fs::write(root.path().join("origin/b.txt"), "b").unwrap();
        git(&root.path().join("origin"), &["add", "."]);
        git(&root.path().join("origin"), &["commit", "-qm", "two"]);
        git(&root.path().join("origin"), &["checkout", "-q", "main"]);
        git(&folder, &["fetch", "-q"]);
        git(
            &folder,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                "../look",
                "origin/other",
            ],
        );
        let look = std::fs::canonicalize(root.path().join("look")).unwrap();
        let line = r#"{"command":"git worktree add --detach ../look origin/other"}"#.to_string();
        assert!(was_only_read(&look));
        assert!(!leaves(&folder, &[line.clone()]));
        std::fs::write(look.join("c.txt"), "c").unwrap();
        assert!(leaves(&folder, &[line.clone()]));
        git(&look, &["add", "."]);
        git(&look, &["commit", "-qm", "three"]);
        assert!(!was_only_read(&look));
        assert!(leaves(&folder, &[line]));
    }

    #[test]
    fn a_pull_request_it_opened_in_another_repository_is_read_from_the_answer() {
        let folder = std::env::temp_dir();
        let made = made(
            &folder,
            &[
                r#"{"content":"see https://github.com/shop/app/pull/3"}"#,
                r#"{"command":"cd phone && gh pr create --fill"}"#,
                r#"{"type":"tool_result","content":"Creating…\nhttps://github.com/shop/phone/pull/12\n"}"#,
            ],
        );
        assert_eq!(made.pulls.len(), 1, "{:?}", made.pulls);
        assert!(made.pulls.iter().next().unwrap().contains("shop/phone#12"));
    }

    #[test]
    fn cached_transcript_re_evaluates_deleted_worktree_and_visited_clone() {
        // Part 1: merged worktree deleted after cache population must not stay stuck in cache.
        let root = tempfile::tempdir().unwrap();
        let folder = checkout(root.path());
        git(
            &folder,
            &["worktree", "add", "-q", "-b", "fix/del", "../wt-del"],
        );
        let worktree = root.path().join("wt-del");
        std::fs::write(worktree.join("new.txt"), "n").unwrap();
        git(&worktree, &["add", "."]);
        git(&worktree, &["commit", "-qm", "two"]);

        let transcript = root.path().join("cached-wt.jsonl");
        std::fs::write(
            &transcript,
            r#"{"command":"git worktree add ../wt-del -b fix/del"}"#,
        )
        .unwrap();
        let session = json!({
            "agentId": "claude",
            "cwd": folder,
            "runtimeSettings": { "agentName": "claude", "agentSessionPath": transcript }
        });

        // First call populates `scan_cache` while `wt-del` exists and is unmerged.
        assert!(left_work(&session, folder.to_str(), folder.to_str()).is_some());

        // Merge `fix/del` and remove `wt-del` WITHOUT modifying the transcript file (cache hit).
        git(&folder, &["worktree", "remove", "../wt-del"]);
        git(&folder, &["push", "-q", "origin", "fix/del:landed"]);
        git(&root.path().join("origin"), &["merge", "-q", "landed"]);
        git(&folder, &["fetch", "-q"]);
        assert_eq!(left_work(&session, folder.to_str(), folder.to_str()), None);

        // Part 2: visited checkout deleted after cache population must not fail `uncommitted_files`.
        let other = root.path().join("visited-clone");
        git(root.path(), &["clone", "-q", "origin", "visited-clone"]);
        let other_canon = std::fs::canonicalize(&other).unwrap();
        let visited_transcript = root.path().join("cached-visited.jsonl");
        std::fs::write(
            &visited_transcript,
            format!(
                r#"{{"type":"user","cwd":"{}","message":{{}}}}"#,
                other_canon.display()
            ),
        )
        .unwrap();
        let visited_session = json!({
            "agentId": "claude",
            "cwd": folder,
            "runtimeSettings": { "agentName": "claude", "agentSessionPath": visited_transcript }
        });
        assert_eq!(
            left_work(&visited_session, folder.to_str(), folder.to_str()),
            None
        );
        std::fs::remove_dir_all(&other_canon).unwrap();
        assert_eq!(
            left_work(&visited_session, folder.to_str(), folder.to_str()),
            None
        );
    }
}
