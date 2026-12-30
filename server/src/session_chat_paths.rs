use std::fs::{self, File};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::resume_lookup::{expand_home, home_dir};
use crate::session_chat::*;

/// Hook-supplied `agentSessionPath` wins when it points at an existing .jsonl
/// file; otherwise fall back to the per-agent session-id search. Grok's hooks
/// report `updates.jsonl`, which is exactly the file chat follows
/// (`CDXC:AgentProviders`), so every agent's supplied path is taken
/// as-is now.
pub fn resolve_session_chat_transcript_path(
    agent: SessionChatTranscriptAgent,
    agent_session_id: Option<&str>,
    agent_session_path: Option<&str>,
) -> Option<PathBuf> {
    resolve_session_chat_transcript_path_with(agent, agent_session_id, agent_session_path, true)
}

/// [`resolve_session_chat_transcript_path`] without asking OpenCode's service over HTTP: only
/// mirror files already written on disk count. For callers that hold a database write lock after
/// refreshing ahead of it.
pub fn resolve_session_chat_transcript_path_local(
    agent: SessionChatTranscriptAgent,
    agent_session_id: Option<&str>,
    agent_session_path: Option<&str>,
) -> Option<PathBuf> {
    resolve_session_chat_transcript_path_with(agent, agent_session_id, agent_session_path, false)
}

fn resolve_session_chat_transcript_path_with(
    agent: SessionChatTranscriptAgent,
    agent_session_id: Option<&str>,
    agent_session_path: Option<&str>,
    refresh_opencode: bool,
) -> Option<PathBuf> {
    let supplied_path = agent_session_path
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(expand_home);
    if agent == SessionChatTranscriptAgent::OpenCode {
        if let Some(ref path) = supplied_path {
            if crate::acp::driver_opencode::is_mirror_path(path) && path.is_file() {
                return Some(path.clone());
            }
        }
        let sid = agent_session_id?;
        let resolved = if refresh_opencode {
            crate::session_chat_opencode::resolve_transcript(sid)
        } else {
            crate::session_chat_opencode::existing_transcript(sid)
        };
        if let Some(path) = resolved {
            return Some(path);
        }
        if crate::session_chat_opencode::safe_id(sid) {
            let native_mirror = crate::acp::driver_opencode::mirror_path(sid);
            if native_mirror.is_file() {
                return Some(native_mirror);
            }
        }
        return None;
    }
    if agent == SessionChatTranscriptAgent::Zcode {
        return crate::session_chat_zcode::resolve_zcode_chat_transcript_path(
            agent_session_id?,
            supplied_path.as_deref(),
        );
    }
    if agent == SessionChatTranscriptAgent::Freebuff {
        return crate::session_chat_freebuff::resolve_freebuff_chat_transcript_path(
            agent_session_id?,
            supplied_path.as_deref(),
        );
    }
    if agent == SessionChatTranscriptAgent::Dsh {
        return crate::session_chat_dsh::resolve_dsh_session_transcript_path(
            agent_session_id?,
            supplied_path.as_deref(),
        );
    }
    if agent == SessionChatTranscriptAgent::CommandCode {
        return crate::session_chat_commandcode::resolve_commandcode_chat_transcript_path(
            agent_session_id?,
            supplied_path.as_deref(),
        );
    }
    if agent == SessionChatTranscriptAgent::Cursor {
        // Cursor's chat is read through a mirror that splices the store's
        // thinking into the raw jsonl, whichever way the raw file was named.
        return crate::session_chat_cursor_mirror::resolve_cursor_chat_transcript_path(
            agent_session_id,
            supplied_path.as_deref(),
        );
    }
    if agent == SessionChatTranscriptAgent::Empryo {
        // Empryo's hooks name its raw session log; chat reads the mirror that splits each turn
        // record into rows instead (`CDXC:SessionChat`).
        return crate::session_chat_empryo_mirror::resolve_empryo_chat_transcript_path(
            agent_session_id,
            supplied_path.as_deref(),
        );
    }
    if agent == SessionChatTranscriptAgent::Antigravity {
        // Antigravity's hooks name its raw step log, which is a .jsonl the
        // fast path below would tail as-is; chat reads the mirror that splits
        // each step into rows instead (`CDXC:AgentProviders`).
        return crate::session_chat_antigravity_mirror::resolve_antigravity_chat_transcript_path(
            agent_session_id,
            supplied_path.as_deref(),
        );
    }
    if let Some(expanded) = supplied_path {
        if agent == SessionChatTranscriptAgent::Codex {
            let id = agent_session_id
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .or_else(|| crate::agent_transcripts::codex_lookup::saved_identity(&expanded))?;
            return crate::agent_transcripts::codex_lookup::from_saved_path(&id, &expanded);
        }
        // CDXC:AgentScreenDetection 2026-09-15 WHY:
        // Claude's startup hook names its future transcript before the first prompt creates it. Searching every account's history for that same id on each screen probe delayed the model pills even after the terminal was ready.
        if agent == SessionChatTranscriptAgent::Claude
            && expanded.extension().and_then(|value| value.to_str()) == Some("jsonl")
            && expanded.file_stem().and_then(|value| value.to_str())
                == agent_session_id.map(str::trim)
            && expanded.parent().is_some_and(Path::is_dir)
        {
            return expanded.is_file().then_some(expanded);
        }
        if expanded
            .extension()
            .and_then(|extension| extension.to_str())
            == Some("jsonl")
            && expanded.is_file()
        {
            return Some(expanded);
        }
    }
    let session_id = agent_session_id
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    match agent {
        SessionChatTranscriptAgent::Antigravity => {
            crate::session_chat_antigravity_mirror::resolve_antigravity_chat_transcript_path(
                Some(session_id),
                None,
            )
        }
        SessionChatTranscriptAgent::Claude => find_claude_chat_transcript(session_id),
        SessionChatTranscriptAgent::Codex => {
            crate::agent_transcripts::codex_lookup::in_current_home(session_id)
        }
        SessionChatTranscriptAgent::Cursor => {
            crate::session_chat_cursor_mirror::resolve_cursor_chat_transcript_path(
                Some(session_id),
                None,
            )
        }
        SessionChatTranscriptAgent::Copilot => find_copilot_events_log(session_id),
        SessionChatTranscriptAgent::Grok => find_grok_session_update_log(session_id),
        SessionChatTranscriptAgent::Hermes => {
            crate::session_chat_hermes::resolve_hermes_chat_transcript_path(session_id)
        }
        SessionChatTranscriptAgent::Pi => find_pi_family_chat_transcript(session_id),
        SessionChatTranscriptAgent::CommandCode
        | SessionChatTranscriptAgent::Empryo
        | SessionChatTranscriptAgent::Zcode
        | SessionChatTranscriptAgent::Freebuff
        | SessionChatTranscriptAgent::Dsh => None,
        SessionChatTranscriptAgent::Acp => {
            crate::acp::acp_mirror::mirror_path(session_id).filter(|path| path.is_file())
        }
        SessionChatTranscriptAgent::OpenCode => None,
        SessionChatTranscriptAgent::Muse => {
            crate::acp::driver_muse::mirror::is_safe_session_id(session_id)
                .then(|| crate::acp::driver_muse::mirror::mirror_path(session_id))
                .filter(|path| path.is_file())
        }
    }
}

pub(crate) fn find_cursor_chat_transcript(session_id: &str) -> Option<PathBuf> {
    let projects_dir = home_dir().join(".cursor/projects");
    let project_dirs = fs::read_dir(projects_dir).ok()?;
    let file_name = format!("{session_id}.jsonl");
    for project_dir in project_dirs.flatten() {
        let candidate = project_dir
            .path()
            .join("agent-transcripts")
            .join(session_id)
            .join(&file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Copilot keeps each session in `session-state/<id>/events.jsonl` under its home
/// (`$COPILOT_HOME`, else `~/.copilot`).
fn find_copilot_events_log(session_id: &str) -> Option<PathBuf> {
    if session_id.contains(['/', '\\']) || session_id.starts_with('.') {
        return None;
    }
    let candidate = configured_agent_directory("COPILOT_HOME", ".copilot")
        .join("session-state")
        .join(session_id)
        .join("events.jsonl");
    candidate.is_file().then_some(candidate)
}

pub(crate) fn configured_agent_directory(env_key: &str, fallback: &str) -> PathBuf {
    std::env::var(env_key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(|value| expand_home(&value))
        .unwrap_or_else(|| home_dir().join(fallback))
}

pub(crate) fn find_pi_family_chat_transcript(session_id: &str) -> Option<PathBuf> {
    let pi_agent_dir = configured_agent_directory("PI_CODING_AGENT_DIR", ".pi/agent");
    let omp_agent_dir = std::env::var("PI_CONFIG_DIR")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(|value| expand_home(&value).join("agent"))
        .unwrap_or_else(|| home_dir().join(".omp/agent"));
    let mut candidates = Vec::new();
    for agent_dir in [pi_agent_dir, omp_agent_dir] {
        collect_pi_family_transcript_candidates(&agent_dir, session_id, &mut candidates);
    }
    candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.1));
    candidates.into_iter().next().map(|(path, _)| path)
}

fn collect_pi_family_transcript_candidates(
    agent_dir: &Path,
    session_id: &str,
    candidates: &mut Vec<(PathBuf, std::time::SystemTime)>,
) {
    let suffix = format!("_{session_id}.jsonl");
    let mut collect_file = |path: PathBuf| {
        let file_name_matches = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == format!("{session_id}.jsonl") || name.ends_with(&suffix));
        if !file_name_matches {
            return;
        }
        let Ok(metadata) = fs::metadata(&path) else {
            return;
        };
        if metadata.is_file() {
            candidates.push((
                path,
                metadata
                    .modified()
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH),
            ));
        }
    };
    if let Ok(legacy_entries) = fs::read_dir(agent_dir) {
        for entry in legacy_entries.flatten() {
            collect_file(entry.path());
        }
    }
    let sessions_dir = agent_dir.join("sessions");
    let Ok(project_dirs) = fs::read_dir(sessions_dir) else {
        return;
    };
    for project_dir in project_dirs.flatten() {
        let path = project_dir.path();
        if path.is_file() {
            collect_file(path);
            continue;
        }
        let Ok(files) = fs::read_dir(path) else {
            continue;
        };
        for file in files.flatten() {
            collect_file(file.path());
        }
    }
}

/*
Claude filename stems are the camelCase `sessionId`, but hooks report the
snake_case `session_id`, and the two diverge on resumed/forked files
(transcript-format spec §1.1). Try the filename first; when it misses, scan
recent project transcripts for the hook id embedded in their records.
*/
fn find_claude_chat_transcript(session_id: &str) -> Option<PathBuf> {
    if let Some(path) = crate::agent_transcripts::find_claude_transcript(session_id) {
        return Some(path);
    }
    find_claude_transcript_by_embedded_session_id(session_id)
}

const CLAUDE_EMBEDDED_ID_SCAN_FILE_LIMIT: usize = 50;
pub(crate) const CLAUDE_EMBEDDED_ID_SCAN_HEAD_BYTES: u64 = 256 * 1024;
/// When `roots_stamp` (directory mtimes of `~/.claude/projects` and all project subfolders) is
/// unchanged, no new transcript file was created, so negative lookups stay valid much longer while
/// invalidating immediately the moment a new file appears in any project directory.
const CLAUDE_EMBEDDED_ID_NEGATIVE_CACHE_TTL: std::time::Duration =
    std::time::Duration::from_secs(120);
const CLAUDE_EMBEDDED_ID_CACHE_MAX_ENTRIES: usize = 1024;

struct CachedEmbeddedLookup {
    checked_at: std::time::Instant,
    roots_stamp: u64,
    path: Option<PathBuf>,
}

fn claude_embedded_lookup_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, CachedEmbeddedLookup>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, CachedEmbeddedLookup>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Fingerprint of the Claude project roots and their project subfolders' modification times.
/// Appending to existing transcripts does not change a folder's mtime, whereas creating a new
/// transcript file does, so negative lookups stay cached during steady turns and invalidate as
/// soon as a new file appears.
fn claude_project_roots_stamp(roots: &[PathBuf]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for root in roots {
        root.hash(&mut hasher);
        if let Ok(meta) = fs::metadata(root) {
            if let Ok(modified) = meta.modified() {
                if let Ok(elapsed) = modified.duration_since(std::time::UNIX_EPOCH) {
                    elapsed.as_nanos().hash(&mut hasher);
                }
            }
        }
        if let Ok(project_dirs) = fs::read_dir(root) {
            for project_dir in project_dirs.flatten() {
                let path = project_dir.path();
                path.hash(&mut hasher);
                if let Ok(meta) = project_dir.metadata() {
                    if let Ok(modified) = meta.modified() {
                        if let Ok(elapsed) = modified.duration_since(std::time::UNIX_EPOCH) {
                            elapsed.as_nanos().hash(&mut hasher);
                        }
                    }
                }
            }
        }
    }
    hasher.finish()
}

fn find_claude_transcript_by_embedded_session_id(session_id: &str) -> Option<PathBuf> {
    // Check positive hits before walking all project roots for `roots_stamp`: an existing file on
    // disk costs one `stat()` instead of enumerating ~1,000 project subdirectories.
    if !cfg!(test) {
        if let Ok(cache) = claude_embedded_lookup_cache().lock() {
            if let Some(entry) = cache.get(session_id) {
                if let Some(path) = entry.path.as_ref().filter(|path| path.is_file()) {
                    return Some(path.clone());
                }
            }
        }
    }
    let roots = crate::agent_transcripts::claude_project_roots();
    let roots_stamp = claude_project_roots_stamp(&roots);
    if !cfg!(test) {
        if let Ok(cache) = claude_embedded_lookup_cache().lock() {
            if let Some(entry) = cache.get(session_id) {
                match &entry.path {
                    Some(path) if path.is_file() => return Some(path.clone()),
                    None if entry.roots_stamp == roots_stamp
                        && entry.checked_at.elapsed() < CLAUDE_EMBEDDED_ID_NEGATIVE_CACHE_TTL =>
                    {
                        return None;
                    }
                    _ => {}
                }
            }
        }
    }
    let mut candidates: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();
    for root in &roots {
        let Ok(project_dirs) = fs::read_dir(root) else {
            continue;
        };
        for project_dir in project_dirs.flatten() {
            let Ok(files) = fs::read_dir(project_dir.path()) else {
                continue;
            };
            for file in files.flatten() {
                let path = file.path();
                if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl") {
                    continue;
                }
                let Ok(metadata) = file.metadata() else {
                    continue;
                };
                if !metadata.is_file() {
                    continue;
                }
                let modified = metadata
                    .modified()
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                candidates.push((path, modified));
            }
        }
    }
    candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.1));
    let mut found = None;
    for (path, _) in candidates
        .into_iter()
        .take(CLAUDE_EMBEDDED_ID_SCAN_FILE_LIMIT)
    {
        if head_declares_session_id(&path, session_id) {
            found = Some(path);
            break;
        }
    }
    if !cfg!(test) {
        if let Ok(mut cache) = claude_embedded_lookup_cache().lock() {
            if cache.len() >= CLAUDE_EMBEDDED_ID_CACHE_MAX_ENTRIES {
                cache.retain(|_, entry| {
                    entry.path.is_some()
                        || entry.checked_at.elapsed() < CLAUDE_EMBEDDED_ID_NEGATIVE_CACHE_TTL
                });
                if cache.len() >= CLAUDE_EMBEDDED_ID_CACHE_MAX_ENTRIES {
                    cache.clear();
                }
            }
            cache.insert(
                session_id.to_string(),
                CachedEmbeddedLookup {
                    checked_at: std::time::Instant::now(),
                    roots_stamp,
                    path: found.clone(),
                },
            );
        }
    }
    found
}

/// Sub-agent transcripts (`agent-<hash>.jsonl`) record the PARENT session's id
/// in every row, so they match an embedded-id scan for the main session and are
/// usually the newest file in the directory. They are never the session's own
/// transcript.
pub(crate) fn is_claude_sidechain_transcript_name(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.starts_with("agent-"))
}

/*
CDXC:SessionChat 2026-08-01:
The scan used to accept any file whose first 256KiB merely CONTAINED the literal
`"session_id":"<id>"`. Transcripts quote each other constantly (orchestrator
prompts, hook payloads, tool results), so an unrelated transcript could be
adopted and the chat would then tail a completely different conversation. The id
must now be the value of a record's OWN top-level `sessionId`/`session_id`
field, sidechain files are rejected outright, and rows flagged `isSidechain` do
not count.
*/
/// Bounded head read that never hands back a torn final line.
pub(crate) fn read_transcript_head_complete_lines(
    path: &Path,
    head_limit_bytes: u64,
) -> Option<String> {
    let file = File::open(path).ok()?;
    let head_length = file
        .metadata()
        .map(|metadata| metadata.len().min(head_limit_bytes))
        .unwrap_or(0) as usize;
    if head_length == 0 {
        return None;
    }
    let mut buffer = vec![0u8; head_length];
    read_exact_at(&file, &mut buffer, 0).ok()?;
    let head = String::from_utf8_lossy(&buffer);
    // The last line of a truncated head is very likely partial: never parse it.
    match head.rfind('\n') {
        Some(end) => Some(head[..end].to_string()),
        None if (head_length as u64) < head_limit_bytes => Some(head.into_owned()),
        None => None,
    }
}

pub(crate) fn head_declares_session_id(path: &Path, session_id: &str) -> bool {
    if is_claude_sidechain_transcript_name(path) {
        return false;
    }
    let Some(complete_head) =
        read_transcript_head_complete_lines(path, CLAUDE_EMBEDDED_ID_SCAN_HEAD_BYTES)
    else {
        return false;
    };
    for line in complete_head.lines() {
        let Some(record) = parse_json_object(line) else {
            continue;
        };
        if record.get("isSidechain") == Some(&Value::Bool(true)) {
            continue;
        }
        let declared = extract_string(record.get("sessionId"))
            .or_else(|| extract_string(record.get("session_id")));
        if declared.as_deref() == Some(session_id) {
            return true;
        }
    }
    false
}

const GROK_SESSION_ID_MAX_LENGTH: usize = 128;
pub const GROK_SESSION_UPDATE_LOG_FILE: &str = "updates.jsonl";
pub const GROK_CHAT_HISTORY_FILE: &str = "chat_history.jsonl";

pub(crate) fn is_safe_grok_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.len() <= GROK_SESSION_ID_MAX_LENGTH
        && session_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Grok layout: `$GROK_HOME/sessions/<url-encoded-cwd>/<session-id>/<file>`
/// (with a `summary.json` sidecar in the same directory).
fn find_grok_session_file(session_id: &str, file_name: &str) -> Option<PathBuf> {
    if !is_safe_grok_session_id(session_id) {
        return None;
    }
    let root = configured_agent_directory("GROK_HOME", ".grok").join("sessions");
    let entries = fs::read_dir(&root).ok()?;
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let candidate = entry.path().join(session_id).join(file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Chat reads the live update stream (`CDXC:AgentProviders`).
fn find_grok_session_update_log(session_id: &str) -> Option<PathBuf> {
    find_grok_session_file(session_id, GROK_SESSION_UPDATE_LOG_FILE)
}

/// Export reads the persisted conversation instead.
pub fn find_grok_chat_history(session_id: &str) -> Option<PathBuf> {
    find_grok_session_file(session_id, GROK_CHAT_HISTORY_FILE)
}

// ---------------------------------------------------------------------------
// Successor transcript detection (Claude continuation / compaction)
// ---------------------------------------------------------------------------

/*
CDXC:SessionIdentity 2026-08-02:
Claude Code starts a NEW `<uuid>.jsonl` when a conversation is compacted or
resumed, and the registry only learns the new id from an agent hook. Hooks never
fire for background-job continuations, so a Ghostex session can keep its stored
`agentSessionId` pointing at a conversation that stopped receiving turns days
ago: chat then tails a dead file forever while the pane runs the successor.

Two traps make the naive checks useless:
  * the DEAD file keeps getting appends (`agent-name` / `mode` /
    `permission-mode` records with a null timestamp), so its mtime looks live —
    staleness MUST key on the last SUBSTANTIVE (`user`/`assistant`) record;
  * transcripts quote each other constantly, so "the file mentions the stale id"
    proves nothing. Lineage has to be structural.

The detector therefore proves, per candidate, BOTH:
  1. own identity — a head record whose OWN top-level `sessionId`/`session_id`
     is the candidate's own filename stem (the 6d27b5150 guardrail), and
  2. lineage to the SPECIFIC stale id — either a head record whose own
     `sessionId`/`session_id` field IS the stale id (Claude copies the
     predecessor id into the successor's records), or the compact-continuation
     user record combined with a `file-history-snapshot` inherited from the
     stale session.
Shared cwd is never a lineage signal: many concurrent sessions share one project
directory.

Codex RESUME stays out of scope: it re-plays `session_meta` into the new rollout
with the id the daemon already stores (the "first-session_meta-wins" rule in the
decoders), so the stored identity keeps resolving.

Codex FORK is not (CDXC:SessionIdentity 2026-08-24). `codex fork` opens a new
`rollout-<ts>-<uuid>.jsonl` under a NEW id, leaves the predecessor dead, and
never tells the registry — so it froze chat exactly like a Claude compaction.
`find_codex_successor_transcript` handles it, proving lineage from the opening
`session_meta`'s `payload.forked_from_id`.

Grok writes one directory per session id with no continuation mechanism at all.
*/
