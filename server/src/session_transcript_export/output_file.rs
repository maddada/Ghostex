use super::*;

// ---------------------------------------------------------------------------
// Output file
// ---------------------------------------------------------------------------

/// Most bytes of carried files one export's answer holds (`files[].base64Data`).
pub(super) const CARRY_ANSWER_MAX_BYTES: u64 = 32 * 1024 * 1024;

/// `<exports dir>/<title-slug>-<sessionId8>-<yyyyMMdd-HHmmss>.md`, suffixed on
/// collision the same way saved chat attachments are.
pub(super) fn unique_export_path(
    exports_dir: &Path,
    title: &str,
    session_id: &str,
) -> Result<PathBuf, SessionTranscriptExportError> {
    fs::create_dir_all(exports_dir).map_err(|_| {
        SessionTranscriptExportError::ExportsDirectoryUnwritable {
            path: exports_dir.to_path_buf(),
        }
    })?;
    let slug = export_slug(title);
    let session_prefix = export_session_prefix(session_id);
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let base = if session_prefix.is_empty() {
        format!("{slug}-{stamp}")
    } else {
        format!("{slug}-{session_prefix}-{stamp}")
    };
    let first = exports_dir.join(format!("{base}.md"));
    if !first.exists() {
        return Ok(first);
    }
    for index in 2..UNIQUE_EXPORT_PATH_ATTEMPTS {
        let candidate = exports_dir.join(format!("{base}-{index}.md"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Ok(exports_dir.join(format!("{base}-{}.md", std::process::id())))
}

fn export_slug(title: &str) -> String {
    let mut slug = String::new();
    let mut previous_dash = false;
    for character in title.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
            previous_dash = false;
        } else if !previous_dash {
            slug.push('-');
            previous_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        return "session".to_string();
    }
    trimmed
        .chars()
        .take(EXPORT_FILE_NAME_SLUG_MAX_CHARS)
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn export_session_prefix(session_id: &str) -> String {
    session_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(EXPORT_SESSION_ID_PREFIX_CHARS)
        .collect::<String>()
        .to_ascii_lowercase()
}

/*
CDXC:TranscriptExport 2026-08-20:
exportSessionTranscript renders a session's agent transcript into a markdown
file under `<app data dir>/exports` and answers with its absolute path on THIS
machine. The transcript only exists where the agent runs, so every client
(gpui, web, mobile, the CLI) calls this over its per-machine RPC and a remote
session's export lands on the remote machine next to the transcript it came
from.

Failures stay structured and never degrade into a partial file: an unsupported
agent, a session that has not reported an agent session id yet, and a
transcript with nothing to render each surface their own error code, because a
half transcript handed to the next agent is worse than a clear refusal.
*/
pub(crate) async fn handle_export_session_transcript_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    handle_session_transcript_http(state, endpoint_path, request_id, body, false).await
}

/*
CDXC:TranscriptExport 2026-11-03 DECISION:
User (Q1156): the History slider shows "10 of 120 turns · about 9k tokens (the whole is 87k)". countSessionTranscriptTurns answers the conversation's turns and the file's size for every "last N" under the asked-for Include, from the same parse and render as the export, and writes nothing. It is its own endpoint rather than a flag on the export because a computer from before it ignores flags it doesn't know and would write a file; it refuses an endpoint it doesn't know, which tells the client to hide the slider.
*/
pub(crate) async fn handle_count_session_transcript_turns_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    handle_session_transcript_http(state, endpoint_path, request_id, body, true).await
}

async fn handle_session_transcript_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    count_only: bool,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let project_id = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    if project_id.is_empty() || session_id.is_empty() {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "invalidParams",
                message: "exportSessionTranscript requires projectId and sessionId.".to_string(),
            },
        );
    }

    /*
    CDXC:TranscriptExport 2026-08-24:
    The export dialog's include-toggles arrive as three optional booleans.
    Absent params keep the historical default selection (commands and patches
    in, reasoning out), so older clients and the CLI export exactly what they
    always did.
    */
    let include_commands = params
        .get("includeCommands")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let include_patches = params
        .get("includePatches")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let include_reasoning = params
        .get("includeReasoning")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    /*
    CDXC:TranscriptExport 2026-10-25 WHY:
    A handoff can start the follow-up session on ANOTHER computer, where this machine's
    path means nothing. `includeMarkdown` answers the file's text as well, so the client can
    carry it to the target machine (`saveSessionChatAttachment` there) without a
    machine-to-machine path. Absent, the answer is unchanged.
    */
    let include_markdown = params
        .get("includeMarkdown")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    /*
    CDXC:TranscriptExport 2026-11-03 DECISION:
    User (Q1150 to Q1156): Include's History slider picks how many of the last turns a handoff carries, and the dialog shows "10 of 120 turns · about 9k tokens". `lastTurns` limits the file (absent: all of it, so older clients export what they always did).
    */
    let preset = params
        .get("preset")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let final_answer_only = params
        .get("finalAnswerOnly")
        .and_then(Value::as_bool)
        .unwrap_or(preset.eq_ignore_ascii_case("prompts_and_answers"));
    let skip_turns = params
        .get("skipTurns")
        .and_then(Value::as_u64)
        .map(|turns| turns as usize)
        .unwrap_or(0);
    let last_turns = params
        .get("lastTurns")
        .and_then(Value::as_u64)
        .map(|turns| turns as usize);
    let up_to_message_id = params
        .get("upToMessageId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    let resolved = (|| {
        let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let session = repository
            .get_session(&project_id, &session_id)?
            .ok_or_else(|| DomainStateError {
                code: "notFound",
                message: "The session no longer exists.".to_string(),
            })?;
        // A failed read fails the export: answering without `coordinator` would read as "not an
        // orchestrator" and hand it off as a plain session. For the pinned Chief chat, mark
        // `isChief` instead of emitting `coordinator` so clients cannot accidentally hand off
        // Chief into a duplicate unpinned coordinator (GitHub #1604).
        let is_chief = crate::chief::read_record(&db)
            .is_some_and(|c| c.project_id == project_id && c.session_id == session_id);
        let coordinator = if is_chief {
            None
        } else {
            crate::coordinators::read_coordinator(&db, &project_id, &session_id)?
        };
        let project_path = repository.get_project(&project_id)?.and_then(|project| {
            project
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
        });
        Ok::<_, DomainStateError>((
            session_chat_agent_for_session(&session),
            read_runtime_text(&session, "agentSessionId"),
            read_runtime_text(&session, "agentSessionPath"),
            read_session_text(&session, "title"),
            coordinator,
            is_chief,
            project_path,
        ))
    })();
    let (agent, agent_session_id, agent_session_path, title, coordinator, is_chief, project_path) =
        match resolved {
            Ok(resolved) => resolved,
            Err(error) => return domain_error_response(endpoint_path, request_id, error),
        };

    // Parsing a long transcript and writing the export are both blocking file
    // work, exactly like the readSessionChat tail read.
    let response_agent = agent.clone();
    let exports_dir = state.paths.app_data_dir.join("exports");
    let export_session_id = session_id.clone();
    let selection = if preset.eq_ignore_ascii_case("prompts_and_answers") {
        crate::session_transcript_export::SessionTranscriptExportSelection::prompts_and_answers()
            .with_last_turns(last_turns)
            .with_skip_turns(skip_turns)
            .with_up_to_message_id(up_to_message_id)
    } else {
        crate::session_transcript_export::SessionTranscriptExportSelection::from_include_toggles(
            include_commands,
            include_patches,
            include_reasoning,
        )
        .with_final_answer_only(final_answer_only)
        .with_last_turns(last_turns)
        .with_skip_turns(skip_turns)
        .with_up_to_message_id(up_to_message_id)
    };
    if count_only {
        let counted = tokio::task::spawn_blocking(move || {
            crate::session_transcript_export::count_session_transcript(
                &crate::session_transcript_export::SessionTranscriptExportRequest {
                    agent: agent.as_deref(),
                    agent_session_id: agent_session_id.as_deref(),
                    agent_session_path: agent_session_path.as_deref(),
                    session_id: &export_session_id,
                    session_title: title.as_deref(),
                    exports_dir: &exports_dir,
                    selection: Some(&selection),
                    data_dir: None,
                    project_path: None,
                },
            )
        })
        .await;
        return match counted {
            Ok(Ok(counts)) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(
                    request_id,
                    json!({
                        "turns": counts.turns,
                        "bytes": counts.whole_bytes,
                        "lastTurnsBytes": counts.last_turns_bytes,
                    }),
                ),
            ),
            Ok(Err(error)) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: error.code(),
                    message: error.to_string(),
                },
            ),
            Err(_) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: "The transcript count did not finish.".to_string(),
                },
            ),
        };
    }
    let data_dir = state.paths.app_data_dir.clone();
    let exported = match tokio::task::spawn_blocking(move || {
        crate::session_transcript_export::export_session_transcript(
            &crate::session_transcript_export::SessionTranscriptExportRequest {
                agent: agent.as_deref(),
                agent_session_id: agent_session_id.as_deref(),
                agent_session_path: agent_session_path.as_deref(),
                session_id: &export_session_id,
                session_title: title.as_deref(),
                exports_dir: &exports_dir,
                selection: Some(&selection),
                data_dir: Some(&data_dir),
                project_path: project_path.as_deref(),
            },
        )
    })
    .await
    {
        Ok(exported) => exported,
        Err(_) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: "The transcript export did not finish.".to_string(),
                },
            );
        }
    };
    let outcome = match exported {
        Ok(outcome) => outcome,
        Err(error) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: error.code(),
                    message: error.to_string(),
                },
            );
        }
    };

    let mut result = Map::new();
    result.insert("path".to_string(), json!(outcome.path.to_string_lossy()));
    result.insert("bytes".to_string(), json!(outcome.bytes));
    result.insert(
        "sourcePath".to_string(),
        json!(outcome.source_path.to_string_lossy()),
    );
    result.insert(
        "renderedEntries".to_string(),
        json!(outcome.rendered_entries),
    );
    result.insert("parsedEntries".to_string(), json!(outcome.parsed_entries));
    result.insert("turns".to_string(), json!(outcome.turns));
    result.insert("keptTurns".to_string(), json!(outcome.kept_turns));
    if let Some(agent) = response_agent.as_deref() {
        result.insert("agent".to_string(), json!(agent));
    }
    if is_chief {
        result.insert("isChief".to_string(), json!(true));
        result.insert("chiefTransitionRequired".to_string(), json!(true));
    }
    if let Some(coordinator) = coordinator {
        result.insert(
            "coordinator".to_string(),
            json!({
                "goal": coordinator.goal,
                "instructions": coordinator.instructions,
            }),
        );
    }
    /*
    CDXC:TranscriptExport 2026-11-06 WHY:
    `files` lists the copies of the files the transcript names (`carry_files.rs`), each with the
    path its links now use. With `includeMarkdown` each also carries its bytes (`base64Data`), up to
    `CARRY_ANSWER_MAX_BYTES` in all, so a client handing off to another computer saves them there
    and points the links at those copies; one past the budget comes without it and its link stays.
    */
    let mut answer_budget = CARRY_ANSWER_MAX_BYTES;
    let mut files = Vec::new();
    for file in &outcome.carried_files {
        let mut entry = json!({
            "path": file.path.to_string_lossy(),
            "original": file.original,
            "bytes": file.bytes,
        });
        if include_markdown && file.bytes <= answer_budget {
            let path = file.path.clone();
            if let Ok(Ok(bytes)) = tokio::task::spawn_blocking(move || fs::read(path)).await {
                answer_budget -= file.bytes;
                entry["base64Data"] = json!(base64::Engine::encode(
                    &base64::engine::general_purpose::STANDARD,
                    bytes
                ));
            }
        }
        files.push(entry);
    }
    result.insert("files".to_string(), Value::Array(files));
    if include_markdown {
        let path = outcome.path.clone();
        match tokio::task::spawn_blocking(move || fs::read_to_string(path)).await {
            Ok(Ok(markdown)) => {
                result.insert("markdown".to_string(), json!(markdown));
            }
            _ => {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "internalError",
                        message: "The exported transcript could not be read back.".to_string(),
                    },
                );
            }
        }
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, Value::Object(result)),
    )
}
