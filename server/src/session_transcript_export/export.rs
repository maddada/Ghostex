use super::*;

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Everything the export engine needs. Field names mirror what a server
/// handler already has in hand: the agent name from
/// `session_chat_agent_for_session`, `agentSessionId`/`agentSessionPath` from
/// `runtimeSettings`, and the Ghostex session id/title from the session record.
#[derive(Clone, Copy, Debug)]
pub struct SessionTranscriptExportRequest<'a> {
    /// Provider name as stored on the session (`claude`, `openclaude`,
    /// `codex`, `grok`, `pi`, `omp`).
    pub agent: Option<&'a str>,
    pub agent_session_id: Option<&'a str>,
    pub agent_session_path: Option<&'a str>,
    /// Ghostex session id — only used to name the file.
    pub session_id: &'a str,
    pub session_title: Option<&'a str>,
    /// Exports directory (the caller owns the app-data lookup, so the engine
    /// stays independent of `AppState`).
    pub exports_dir: &'a Path,
    /// `None` uses `SessionTranscriptExportSelection::default()`.
    pub selection: Option<&'a SessionTranscriptExportSelection>,
    /// Ghostex's data folder (pasted files, images, earlier handoffs) and the session's project:
    /// files the transcript names are copied next to it from the first, never from the second
    /// (`carry_files.rs`). `None` data folder: nothing is copied.
    pub data_dir: Option<&'a Path>,
    pub project_path: Option<&'a Path>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionTranscriptExportOutcome {
    /// Absolute path of the written markdown file.
    pub path: PathBuf,
    pub bytes: usize,
    /// Transcript the export was parsed from (successor-adopted for Claude).
    pub source_path: PathBuf,
    pub agent: SessionChatTranscriptAgent,
    /// Records that survived the selection, i.e. what the file actually shows.
    pub rendered_entries: usize,
    /// Records parsed from the transcript, whether rendered or not.
    pub parsed_entries: usize,
    /// The conversation's turns, and how many of them the file holds.
    pub turns: usize,
    pub kept_turns: usize,
    /// Files the transcript named, copied next to it, its links pointing at the copies.
    pub carried_files: Vec<CarriedFile>,
    /// The last model seen in the transcript metadata, when recorded.
    pub model: Option<String>,
}

/// What the dialog's History estimate reads: the conversation's turns, and the file's size for
/// each "last N turns" and for all of it, under the asked-for Include selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionTranscriptTurnCounts {
    pub turns: usize,
    pub whole_bytes: usize,
    /// Index `i` is the size of the last `i + 1` turns.
    pub last_turns_bytes: Vec<usize>,
}

/// Counts what [`export_session_transcript`] would write, without writing anything.
pub fn count_session_transcript(
    request: &SessionTranscriptExportRequest<'_>,
) -> Result<SessionTranscriptTurnCounts, SessionTranscriptExportError> {
    let loaded = load_transcript(request, crate::session_chat::DecodePictures::ExistingOnly)?;
    let parts = render_parts(&loaded.title, &loaded.transcript, loaded.selection);
    Ok(SessionTranscriptTurnCounts {
        turns: parts.turn_count(),
        whole_bytes: parts.whole_bytes(),
        last_turns_bytes: parts.last_turns_bytes(),
    })
}

/// The one-line prompt text of each turn in the transcript, oldest first.
/// Used by fork Bring back to determine how many leading turns a native fork inherited from its
/// parent when no `forkBaseTurnCount` was recorded at fork time.
pub(crate) fn export_transcript_turn_prompts(
    request: &SessionTranscriptExportRequest<'_>,
) -> Result<Vec<String>, SessionTranscriptExportError> {
    let loaded = load_transcript(request, crate::session_chat::DecodePictures::ExistingOnly)?;
    let parts = render_parts(&loaded.title, &loaded.transcript, loaded.selection);
    Ok(parts.prompts().to_vec())
}

/// `(user_prompt, final_agent_reply)` for each turn kept by `request.selection` (respecting
/// `skip_turns` and `last_turns`).
pub(crate) fn extract_transcript_turns(
    request: &SessionTranscriptExportRequest<'_>,
) -> Result<Vec<(String, Option<String>)>, SessionTranscriptExportError> {
    let loaded = load_transcript(request, crate::session_chat::DecodePictures::ExistingOnly)?;
    Ok(extract_turn_pairs(&loaded.transcript, loaded.selection))
}

struct LoadedTranscript<'a> {
    agent: SessionChatTranscriptAgent,
    source_path: PathBuf,
    transcript: ParsedTranscript,
    selection: &'a SessionTranscriptExportSelection,
    title: String,
}

/// Distinct, non-degrading failures. There is deliberately no "export what we
/// could" path: a half-transcript handed to the next agent is worse than a
/// clear error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionTranscriptExportError {
    /// The session's agent has no transcript format we can parse.
    UnsupportedAgent {
        agent: Option<String>,
    },
    /// Neither `agentSessionId` nor a usable `agentSessionPath` was supplied.
    MissingSessionReference,
    /// The agent is supported but no transcript file exists for the session.
    TranscriptNotFound {
        agent: SessionChatTranscriptAgent,
        agent_session_id: Option<String>,
    },
    TranscriptUnreadable {
        path: PathBuf,
    },
    /// The transcript exists but holds nothing the export can render.
    EmptyTranscript {
        path: PathBuf,
    },
    /// `up_to_message_id` did not match any saved message in the transcript.
    MessageNotFound,
    /// `up_to_message_id` matched a non-forkable row (neither user prompt nor assistant reply).
    MessageNotForkable,
    ExportsDirectoryUnwritable {
        path: PathBuf,
    },
    WriteFailed {
        path: PathBuf,
    },
}

impl SessionTranscriptExportError {
    /// Matches the `DomainStateError` codes the RPC layer already speaks.
    pub fn code(&self) -> &'static str {
        match self {
            SessionTranscriptExportError::UnsupportedAgent { .. } => "unsupportedAgent",
            SessionTranscriptExportError::MissingSessionReference
            | SessionTranscriptExportError::MessageNotFound
            | SessionTranscriptExportError::MessageNotForkable => "invalidParams",
            SessionTranscriptExportError::TranscriptNotFound { .. } => "transcriptNotFound",
            SessionTranscriptExportError::TranscriptUnreadable { .. } => "transcriptUnreadable",
            SessionTranscriptExportError::EmptyTranscript { .. } => "transcriptEmpty",
            SessionTranscriptExportError::ExportsDirectoryUnwritable { .. }
            | SessionTranscriptExportError::WriteFailed { .. } => "internalError",
        }
    }
}

impl std::fmt::Display for SessionTranscriptExportError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionTranscriptExportError::UnsupportedAgent { agent } => match agent {
                Some(agent) => write!(
                    formatter,
                    "Exporting a transcript is not supported for {agent} sessions."
                ),
                None => write!(
                    formatter,
                    "This session has no agent, so there is no transcript to export."
                ),
            },
            SessionTranscriptExportError::MissingSessionReference => write!(
                formatter,
                "This session has not reported an agent session id yet."
            ),
            SessionTranscriptExportError::TranscriptNotFound {
                agent,
                agent_session_id,
            } => match agent_session_id {
                Some(agent_session_id) => write!(
                    formatter,
                    "No {} transcript file was found for session {agent_session_id}.",
                    agent_display_name(*agent)
                ),
                None => write!(
                    formatter,
                    "No {} transcript file was found for this session.",
                    agent_display_name(*agent)
                ),
            },
            SessionTranscriptExportError::TranscriptUnreadable { path } => {
                write!(
                    formatter,
                    "Could not read the transcript at {}.",
                    path.display()
                )
            }
            SessionTranscriptExportError::EmptyTranscript { path } => write!(
                formatter,
                "The transcript at {} has no conversation to export yet.",
                path.display()
            ),
            SessionTranscriptExportError::MessageNotFound => write!(
                formatter,
                "That message is not in this conversation's saved history, so it cannot be forked from."
            ),
            SessionTranscriptExportError::MessageNotForkable => write!(
                formatter,
                "Fork from here works on your messages and the agent's replies."
            ),
            SessionTranscriptExportError::ExportsDirectoryUnwritable { path } => write!(
                formatter,
                "Could not create the exports directory at {}.",
                path.display()
            ),
            SessionTranscriptExportError::WriteFailed { path } => {
                write!(
                    formatter,
                    "Could not write the export to {}.",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for SessionTranscriptExportError {}

pub(super) fn agent_display_name(agent: SessionChatTranscriptAgent) -> &'static str {
    match agent {
        SessionChatTranscriptAgent::Antigravity => "Antigravity",
        SessionChatTranscriptAgent::Claude => "Claude",
        SessionChatTranscriptAgent::Codex => "Codex",
        SessionChatTranscriptAgent::CommandCode => "Command Code",
        SessionChatTranscriptAgent::Copilot => "GitHub Copilot",
        SessionChatTranscriptAgent::Cursor => "Cursor CLI",
        SessionChatTranscriptAgent::Empryo => "Empryo",
        SessionChatTranscriptAgent::Grok => "Grok",
        SessionChatTranscriptAgent::Hermes => "Hermes Agent",
        SessionChatTranscriptAgent::Muse => "Muse Code",
        SessionChatTranscriptAgent::OpenCode => "OpenCode",
        SessionChatTranscriptAgent::Pi => "Pi",
        SessionChatTranscriptAgent::Zcode => "ZCode",
        SessionChatTranscriptAgent::Freebuff => "Freebuff",
        SessionChatTranscriptAgent::Acp => "ACP agent",
        SessionChatTranscriptAgent::Dsh => "DeepSeek Harness",
    }
}

/// The name of the CLI the session runs when it is not the one its transcript format is named
/// after: "OMP" for an OMP session, whose transcript is Pi's. `None` keeps the family's name.
pub(super) fn cli_name_beside_family(agent: Option<&str>) -> Option<&'static str> {
    let agent = crate::agents::identity::normalize_agent_id(agent)?;
    let family = crate::session_chat::session_chat_transcript_agent_id(Some(agent.as_str()))?;
    (family != agent)
        .then(|| crate::agents::default_agent_session_title_name(&agent))
        .flatten()
}

fn load_transcript<'a>(
    request: &SessionTranscriptExportRequest<'a>,
    pictures: crate::session_chat::DecodePictures,
) -> Result<LoadedTranscript<'a>, SessionTranscriptExportError> {
    let agent = resolve_session_chat_transcript_agent(request.agent).ok_or_else(|| {
        SessionTranscriptExportError::UnsupportedAgent {
            agent: request
                .agent
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
        }
    })?;
    let agent_session_id = request
        .agent_session_id
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let agent_session_path = request
        .agent_session_path
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let selection = request.selection.unwrap_or(&DEFAULT_SELECTION);
    // A joined chat is more than its current agent's transcript (server/src/joined_chat/).
    if let Some(path) = joined_chat_file(
        agent,
        agent_session_id,
        agent_session_path,
        request.session_id,
    ) {
        let rows =
            crate::joined_chat::rows_with_pictures(agent, &path, true, pictures).map_err(|_| {
                SessionTranscriptExportError::TranscriptUnreadable { path: path.clone() }
            })?;
        return load_chat_rows(request, agent, path, rows);
    }
    if agent_session_id.is_none() && agent_session_path.is_none() {
        return Err(SessionTranscriptExportError::MissingSessionReference);
    }

    let (source_path, mut transcript) = match selection.up_to_message_id.as_deref() {
        Some(target_id) => load_transcript_up_to_message(
            agent,
            agent_session_id,
            agent_session_path,
            target_id,
            pictures,
        )?,
        None => {
            let source_path =
                resolve_export_transcript_path(agent, agent_session_id, agent_session_path)
                    .ok_or_else(|| SessionTranscriptExportError::TranscriptNotFound {
                        agent,
                        agent_session_id: agent_session_id.map(str::to_string),
                    })?;
            let lines = read_lines_lossy(&source_path).ok_or_else(|| {
                SessionTranscriptExportError::TranscriptUnreadable {
                    path: source_path.clone(),
                }
            })?;
            let transcript = parse_transcript(agent, &source_path, &lines, pictures);
            (source_path, transcript)
        }
    };
    transcript.meta.agent = agent;
    transcript.meta.agent_name = cli_name_beside_family(request.agent);
    transcript.meta.source_path = source_path.clone();
    if transcript.meta.agent_session_id.is_none() {
        transcript.meta.agent_session_id = agent_session_id.map(str::to_string);
    }
    /*
    A transcript that exists but has produced nothing the selection renders is
    reported as empty rather than exported: a file holding only the metadata
    header would look like a successful export while transferring no context at
    all.
    */
    let has_conversation = transcript.entries.iter().any(|entry| {
        entry.section != TranscriptExportSection::SessionMeta && selection.includes(entry.section)
    });
    if !has_conversation {
        return Err(SessionTranscriptExportError::EmptyTranscript { path: source_path });
    }

    let title = export_title(request.session_title, &transcript);
    Ok(LoadedTranscript {
        agent,
        source_path,
        transcript,
        selection,
        title,
    })
}

/// The file a joined chat's rows are read from: its current agent's transcript, or its saved
/// history while that agent has not written anything. `None` for every other chat.
fn joined_chat_file(
    agent: SessionChatTranscriptAgent,
    agent_session_id: Option<&str>,
    agent_session_path: Option<&str>,
    session_id: &str,
) -> Option<PathBuf> {
    if agent_session_id.is_some() || agent_session_path.is_some() {
        if let Some(path) =
            resolve_session_chat_transcript_path(agent, agent_session_id, agent_session_path)
        {
            return crate::joined_chat::registry::for_file(&path).map(|_| path);
        }
    }
    crate::joined_chat::registry::history_of(session_id)
}

/// An export built from the chat's own rows instead of one agent's raw transcript.
fn load_chat_rows<'a>(
    request: &SessionTranscriptExportRequest<'a>,
    agent: SessionChatTranscriptAgent,
    source_path: PathBuf,
    mut rows: Vec<crate::session_chat::SessionChatMessage>,
) -> Result<LoadedTranscript<'a>, SessionTranscriptExportError> {
    let selection = request.selection.unwrap_or(&DEFAULT_SELECTION);
    if let Some(target_id) = selection.up_to_message_id.as_deref() {
        let at = rows
            .iter()
            .position(|row| row.id == target_id)
            .ok_or(SessionTranscriptExportError::MessageNotFound)?;
        if !is_forkable_chat_message(&rows[at]) {
            return Err(SessionTranscriptExportError::MessageNotForkable);
        }
        rows.truncate(at + 1);
    }
    let mut builder = TranscriptBuilder::new();
    for row in rows {
        parse_normalized_record(&mut builder, row);
    }
    let mut transcript = builder.finish();
    transcript.meta.agent = agent;
    transcript.meta.agent_name = cli_name_beside_family(request.agent);
    transcript.meta.source_path = source_path.clone();
    transcript.meta.agent_session_id = request.agent_session_id.map(str::to_string);
    let has_conversation = transcript.entries.iter().any(|entry| {
        entry.section != TranscriptExportSection::SessionMeta && selection.includes(entry.section)
    });
    if !has_conversation {
        return Err(SessionTranscriptExportError::EmptyTranscript { path: source_path });
    }
    let title = export_title(request.session_title, &transcript);
    Ok(LoadedTranscript {
        agent,
        source_path,
        transcript,
        selection,
        title,
    })
}

/// Writes the Markdown export of `rows`, a chat's own rows from the file `source_path`.
pub(crate) fn export_chat_rows(
    request: &SessionTranscriptExportRequest<'_>,
    agent: SessionChatTranscriptAgent,
    source_path: &Path,
    rows: Vec<crate::session_chat::SessionChatMessage>,
) -> Result<SessionTranscriptExportOutcome, SessionTranscriptExportError> {
    write_export(
        request,
        load_chat_rows(request, agent, source_path.to_path_buf(), rows)?,
    )
}

/// Decodes a single transcript line the same way chat view does, returning all messages produced
/// by that line (`Pi` can emit both a thinking row and its message row from one entry).
fn decode_chat_messages_for_line(
    agent: SessionChatTranscriptAgent,
    trimmed_line: &str,
    fallback_id: &str,
) -> Vec<crate::session_chat::SessionChatMessage> {
    if agent == SessionChatTranscriptAgent::Pi {
        crate::session_chat_decode_pi::decode_pi_transcript_entry(trimmed_line, fallback_id)
    } else {
        crate::session_chat::session_chat_line_decoder(agent)(trimmed_line, fallback_id)
            .into_iter()
            .collect()
    }
}

fn is_forkable_chat_message(message: &crate::session_chat::SessionChatMessage) -> bool {
    matches!(
        message.role,
        crate::session_chat::SessionChatRole::User
            | crate::session_chat::SessionChatRole::Assistant
    ) && !message.queued
}

/// Reads `path` line by line with exact byte offsets and, if `target_id` appears in it, returns
/// every line through the matching line. Returns `Ok(None)` when `target_id` is not in `path`,
/// and `Err(MessageNotForkable)` when `target_id` matches a non-forkable row.
fn truncate_file_lines_through_message(
    agent: SessionChatTranscriptAgent,
    path: &Path,
    target_id: &str,
) -> Result<Option<Vec<String>>, SessionTranscriptExportError> {
    let bytes = fs::read(path).map_err(|_| SessionTranscriptExportError::TranscriptUnreadable {
        path: path.to_path_buf(),
    })?;
    let mut lines: Vec<String> = Vec::new();
    let mut offset = 0u64;
    for raw_line in bytes.split_inclusive(|b| *b == b'\n') {
        let line_offset = offset;
        offset += raw_line.len() as u64;
        let line = String::from_utf8_lossy(raw_line)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        lines.push(line.clone());
        if line.trim().is_empty() {
            continue;
        }
        let fallback_id = crate::session_chat::transcript_fallback_id(path, line_offset);
        for decoded in decode_chat_messages_for_line(agent, &line, &fallback_id) {
            if decoded.id == target_id {
                if !is_forkable_chat_message(&decoded) {
                    return Err(SessionTranscriptExportError::MessageNotForkable);
                }
                return Ok(Some(lines));
            }
        }
    }
    Ok(None)
}

/// Loads `agent`'s transcript truncated right after `target_id` so a handover-seeded fork carries
/// only the conversation up to that message.
fn load_transcript_up_to_message(
    agent: SessionChatTranscriptAgent,
    agent_session_id: Option<&str>,
    agent_session_path: Option<&str>,
    target_id: &str,
    pictures: crate::session_chat::DecodePictures,
) -> Result<(PathBuf, ParsedTranscript), SessionTranscriptExportError> {
    // Grok's chat view follows live `updates.jsonl` (whose message ids are byte offsets into that
    // file), whereas whole-session export reads `chat_history.jsonl`. For a message-anchored fork,
    // decode `updates.jsonl` directly through `target_id` and project its dialog messages into a
    // `ParsedTranscript`, keeping the exact same handover markdown format.
    if agent == SessionChatTranscriptAgent::Grok {
        let updates_path =
            resolve_session_chat_transcript_path(agent, agent_session_id, agent_session_path)
                .ok_or_else(|| SessionTranscriptExportError::TranscriptNotFound {
                    agent,
                    agent_session_id: agent_session_id.map(str::to_string),
                })?;
        let Some(kept_lines) =
            truncate_file_lines_through_message(agent, &updates_path, target_id)?
        else {
            return Err(SessionTranscriptExportError::MessageNotFound);
        };
        let mut builder = TranscriptBuilder::new();
        for (idx, line) in kept_lines.iter().enumerate() {
            let fallback = format!("grok:{idx}");
            if let Some(message) = crate::session_chat::decode_grok_transcript_line(line, &fallback)
            {
                parse_normalized_record(&mut builder, message);
            }
        }
        return Ok((updates_path, builder.finish()));
    }

    let source_path = resolve_export_transcript_path(agent, agent_session_id, agent_session_path)
        .ok_or_else(|| SessionTranscriptExportError::TranscriptNotFound {
        agent,
        agent_session_id: agent_session_id.map(str::to_string),
    })?;
    if agent == SessionChatTranscriptAgent::OpenCode {
        crate::session_chat_opencode::refresh_for_path(&source_path);
    }

    if let Some(kept_lines) = truncate_file_lines_through_message(agent, &source_path, target_id)? {
        // Codex forks stitch ancestor rollouts ahead of the current rollout; include any
        // ancestors ahead of `source_path` so turns before the fork boundary remain available.
        let mut combined = Vec::new();
        if agent == SessionChatTranscriptAgent::Codex {
            for ancestor in crate::session_chat_fork_stitch::codex_fork_ancestor_paths(&source_path)
            {
                if let Some(ancestor_lines) = read_lines_lossy(&ancestor) {
                    combined.extend(ancestor_lines);
                }
            }
        }
        combined.extend(kept_lines);
        let transcript = parse_transcript(agent, &source_path, &combined, pictures);
        return Ok((source_path, transcript));
    }

    // For Codex, the chosen message may live in a stitched ancestor rollout before a prior fork.
    if agent == SessionChatTranscriptAgent::Codex {
        let ancestors = crate::session_chat_fork_stitch::codex_fork_ancestor_paths(&source_path);
        let mut combined = Vec::new();
        for ancestor in ancestors {
            if let Some(kept_lines) =
                truncate_file_lines_through_message(agent, &ancestor, target_id)?
            {
                combined.extend(kept_lines);
                let transcript = parse_transcript(agent, &ancestor, &combined, pictures);
                return Ok((ancestor, transcript));
            }
            if let Some(ancestor_lines) = read_lines_lossy(&ancestor) {
                combined.extend(ancestor_lines);
            }
        }
    }

    Err(SessionTranscriptExportError::MessageNotFound)
}

static DEFAULT_SELECTION: std::sync::LazyLock<SessionTranscriptExportSelection> =
    std::sync::LazyLock::new(SessionTranscriptExportSelection::default);

/// Parse the session's transcript and write the markdown export.
pub fn export_session_transcript(
    request: &SessionTranscriptExportRequest<'_>,
) -> Result<SessionTranscriptExportOutcome, SessionTranscriptExportError> {
    write_export(
        request,
        load_transcript(request, crate::session_chat::DecodePictures::Save)?,
    )
}

fn write_export(
    request: &SessionTranscriptExportRequest<'_>,
    loaded: LoadedTranscript<'_>,
) -> Result<SessionTranscriptExportOutcome, SessionTranscriptExportError> {
    let LoadedTranscript {
        agent,
        source_path,
        transcript,
        selection,
        title,
    } = loaded;
    let rendered_entries = transcript
        .entries
        .iter()
        .filter(|entry| selection.includes(entry.section))
        .count();
    let parts = render_parts(&title, &transcript, selection);
    let turns = parts.turn_count();
    let available = turns.saturating_sub(selection.skip_turns);
    let kept_turns = selection
        .last_turns
        .map_or(available, |last| last.min(available));
    let markdown = parts.assemble_with_skip(selection.last_turns, selection.skip_turns);

    let path = unique_export_path(request.exports_dir, &title, request.session_id)?;
    let (markdown, carried_files) = match request.data_dir {
        Some(data_dir) => {
            let roots = CarryRoots::new(Some(data_dir), request.project_path, &source_path);
            let (head, body) = markdown.split_at(parts.head_len());
            let folder = carried_files_folder(&path);
            let (body, carried) = carry_referenced_files(body, &roots, &folder);
            (
                format!("{head}{}{body}", carried_files_block(&carried)),
                carried,
            )
        }
        None => (markdown, Vec::new()),
    };
    let bytes = markdown.len();
    fs::write(&path, markdown.as_bytes())
        .map_err(|_| SessionTranscriptExportError::WriteFailed { path: path.clone() })?;

    let model = transcript.meta.model.clone();
    Ok(SessionTranscriptExportOutcome {
        path,
        bytes,
        source_path,
        agent,
        rendered_entries,
        parsed_entries: transcript.entries.len(),
        turns,
        kept_turns,
        carried_files,
        model,
    })
}

/*
Claude resumes and compactions continue a conversation in a NEW file that
carries the stale session id in its head records; chat view adopts the
successor, so export has to as well or a resumed session exports the abandoned
half. `owned_session_ids` is empty here on purpose: export is a one-shot read
with no follower registry to consult, and reading a transcript another live
session is bound to is harmless.
*/
fn resolve_export_transcript_path(
    agent: SessionChatTranscriptAgent,
    agent_session_id: Option<&str>,
    agent_session_path: Option<&str>,
) -> Option<PathBuf> {
    /*
    CDXC:AgentProviders 2026-08-22: chat follows grok's live
    `updates.jsonl`, but an export renders a FINISHED conversation, and the
    parser below reads the persisted `chat_history.jsonl` records. Resolve that
    file directly rather than the shared chat path.
    */
    if agent == SessionChatTranscriptAgent::Grok {
        return agent_session_id.and_then(crate::session_chat::find_grok_chat_history);
    }
    let path = resolve_session_chat_transcript_path(agent, agent_session_id, agent_session_path)?;
    if agent != SessionChatTranscriptAgent::Claude {
        return Some(path);
    }
    let Some(session_id) = agent_session_id else {
        return Some(path);
    };
    let last_substantive_ms = last_substantive_transcript_timestamp_ms(&path).unwrap_or_default();
    match find_claude_successor_transcript(session_id, &path, last_substantive_ms, &[]) {
        SessionChatSuccessorOutcome::Found(successor) => Some(successor.path),
        _ => Some(path),
    }
}

#[cfg(test)]
mod cli_name_tests {
    use super::*;

    /// An OMP session's export says OMP, though its transcript is in Pi's format.
    #[test]
    fn an_export_names_the_cli_not_its_transcript_family() {
        assert_eq!(cli_name_beside_family(Some("omp")), Some("OMP"));
        assert_eq!(cli_name_beside_family(Some("pi")), None);
        assert_eq!(cli_name_beside_family(Some("claude")), None);
        assert_eq!(cli_name_beside_family(Some("empryo")), None);
        assert_eq!(cli_name_beside_family(None), None);
    }
}
