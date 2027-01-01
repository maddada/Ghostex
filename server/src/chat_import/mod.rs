//! Import Chats: bring chats from Claude Code (the CLI and the Claude desktop app's Code tab),
//! T3 Code and Codex (the CLI and the ChatGPT and Codex desktop apps) into the sidebar, each in its
//! project folder, from every account signed in on this computer (accounts.rs).
//!
//! CDXC:ChatImport 2026-12-03 DECISION:
//! User (import page Q6000 to Q6008): imported chats go inside their project folder as sleeping
//! sessions that resume with the original agent; a chat whose agent transcript is gone, or whose
//! folder is gone (hidden unless the user turns on the missing-folders toggle), comes over as
//! read-only history (sending in one with its folder still there continues it: continued.rs). Import is one-time with a manual Re-import that shows only new chats, and a
//! chat already imported is never imported twice. Subagent side-threads are skipped. The
//! importer's defaults are the last 30 days and folders that still exist.
//! SEE-ALSO: server/src/server/chat_import_http.rs (routes and the import job),
//! server/src/external_sessions.rs (`scan_claude_conversations`, the one Claude Code reader),
//! server/src/zmx/provider.rs (such a chat starts no agent until its first message hands it over).

mod accounts;
mod claude_desktop;
pub(crate) mod continued;
mod locations;
mod plan;
mod read_only;
mod t3_code;

pub(crate) use locations::{Locations, OsLayout};
pub(crate) use plan::*;
pub(crate) use read_only::write_read_only_transcript;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::domain::DomainStateError;

/// `runtimeSettings` key naming the app an imported chat came from (`claudeCode`,
/// `claudeDesktop`, `t3Code`, `codex`).
///
/// CDXC:ChatImport 2026-12-04 DECISION:
/// User: "please no tags on pc and on mobile". Imported chats show in their project like any
/// other chat, with no "Claude App", "T3 Code" or "Read-only" tag on the computer or the phone, so
/// this key and `READ_ONLY_KEY` stay internal and are not sent to the sidebar.
pub(crate) const IMPORTED_FROM_KEY: &str = "importedFrom";
/// `runtimeSettings` key marking an imported chat that can be read but never resumed.
pub(crate) const READ_ONLY_KEY: &str = "importedReadOnly";

/// Whether a session row is a read-only imported chat.
pub(crate) fn is_read_only_import(session: &Value) -> bool {
    session
        .pointer(&format!("/runtimeSettings/{READ_ONLY_KEY}"))
        .and_then(Value::as_bool)
        == Some(true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    ClaudeCode,
    ClaudeDesktop,
    T3Code,
    /// Codex chats: the CLI's and the ChatGPT and Codex desktop apps', which share `~/.codex`.
    Codex,
}

impl Source {
    pub(crate) const ALL: [Source; 4] = [
        Self::ClaudeCode,
        Self::ClaudeDesktop,
        Self::T3Code,
        Self::Codex,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claudeCode",
            Self::ClaudeDesktop => "claudeDesktop",
            Self::T3Code => "t3Code",
            Self::Codex => "codex",
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::ClaudeDesktop => "Claude desktop app",
            Self::T3Code => "T3 Code",
            Self::Codex => "ChatGPT and Codex",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|source| source.id() == text.trim())
    }
}

/// A T3 Code thread's place in its database, for writing its read-only copy.
#[derive(Clone, Debug)]
pub(crate) struct T3Ref {
    pub(crate) database: PathBuf,
    pub(crate) attachments: PathBuf,
    pub(crate) thread_id: String,
}

/// One chat that can be imported.
#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub(crate) source: Source,
    /// The source's own id for the chat (its receipt key).
    pub(crate) native_id: String,
    /// The Ghostex agent: `claude` or `codex`.
    pub(crate) agent: String,
    /// The Claude Code or Codex conversation id, when there is one.
    pub(crate) agent_session_id: Option<String>,
    /// The agent's own transcript on disk.
    pub(crate) transcript: Option<PathBuf>,
    /// The Claude Code or Codex folder the transcript is under, when it is not the default one.
    pub(crate) agent_home: Option<PathBuf>,
    pub(crate) cwd: String,
    pub(crate) title: String,
    pub(crate) updated: DateTime<Utc>,
    pub(crate) folder_exists: bool,
    pub(crate) t3: Option<T3Ref>,
}

impl Candidate {
    /// Resumes with its agent: the transcript and the folder are both still there.
    pub(crate) fn resumable(&self) -> bool {
        self.transcript.is_some() && self.folder_exists
    }

    /// The folder its project is keyed by.
    pub(crate) fn project_key(&self) -> String {
        project_key(&self.cwd)
    }
}

pub fn project_key(path: &str) -> String {
    std::fs::canonicalize(path)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.trim_end_matches(['/', '\\']).to_string())
}

/// Everything found on this computer, kept briefly so the import screen's filters answer at once.
#[derive(Clone)]
pub(crate) struct Discovery {
    pub(crate) layout: OsLayout,
    pub(crate) candidates: Vec<Candidate>,
    /// Sources whose data folder holds at least one chat (before any filter).
    pub(crate) detected: HashSet<Source>,
    pub(crate) errors: Vec<String>,
}

struct CachedDiscovery {
    key: String,
    at: Instant,
    discovery: Discovery,
}

static CACHE: OnceLock<Mutex<Option<CachedDiscovery>>> = OnceLock::new();
const CACHE_FOR: Duration = Duration::from_secs(90);

/// Reads every source for `locations`, or answers the last read when it is recent and `refresh`
/// is off.
pub(crate) fn discover(
    db: &Connection,
    locations: &Locations,
    refresh: bool,
) -> Result<Discovery, DomainStateError> {
    let key = format!("{}|{}", locations.layout.id(), locations.home.display());
    let cache = CACHE.get_or_init(Default::default);
    if !refresh {
        if let Ok(cached) = cache.lock() {
            if let Some(cached) = cached
                .as_ref()
                .filter(|cached| cached.key == key && cached.at.elapsed() < CACHE_FOR)
            {
                return Ok(cached.discovery.clone());
            }
        }
    }
    let discovery = read_sources(db, locations)?;
    if let Ok(mut cached) = cache.lock() {
        *cached = Some(CachedDiscovery {
            key,
            at: Instant::now(),
            discovery: discovery.clone(),
        });
    }
    Ok(discovery)
}

/// Forgets the last read, so the next screen sees chats made since.
pub(crate) fn forget_discovery() {
    if let Some(cache) = CACHE.get() {
        if let Ok(mut cached) = cache.lock() {
            *cached = None;
        }
    }
}

/// The chat the model list read leaves in Ghostex's own scratch folder is not one of the user's
/// (CDXC:Projects 2026-12-10 in external_sessions/own_folders.rs): counted here, setup would offer
/// "1 chat" on a computer that has none.
fn own_scratch(conversation: &crate::external_sessions::Conversation) -> bool {
    crate::external_sessions::is_scratch_folder(Path::new(&conversation.cwd))
}

fn read_sources(db: &Connection, locations: &Locations) -> Result<Discovery, DomainStateError> {
    let mut errors = Vec::new();
    let mut detected = HashSet::new();
    let default_claude = ghostex_paths::agent_homes::claude_default_home(&locations.home);
    let default_claude = std::fs::canonicalize(&default_claude).unwrap_or(default_claude);
    // Claude Code: one reader for Ghostex's outside-chat discovery and this importer.
    let mut cli: HashMap<String, crate::external_sessions::Conversation> =
        crate::external_sessions::scan_claude_conversations(
            db,
            locations.cache_dir.as_deref(),
            &locations.home,
            locations.use_environment,
            locations.claude_accounts.clone(),
        )?
        .into_iter()
        .filter(|conversation| !own_scratch(conversation))
        .map(|conversation| (conversation.id.clone(), conversation))
        .collect();
    if !cli.is_empty() {
        detected.insert(Source::ClaudeCode);
    }
    let default_codex = ghostex_paths::agent_homes::codex_default_home(&locations.home);
    let default_codex = std::fs::canonicalize(&default_codex).unwrap_or(default_codex);
    let mut codex: HashMap<String, crate::external_sessions::Conversation> =
        crate::external_sessions::scan_codex_conversations(
            db,
            locations.cache_dir.as_deref(),
            &locations.home,
            locations.use_environment,
            locations.codex_accounts.clone(),
        )?
        .into_iter()
        .filter(|conversation| !own_scratch(conversation))
        .map(|conversation| (conversation.id.to_lowercase(), conversation))
        .collect();
    if !codex.is_empty() {
        detected.insert(Source::Codex);
    }
    let claude_candidate =
        |source: Source,
         native_id: String,
         conversation: &crate::external_sessions::Conversation| {
            Candidate {
                source,
                native_id,
                agent: "claude".to_string(),
                agent_session_id: Some(conversation.id.clone()),
                transcript: Some(conversation.path.clone()),
                agent_home: (conversation.agent_home != default_claude)
                    .then(|| conversation.agent_home.clone()),
                cwd: conversation.cwd.clone(),
                title: conversation.title.clone(),
                updated: DateTime::parse_from_rfc3339(&conversation.updated)
                    .map(|time| time.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now()),
                folder_exists: Path::new(&conversation.cwd).is_dir(),
                t3: None,
            }
        };
    let mut candidates = Vec::new();
    // The Claude desktop app's Code tab: a Claude Code chat with the app's own title, listed once.
    for session in claude_desktop::read_sessions(&locations.claude_desktop_sessions) {
        detected.insert(Source::ClaudeDesktop);
        let Some(conversation) = cli.remove(&session.cli_session_id) else {
            // Its transcript is gone (`transcriptUnavailable`): nothing left to show.
            continue;
        };
        let mut candidate = claude_candidate(Source::ClaudeDesktop, session.id, &conversation);
        if let Some(title) = session.title {
            candidate.title = title.chars().take(180).collect();
        }
        if let Some(updated) = session.updated.filter(|time| *time > candidate.updated) {
            candidate.updated = updated;
        }
        candidates.push(candidate);
    }
    // T3 Code.
    match t3_code::read_store(&locations.t3_state_dirs) {
        Ok(Some(store)) => {
            for thread in store.threads {
                detected.insert(Source::T3Code);
                let Some(agent) = thread.agent() else {
                    // A provider Ghostex cannot resume or read (Cursor, OpenCode, ...).
                    continue;
                };
                let (transcript, agent_home) = match (agent, thread.native_id.as_deref()) {
                    ("claude", Some(id)) => match cli.remove(id) {
                        Some(conversation) => (
                            Some(conversation.path.clone()),
                            (conversation.agent_home != default_claude)
                                .then(|| conversation.agent_home.clone()),
                        ),
                        None => (None, None),
                    },
                    ("codex", Some(id)) => match codex.remove(&id.to_lowercase()) {
                        Some(conversation) => (
                            Some(conversation.path.clone()),
                            (conversation.agent_home != default_codex)
                                .then(|| conversation.agent_home.clone()),
                        ),
                        None => (
                            crate::agent_transcripts::find_codex_transcript(id).filter(|path| {
                                !crate::accounts::test_server_home::outside_test_copy(path)
                            }),
                            None,
                        ),
                    },
                    _ => (None, None),
                };
                candidates.push(Candidate {
                    source: Source::T3Code,
                    agent: agent.to_string(),
                    agent_session_id: thread.native_id.clone(),
                    transcript,
                    agent_home,
                    folder_exists: Path::new(&thread.cwd).is_dir(),
                    title: if thread.title.trim().is_empty() {
                        "T3 Code chat".to_string()
                    } else {
                        thread.title.chars().take(180).collect()
                    },
                    updated: thread.updated.or(thread.created).unwrap_or_else(Utc::now),
                    cwd: thread.cwd,
                    t3: Some(T3Ref {
                        database: store.database.clone(),
                        attachments: store.attachments.clone(),
                        thread_id: thread.id.clone(),
                    }),
                    native_id: thread.id,
                });
            }
        }
        Ok(None) => {}
        Err(error) => errors.push(format!("T3 Code: {error}")),
    }
    // What is left is plain Claude Code.
    for (id, conversation) in &cli {
        candidates.push(claude_candidate(
            Source::ClaudeCode,
            id.clone(),
            conversation,
        ));
    }
    // What is left of Codex: the CLI's and the ChatGPT and Codex desktop apps' chats.
    for conversation in codex.into_values() {
        candidates.push(Candidate {
            source: Source::Codex,
            native_id: conversation.id.clone(),
            agent: "codex".to_string(),
            agent_session_id: Some(conversation.id.clone()),
            transcript: Some(conversation.path.clone()),
            agent_home: (conversation.agent_home != default_codex)
                .then(|| conversation.agent_home.clone()),
            folder_exists: Path::new(&conversation.cwd).is_dir(),
            updated: DateTime::parse_from_rfc3339(&conversation.updated)
                .map(|time| time.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now()),
            title: conversation.title,
            cwd: conversation.cwd,
            t3: None,
        });
    }
    candidates.sort_by(|a, b| b.updated.cmp(&a.updated));
    Ok(Discovery {
        layout: locations.layout,
        candidates,
        detected,
        errors,
    })
}

/// What Ghostex already has: the chats imported before (by source and id) and every
/// conversation id a sidebar or Ghostex-started session records.
pub(crate) struct Known {
    pub(crate) receipts: HashSet<(String, String)>,
    pub(crate) agent_session_ids: HashSet<String>,
}

impl Known {
    pub(crate) fn read(db: &Connection) -> Result<Self, DomainStateError> {
        let error = |error: rusqlite::Error| {
            DomainStateError::corrupt_state(format!("Could not read imported chats: {error}"))
        };
        let mut receipts = HashSet::new();
        let mut statement = db
            .prepare_cached("SELECT source, nativeId FROM chat_import_receipts")
            .map_err(error)?;
        for row in statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(error)?
        {
            receipts.insert(row.map_err(error)?);
        }
        // A conversation is in Ghostex when a session Ghostex started, or one in the sidebar
        // (an outside chat brought back from Quick Access), records it; an outside chat that is
        // only closed history is not.
        let mut agent_session_ids = HashSet::new();
        let mut statement = db
            .prepare_cached(
                "SELECT json_extract(runtimeSettingsJson, '$.agentSessionId') FROM sessions \
                 WHERE json_type(runtimeSettingsJson, '$.agentSessionId') = 'text' \
                 AND (json_type(runtimeSettingsJson, '$.externalSession') IS NOT 'true' \
                      OR lifecycleState != 'stopped')",
            )
            .map_err(error)?;
        for row in statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(error)?
        {
            agent_session_ids.insert(row.map_err(error)?.trim().to_lowercase());
        }
        Ok(Self {
            receipts,
            agent_session_ids,
        })
    }

    pub(crate) fn contains(&self, candidate: &Candidate) -> bool {
        self.receipts.contains(&(
            candidate.source.id().to_string(),
            candidate.native_id.clone(),
        )) || candidate
            .agent_session_id
            .as_ref()
            .is_some_and(|id| self.agent_session_ids.contains(&id.to_lowercase()))
    }
}

/// The JSON a source row on the import screen reads.
pub(crate) fn source_json(source: Source, detected: bool, counts: &SourceCounts) -> Value {
    json!({
        "id": source.id(),
        "name": source.name(),
        "detected": detected,
        "new": counts.new,
        "alreadyImported": counts.already,
        "resumable": counts.resumable,
        "readOnly": counts.read_only,
        "missingFolders": counts.missing_folders,
    })
}
