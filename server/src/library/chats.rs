//! The files of a chat: what its answers show, what the user pasted, and the pictures its agent
//! looked at.
//!
//! CDXC:Library 2026-12-30 WHY:
//! New messages come from the links pass (`session_links/transcript_scan.rs`), which reads every open chat's new rows once a minute anyway: a second reader would double the work a computer with forty working agents does each minute. What that pass did not read (a chat from before the folder, one that closed within the minute, rows that came while this thread was behind) `old_files.rs` reads later: `chats.readTo` only moves over rows that were handled.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ghostex_gx_chat_core::transcript::files_links::{collect_values, FilesLinksItem};
use serde_json::Value;

use super::keep::{Chat, Found, Keeper, Shown};
use super::place;
use super::worker::{self, Job};
use crate::domain::DomainRepository;
use crate::paths::GxserverPaths;
use crate::session_chat::SessionChatTranscriptAgent;
use crate::session_files_links::{absolute_in, tool_read_images};

/// The rows a chat gained between two places of its file.
pub(crate) struct NewRows {
    pub(crate) transcript: PathBuf,
    pub(crate) from: u64,
    pub(crate) to: u64,
    /// Whether `rows` is everything between the two.
    pub(crate) all_read: bool,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) rows: Vec<Value>,
}

/// Hands new rows to the Library's thread. Never waits.
pub(crate) fn note_new_rows(rows: NewRows) {
    worker::send(Job::Rows(rows));
}

/// Where a chat's messages are kept.
pub(super) struct Transcript {
    pub(super) agent: SessionChatTranscriptAgent,
    pub(super) path: PathBuf,
}

pub(super) fn transcript_of(session: &Value) -> Option<Transcript> {
    let family = crate::session_chat_follower::session_chat_display_agent_for_session(session)?;
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(Some(&family))?;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        agent,
        crate::server::read_runtime_text(session, "agentSessionId").as_deref(),
        crate::server::read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    Some(Transcript { agent, path })
}

/// What the Library needs to know about a chat.
pub(super) fn chat_of(
    paths: &GxserverPaths,
    repository: &DomainRepository<'_>,
    session: &Value,
) -> Option<Chat> {
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let project_id = text(session, "projectId")?;
    let session_id = text(session, "sessionId")?;
    let project = repository.get_project(&project_id).ok().flatten();
    let parent = project
        .as_ref()
        .and_then(|project| project.pointer("/worktree/parentProjectId"))
        .and_then(Value::as_str)
        .and_then(|parent| repository.get_project(parent).ok().flatten());
    let cwd = crate::session_git_status::effective_session_git_cwd(session, project.as_ref())
        .map(PathBuf::from);
    let no_project = project
        .as_ref()
        .is_none_or(crate::no_project::is_no_project_project);
    let named = parent.as_ref().or(project.as_ref());
    let home = place::real_place(&paths.home_dir);
    let folders = [project.as_ref(), parent.as_ref()]
        .into_iter()
        .flatten()
        .filter(|_| !no_project)
        .filter_map(|project| text(project, "path"))
        .map(PathBuf::from)
        .chain(cwd.clone())
        .map(|folder| place::real_place(&folder))
        // The home folder is nobody's project: everything lies in it.
        .filter(|folder| !home.starts_with(folder))
        .collect();
    let created = text(session, "createdAt")
        .and_then(|at| crate::session_status::parse_iso_ms(&at))
        .and_then(|at| u64::try_from(at).ok())
        .map_or(SystemTime::UNIX_EPOCH, |at| {
            SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(at)
        });
    Some(Chat {
        title: crate::coordinators::session_title_of(session),
        project: named
            .filter(|_| !no_project)
            .and_then(|project| text(project, "name")),
        cwd,
        folders,
        has_outsiders: crate::gbots::is_api_chat(session)
            || crate::collab_shim::registry::for_chat(&project_id, &session_id).is_some(),
        created,
        project_id,
        session_id,
    })
}

/// Takes in what `rows` brought up. Of messages from before `since_ms` (when this computer got the
/// folder) only what the agent showed.
pub(super) fn take_in(
    keeper: Keeper<'_>,
    mut chat: Chat,
    transcript: &Transcript,
    rows: Vec<Value>,
    since_ms: i64,
) {
    chat.has_outsiders |= had_outsiders(keeper, &chat, transcript);
    if let Some(began) = began(&transcript.path) {
        chat.created = chat.created.min(began);
    }
    let known = chat.has_outsiders;
    let rows = readable_rows(rows, &mut chat);
    if chat.has_outsiders && !known {
        let id = format!("chat:{}/{}", chat.project_id, chat.session_id);
        let _ = keeper.index.note_outsiders(&id, true);
    }
    for found in found_in(&rows, &chat, &keeper.paths.home_dir) {
        let old = found.at_ms.is_some_and(|at| at < since_ms);
        if !old || found.shown == Shown::Answer {
            let _ = Keeper { old, ..keeper }.keep(&chat, &found);
        }
    }
}

/// When the chat's file begins: a chat that was imported or moved here is older than its row.
pub(super) fn began(transcript: &Path) -> Option<SystemTime> {
    use std::io::Read as _;
    let mut head = Vec::new();
    std::fs::File::open(transcript)
        .ok()?
        .take(64 * 1024)
        .read_to_end(&mut head)
        .ok()?;
    let at = head
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .find_map(|row| crate::session_status::parse_iso_ms(row.get("timestamp")?.as_str()?))?;
    Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(u64::try_from(at).ok()?))
}

/// Whether someone else than the user ever wrote in this chat, by its whole transcript: a share may
/// be over, and what the agent answered a guest is still an answer to a guest. Looked for once per
/// chat; new rows say it themselves, and [`look_again`] covers those nobody handed over.
pub(super) fn had_outsiders(keeper: Keeper<'_>, chat: &Chat, transcript: &Transcript) -> bool {
    let index = keeper.index;
    // A chat goes on in another file after a restart or a move, and an old mark goes with it.
    let id = format!("chat:{}/{}", chat.project_id, chat.session_id);
    let file = format!("file:{}", transcript.path.display());
    if index.had_outsiders(&id) == Some(true) {
        return true;
    }
    if let Some(found) = index.had_outsiders(&file) {
        return found;
    }
    // Most chats never name a guest or the API, and their text says so quickly.
    let found = !names_an_outsider(&transcript.path).is_ok_and(|named| !named)
        && wrote_in(chat, transcript);
    let _ = index.note_outsiders(&file, found);
    if found {
        let _ = index.note_outsiders(&id, true);
    }
    found
}

/// Rows came that no pass read: they are read from the end, so a guest's message is seen after the
/// answer to it unless the whole chat is looked through first.
pub(super) fn look_again(keeper: Keeper<'_>, transcript: &Transcript) {
    let _ = keeper
        .index
        .forget_no_outsiders(&format!("file:{}", transcript.path.display()));
}

/// Whether the raw text of `file` has the words that stand before an outsider's message.
fn names_an_outsider(file: &Path) -> std::io::Result<bool> {
    use std::io::Read as _;
    static WORDS: std::sync::LazyLock<regex::bytes::Regex> = std::sync::LazyLock::new(|| {
        regex::bytes::Regex::new("a guest in Ghostex Collab|through the GBot API").expect("fixed")
    });
    const OVERLAP: usize = 64;
    let mut file = std::fs::File::open(file)?;
    let mut buffer = vec![0; 1024 * 1024];
    let mut kept = 0;
    loop {
        let read = match file.read(&mut buffer[kept..]) {
            Ok(0) => return Ok(false),
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let end = kept + read;
        if WORDS.is_match(&buffer[..end]) {
            return Ok(true);
        }
        // The words may lie across two reads.
        let from = end.saturating_sub(OVERLAP);
        buffer.copy_within(from..end, 0);
        kept = end - from;
    }
}

/// Whether one of the chat's messages is an outsider's. A chat that can't be read counts as one.
fn wrote_in(chat: &Chat, transcript: &Transcript) -> bool {
    let mut before = match std::fs::metadata(&transcript.path) {
        Ok(metadata) => metadata.len(),
        Err(_) => return true,
    };
    loop {
        let Ok(mut page) = crate::session_chat_history::read_history(
            transcript.agent,
            &transcript.path,
            before,
            200,
            true,
            false,
            &chat.project_id,
            &chat.session_id,
        ) else {
            return true;
        };
        if let Some(Value::Array(rows)) = page.get_mut("messages").map(Value::take) {
            if rows.iter().any(is_an_outsiders) {
                return true;
            }
        }
        let next = page.get("beforeOffset").and_then(Value::as_u64);
        match next {
            Some(next)
                if next < before && page.get("hasMore").and_then(Value::as_bool) == Some(true) =>
            {
                before = next;
            }
            _ => return false,
        }
    }
}

/// Whether the user's side of the chat has this row, but someone else wrote it.
fn is_an_outsiders(row: &Value) -> bool {
    use crate::ghostex_cli::session_chat_transcript::{effective_role, message_text};
    effective_role(row) == "user" && {
        let text = message_text(row, 400);
        text.contains(" (a guest in Ghostex Collab) says:")
            || text.contains(" through the GBot API \u{b7} ")
    }
}

/// The user's and the agent's own rows. A row someone else wrote brings nothing in, and says that
/// the chat has outsiders.
fn readable_rows(mut rows: Vec<Value>, chat: &mut Chat) -> Vec<Value> {
    use crate::ghostex_cli::session_chat_transcript::effective_role;
    rows.retain(|row| match effective_role(row) {
        "assistant" => true,
        "user" => {
            let outsider = is_an_outsiders(row);
            chat.has_outsiders |= outsider;
            !outsider
        }
        _ => false,
    });
    crate::session_chat_mention_paths::annotate_messages(
        &mut rows,
        &chat.project_id,
        &chat.session_id,
    );
    rows
}

/// The files `rows` bring up, in the order they matter: a picture shown and looked at is shown.
fn found_in(rows: &[Value], chat: &Chat, home: &Path) -> Vec<Found> {
    let cwd = chat.cwd.as_deref().and_then(Path::to_str);
    let place = |path: &str| {
        let path = path.strip_prefix("file://").unwrap_or(path);
        match path.strip_prefix("~/") {
            Some(below) => home.join(below),
            None => cwd
                .and_then(|cwd| absolute_in(cwd, path))
                .map_or_else(|| PathBuf::from(path), PathBuf::from),
        }
    };
    let file = |item: &FilesLinksItem, shown: Shown| {
        let path = place(item.path.as_deref()?);
        path.is_absolute().then(|| Found {
            path,
            shown,
            at_ms: item.last.timestamp,
            message_id: Some(item.last.message_id.clone()).filter(|id| !id.is_empty()),
        })
    };
    let mut found: Vec<Found> = collect_values(&only_blocks(rows, |kind| {
        matches!(kind, "text" | "image-ref")
    }))
    .iter()
    .filter(|item| item.kind != "folder")
    .filter_map(|item| {
        if item.by_agent {
            file(item, Shown::Answer)
        } else if item.attached || item.kind == "image" {
            file(item, Shown::Attached)
        } else {
            None
        }
    })
    .collect();
    let row_found = |row: &Value, path: &str, shown: Shown| Found {
        path: place(path),
        shown,
        at_ms: row.get("timestamp").and_then(Value::as_i64),
        message_id: row.get("id").and_then(Value::as_str).map(str::to_string),
    };
    for row in rows {
        // A tool's sound, played in the chat.
        for path in blocks(row)
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("sound-ref"))
            .filter_map(|block| block.get("path").and_then(Value::as_str))
        {
            found.push(row_found(row, path, Shown::Answer));
        }
    }
    let written = collect_values(&only_blocks(rows, |kind| {
        matches!(kind, "tool-call" | "tool-result")
    }));
    found.extend(
        written
            .iter()
            .filter(|item| item.change.as_deref() == Some("new"))
            .filter_map(|item| file(item, Shown::Written)),
    );
    for row in rows {
        for path in tool_read_images(std::slice::from_ref(row), cwd) {
            found.push(row_found(row, &path, Shown::LookedAt));
        }
    }
    found
}

fn blocks(row: &Value) -> impl Iterator<Item = &Value> {
    row.get("blocks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// `rows` with only the blocks `wanted` names, and only rows that have one.
fn only_blocks(rows: &[Value], wanted: impl Fn(&str) -> bool) -> Vec<Value> {
    rows.iter()
        .filter_map(|row| {
            let kept: Vec<Value> = blocks(row)
                .filter(|block| {
                    block
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(&wanted)
                })
                .cloned()
                .collect();
            if kept.is_empty() {
                return None;
            }
            let mut row = row.as_object()?.clone();
            row.insert("blocks".to_string(), Value::Array(kept));
            Some(Value::Object(row))
        })
        .collect()
}
