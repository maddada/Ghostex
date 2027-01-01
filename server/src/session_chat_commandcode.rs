//! CDXC:SessionIdentity 2026-11-30 WHY:
//! Command Code picks its conversation id itself (`--resume <id>` only reopens one) and writes `~/.commandcode/projects/<folder>/<id>.jsonl` with the conversation's first reply; the first line (`{"type":"session","id","timestamp","cwd"}`) holds the id, the time the CLI opened the conversation and the folder. Its hooks name the conversation (`session_id`, `transcript_path`), and that report is what binds a session and moves it after `/clear`. Until the first hook lands (or without hooks) a session with no conversation learns it from the store, and only from evidence about its own CLI: a conversation of its folder that began while this session's own Command Code process was starting (a window around the process's start, not the session row's: a woken or reloaded session starts a new process), that no live session owns, and that no other live Command Code session of the folder could have begun, either as it started or by `/clear` (a session that has a conversation counts until it writes to it again). One candidate binds; with none or several the conversation stays in the terminal until a hook names it. This supersedes the 2026-11-28 version, which measured from the session row and so gave a woken session's conversation, or one begun by `/clear`, to a newer idle session.
//! Conversation files are read only inside `~/.commandcode/projects` after symlinks are resolved, and only when they are regular files: a stored path or a link that leads elsewhere, a pipe or a device is not opened.
//! SEE-ALSO: server/src/session_chat_decode_commandcode.rs decodes the file.

use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

/// How long after its process starts `commandcode` may take to open its first conversation.
const COMMANDCODE_START_WINDOW_MS: i64 = 60_000;
/// Process start times are whole seconds, and two clocks are compared.
const COMMANDCODE_CLOCK_SLACK_MS: i64 = 2_000;
/// The header line is a few hundred bytes; a longer first line is not a conversation file.
const COMMANDCODE_HEADER_LIMIT_BYTES: u64 = 64 * 1024;

fn projects_root() -> PathBuf {
    crate::resume_lookup::home_dir()
        .join(".commandcode")
        .join("projects")
}

/// Session ids are UUIDs; anything else is refused before it names a file.
pub(crate) fn is_safe_commandcode_session_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The store's folder name for a project path: lower-cased, every run of characters other than
/// `a-z0-9` becomes one `-`, without a leading or trailing `-` (`/Users/me/Work/my_app` is
/// `users-me-work-my-app`). Different folders can share a name, so the file's own `cwd` decides.
pub(crate) fn commandcode_project_key(cwd: &str) -> String {
    let mut key = String::with_capacity(cwd.len());
    for c in cwd.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            key.push(c);
        } else if !key.is_empty() && !key.ends_with('-') {
            key.push('-');
        }
    }
    key.trim_end_matches('-').to_string()
}

/// `path` with its symlinks resolved, when that is a regular file inside `root` (also resolved).
fn confined_conversation_file(root: &Path, path: &Path) -> Option<PathBuf> {
    let root = fs::canonicalize(root).ok()?;
    let resolved = fs::canonicalize(path).ok()?;
    (resolved.starts_with(&root) && fs::symlink_metadata(&resolved).ok()?.is_file())
        .then_some(resolved)
}

/// Opens a conversation file for reading without waiting on it and without following a link:
/// a pipe or a device with a conversation's name would otherwise hold the reader.
fn open_regular_file(path: &Path) -> Option<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let file = options.open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

struct CommandCodeHeader {
    id: String,
    started_ms: i64,
    cwd: Option<String>,
}

fn read_header(path: &Path) -> Option<CommandCodeHeader> {
    let mut line = String::new();
    BufReader::new(open_regular_file(path)?.take(COMMANDCODE_HEADER_LIMIT_BYTES))
        .read_line(&mut line)
        .ok()?;
    let record: Value = serde_json::from_str(line.trim()).ok()?;
    if record.get("type").and_then(Value::as_str) != Some("session") {
        return None;
    }
    Some(CommandCodeHeader {
        id: record.get("id")?.as_str()?.to_string(),
        started_ms: record
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(crate::session_status::parse_iso_ms)?,
        cwd: record
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// The transcript of `id`: `supplied` when it is that conversation's file in the store, else the
/// newest file named `<id>.jsonl` in any project folder of the store.
pub(crate) fn resolve_commandcode_chat_transcript_path(
    id: &str,
    supplied: Option<&Path>,
) -> Option<PathBuf> {
    resolve_transcript_in(&projects_root(), id, supplied)
}

fn resolve_transcript_in(root: &Path, id: &str, supplied: Option<&Path>) -> Option<PathBuf> {
    if !is_safe_commandcode_session_id(id) {
        return None;
    }
    let file_name = format!("{id}.jsonl");
    if let Some(path) = supplied
        .filter(|path| path.file_name().and_then(|name| name.to_str()) == Some(file_name.as_str()))
        .and_then(|path| confined_conversation_file(root, path))
    {
        return Some(path);
    }
    fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|project| confined_conversation_file(root, &project.path().join(&file_name)))
        .max_by_key(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
}

/// Whether a session's stored conversation id is one discovery may replace: none, or one that
/// can never name a conversation file.
pub(crate) fn commandcode_session_is_unbound(session: &Value) -> bool {
    crate::presentation::util::read_runtime_text(session, "agentSessionId")
        .is_none_or(|id| !is_safe_commandcode_session_id(&id))
}

/// Whether two session folders are the same directory, whichever way each is spelled (macOS
/// reports `/tmp` as `/private/tmp`).
fn same_folder(left: &Path, right: &Path) -> bool {
    left == right
        || matches!(
            (fs::canonicalize(left), fs::canonicalize(right)),
            (Ok(left), Ok(right)) if left == right
        )
}

fn modified_ms(path: &Path) -> Option<i64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    i64::try_from(
        modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()
}

/// Another live Command Code session of the same folder, as far as it could begin a conversation.
#[derive(Clone, Copy, Debug)]
struct Peer {
    /// When its Command Code process started (its session row's creation while the process has
    /// not been seen yet).
    cli_started_ms: i64,
    /// The last write to the conversation it has, when it has one.
    conversation_written_ms: Option<i64>,
}

/// A conversation that began at `started_ms` is one the CLI opened as it started at
/// `cli_started_ms`.
fn began_with_cli(cli_started_ms: i64, started_ms: i64) -> bool {
    cli_started_ms - COMMANDCODE_CLOCK_SLACK_MS <= started_ms
        && started_ms <= cli_started_ms + COMMANDCODE_START_WINDOW_MS
}

/// Whether `peer` could have begun a conversation at `started_ms`: as its CLI started, or, when it
/// has a conversation, by `/clear` at any time since, unless it wrote to its own conversation after
/// that moment (a session that cleared never writes to the old conversation again).
fn peer_could_have_begun(peer: &Peer, started_ms: i64) -> bool {
    match peer.conversation_written_ms {
        None => began_with_cli(peer.cli_started_ms, started_ms),
        Some(written_ms) => {
            peer.cli_started_ms - COMMANDCODE_CLOCK_SLACK_MS <= started_ms
                && written_ms <= started_ms + COMMANDCODE_CLOCK_SLACK_MS
        }
    }
}

/// `process_id` is the session's own running Command Code process, as the process scan saw it.
pub(crate) fn discover_commandcode_session_for_session(
    repository: &crate::domain::DomainRepository<'_>,
    session: &Value,
    process_id: i64,
) -> Option<(String, PathBuf)> {
    let (cwd, _) = crate::session_chat_freebuff::freebuff_session_context(repository, session)?;
    let cli_started_ms = crate::session_chat_fleet_process::process_started_at(process_id).ok()?;
    let root = projects_root();
    // Nothing in the store began with this session's CLI: every other session need not be read.
    if !has_commandcode_candidate(&root, &cwd, cli_started_ms) {
        return None;
    }
    // Who owns what is decided against every live session, never the few rows a caller holds.
    let sessions = repository.list_sessions_excluding_stopped(None).ok()?;
    let key = |row: &Value| (row.get("projectId").cloned(), row.get("sessionId").cloned());
    let mut claimed = Vec::new();
    let mut rivals: Vec<(&Value, i64, Option<String>, bool)> = Vec::new();
    for other in &sessions {
        if key(other) == key(session) || !crate::agents::is_active_identity_owner(other) {
            continue;
        }
        let bound = crate::presentation::util::read_runtime_text(other, "agentSessionId");
        let is_commandcode_row =
            other.get("agentId").and_then(Value::as_str) == Some("command-code");
        let has_zmx_name = other
            .get("zmxName")
            .and_then(Value::as_str)
            .is_some_and(|name| !name.is_empty());
        if is_commandcode_row || has_zmx_name {
            if let Some((other_cwd, other_created_ms)) =
                crate::session_chat_freebuff::freebuff_session_context(repository, other)
            {
                if same_folder(&other_cwd, &cwd) {
                    rivals.push((other, other_created_ms, bound.clone(), is_commandcode_row));
                }
            }
        }
        claimed.extend(bound);
    }
    let names: Vec<String> = rivals
        .iter()
        .filter_map(|(row, ..)| row.get("zmxName")?.as_str().map(str::to_string))
        .collect();
    // Without a fresh read of the other sessions' processes nobody can say what they could have
    // begun: bind nothing. Avoid the cached probe here because an existing rival daemon can appear
    // in a stale snapshot without its newly spawned Command Code child and falsely rule it out.
    let home_dir = crate::resume_lookup::home_dir();
    let processes = match names.as_slice() {
        [] => std::collections::HashMap::new(),
        [only] => {
            let mut map = std::collections::HashMap::new();
            if let Some(identity) =
                crate::zmx::read_proven_zmx_session_process_identity(only, &home_dir).ok()?
            {
                map.insert(only.clone(), identity);
            }
            map
        }
        many => crate::zmx::read_zmx_session_process_identities(many, &home_dir).ok()?,
    };
    let peers: Vec<Peer> = rivals
        .iter()
        .filter_map(|(row, created_ms, bound, is_commandcode_row)| {
            let cli = row
                .get("zmxName")
                .and_then(Value::as_str)
                .and_then(|name| processes.get(name))
                .filter(|identity| identity.agent_id.as_deref() == Some("command-code"))
                .map(|identity| {
                    identity
                        .process_id
                        .and_then(|pid| {
                            crate::session_chat_fleet_process::process_started_at(pid).ok()
                        })
                        .unwrap_or(*created_ms)
                });
            let conversation_written_ms = bound.as_deref().and_then(|id| {
                let supplied =
                    crate::presentation::util::read_runtime_text(row, "agentSessionPath")
                        .map(PathBuf::from);
                modified_ms(&resolve_transcript_in(&root, id, supplied.as_deref())?)
            });
            match (cli, conversation_written_ms) {
                (Some(cli_started_ms), _) => Some(Peer {
                    cli_started_ms,
                    conversation_written_ms,
                }),
                // Its process has not been seen yet: a session just created is about to start one.
                (None, None) if *is_commandcode_row => Some(Peer {
                    cli_started_ms: *created_ms,
                    conversation_written_ms: None,
                }),
                // No Command Code runs in it now, so it begins nothing.
                (None, _) => None,
            }
        })
        .collect();
    discover_commandcode_session(&root, &cwd, cli_started_ms, &peers, &claimed)
}

fn candidate_folders_for(root: &Path, cwd: &Path) -> Vec<PathBuf> {
    let mut keys = Vec::new();
    if let Some(cwd_text) = cwd.to_str() {
        keys.push(cwd_text.to_string());
    }
    if let Some(canonical) = fs::canonicalize(cwd)
        .ok()
        .and_then(|path| path.to_str().map(str::to_string))
    {
        if !keys.iter().any(|key| key == &canonical) {
            keys.push(canonical);
        }
    }
    let mut folders: Vec<String> = keys
        .iter()
        .map(|key| commandcode_project_key(key))
        .collect();
    folders.dedup();
    folders
        .into_iter()
        .map(|folder| root.join(folder))
        .collect()
}

fn collect_candidates_in_folders(
    root: &Path,
    cwd: &Path,
    cli_started_ms: i64,
    peers: &[Peer],
    claimed: &[String],
    folders: &[PathBuf],
    limit: usize,
) -> Vec<(String, PathBuf)> {
    folders
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flat_map(|entries| entries.flatten())
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            let stem = name.strip_suffix(".jsonl")?;
            if stem.contains('.') {
                // `<id>.checkpoints.jsonl` and other side files.
                return None;
            }
            let path = confined_conversation_file(root, &path)?;
            let header = read_header(&path)?;
            let matches_folder = header
                .cwd
                .as_deref()
                .is_some_and(|header_cwd| same_folder(Path::new(header_cwd), cwd));
            (header.id == stem
                && is_safe_commandcode_session_id(&header.id)
                && matches_folder
                && began_with_cli(cli_started_ms, header.started_ms)
                && !peers
                    .iter()
                    .any(|peer| peer_could_have_begun(peer, header.started_ms))
                && !claimed.contains(&header.id))
            .then_some((header.id, path))
        })
        .take(limit)
        .collect()
}

fn collect_commandcode_candidates(
    root: &Path,
    cwd: &Path,
    cli_started_ms: i64,
    peers: &[Peer],
    claimed: &[String],
    limit: usize,
) -> Vec<(String, PathBuf)> {
    let direct = candidate_folders_for(root, cwd);
    let found =
        collect_candidates_in_folders(root, cwd, cli_started_ms, peers, claimed, &direct, limit);
    if !found.is_empty() {
        return found;
    }
    // A conversation started through a symlink alias (e.g. `/tmp/work` when the session records
    // `/private/tmp/work`) lives under that alias's store key; fall back to scanning other store
    // folders and matching canonical folder identity.
    let other_folders: Vec<PathBuf> = fs::read_dir(root)
        .ok()
        .into_iter()
        .flat_map(|entries| entries.flatten())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && !direct.iter().any(|checked| checked == path))
        .collect();
    collect_candidates_in_folders(
        root,
        cwd,
        cli_started_ms,
        peers,
        claimed,
        &other_folders,
        limit,
    )
}

fn has_commandcode_candidate(root: &Path, cwd: &Path, cli_started_ms: i64) -> bool {
    !collect_commandcode_candidates(root, cwd, cli_started_ms, &[], &[], 1).is_empty()
}

fn discover_commandcode_session(
    root: &Path,
    cwd: &Path,
    cli_started_ms: i64,
    peers: &[Peer],
    claimed: &[String],
) -> Option<(String, PathBuf)> {
    let mut found = collect_commandcode_candidates(root, cwd, cli_started_ms, peers, claimed, 2);
    // Two conversations that both fit are not told apart here.
    (found.len() == 1).then(|| found.remove(0))
}
