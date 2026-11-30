//! CDXC:SessionIdentity 2026-11-28 WHY:
//! Command Code's hooks do not name its session, and it picks the session id itself (`--resume <id>` only reopens one). It writes `~/.commandcode/projects/<folder>/<session id>.jsonl` with the conversation's first message; the first line (`{"type":"session","id","timestamp","cwd"}`) holds the session's own id, start time and folder. So a new Ghostex session learns its conversation from that store, the way DeepSeek Harness does (`discover_dsh_session_for_session`): the oldest conversation of this session's folder that started after the session row, that no other live session owns, and that no other live Command Code session of the same folder could have started. When two sessions could both own a file, neither takes it and the conversation stays in the terminal.
//! SEE-ALSO: server/src/session_chat_decode_commandcode.rs decodes the file.

use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

/// How long `commandcode` may take to start after its session row is created.
const COMMANDCODE_STARTUP_MS: i64 = 60_000;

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

struct CommandCodeHeader {
    id: String,
    started_ms: i64,
    cwd: Option<String>,
}

fn read_header(path: &Path) -> Option<CommandCodeHeader> {
    let mut line = String::new();
    BufReader::new(fs::File::open(path).ok()?)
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

/// The transcript of `id`: `supplied` when it is that session's file, else the newest file named
/// `<id>.jsonl` in any project folder of the store.
pub(crate) fn resolve_commandcode_chat_transcript_path(
    id: &str,
    supplied: Option<&Path>,
) -> Option<PathBuf> {
    if !is_safe_commandcode_session_id(id) {
        return None;
    }
    let file_name = format!("{id}.jsonl");
    if let Some(path) = supplied.filter(|path| {
        path.file_name().and_then(|name| name.to_str()) == Some(file_name.as_str())
            && path.is_file()
    }) {
        return Some(path.to_path_buf());
    }
    fs::read_dir(projects_root())
        .ok()?
        .flatten()
        .map(|project| project.path().join(&file_name))
        .filter(|path| path.is_file())
        .max_by_key(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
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

/// Who owns which conversation is decided against every live session, read here: a caller often
/// holds only the one row it is repairing, and with that alone a session could take a file
/// another live session already has. The sessions are read only when the store holds a file this
/// session could have started.
pub(crate) fn discover_commandcode_session_for_session(
    repository: &crate::domain::DomainRepository<'_>,
    session: &Value,
) -> Option<(String, PathBuf)> {
    let (cwd, created_ms) =
        crate::session_chat_freebuff::freebuff_session_context(repository, session)?;
    let root = projects_root();
    discover_commandcode_session(&root, &cwd, created_ms, &[], &[])?;
    let sessions = repository.list_presentation_sessions().ok()?;
    let key = |row: &Value| (row.get("projectId").cloned(), row.get("sessionId").cloned());
    let mut claimed = Vec::new();
    let mut rivals = Vec::new();
    for other in &sessions {
        if key(other) == key(session) || !crate::agents::is_active_identity_owner(other) {
            continue;
        }
        let bound = crate::presentation::util::read_runtime_text(other, "agentSessionId");
        if other.get("agentId").and_then(Value::as_str) == Some("command-code") {
            if let Some((other_cwd, other_ms)) =
                crate::session_chat_freebuff::freebuff_session_context(repository, other)
            {
                if same_folder(&other_cwd, &cwd) {
                    rivals.push((other_ms, bound.is_some()));
                }
            }
        }
        claimed.extend(bound);
    }
    discover_commandcode_session(&root, &cwd, created_ms, &rivals, &claimed)
}

/// `rivals` are the other live Command Code sessions of the same folder: (created at, has a file).
fn discover_commandcode_session(
    root: &Path,
    cwd: &Path,
    since_ms: i64,
    rivals: &[(i64, bool)],
    claimed: &[String],
) -> Option<(String, PathBuf)> {
    let cwd_text = cwd.to_str()?;
    // macOS reports some folders through a symlink (`/tmp` is `/private/tmp`); the store keys the
    // folder the way the process saw it.
    let canonical = fs::canonicalize(cwd)
        .ok()
        .and_then(|path| path.to_str().map(str::to_string));
    let mut keys = vec![cwd_text.to_string()];
    keys.extend(canonical.filter(|path| path != cwd_text));
    // The session row is created a moment before the CLI starts its session.
    let could_start = |created_ms: i64, started: i64| created_ms <= started + 2_000;
    let mut folders: Vec<String> = keys
        .iter()
        .map(|key| commandcode_project_key(key))
        .collect();
    folders.dedup();
    folders
        .iter()
        .filter_map(|folder| fs::read_dir(root.join(folder)).ok())
        .flat_map(|entries| entries.flatten())
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            let stem = name.strip_suffix(".jsonl")?;
            if stem.contains('.') {
                // `<id>.checkpoints.jsonl` and other side files.
                return None;
            }
            let header = read_header(&path)?;
            let same_folder = header
                .cwd
                .as_deref()
                .is_some_and(|header_cwd| keys.iter().any(|key| key == header_cwd));
            let started = header.started_ms;
            let contested = rivals.iter().any(|&(rival_ms, rival_bound)| {
                could_start(rival_ms, started)
                    && (rival_ms > since_ms
                        || (!rival_bound && rival_ms + COMMANDCODE_STARTUP_MS >= started))
            });
            (header.id == stem
                && is_safe_commandcode_session_id(&header.id)
                && same_folder
                && could_start(since_ms, started)
                && !contested
                && !claimed.contains(&header.id))
            .then_some((started, header.id, path))
        })
        .min()
        .map(|(_, id, path)| (id, path))
}
