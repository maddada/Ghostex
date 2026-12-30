//! Import Chats over HTTP: `/api/scanImportableChats` (the import screen's live counts),
//! `/api/startChatImport` (runs the import as a job) and `/api/readChatImportProgress`. What to
//! import is `crate::chat_import`; making each chat a session is this file, the same steps
//! `/api/createSession` takes (identity, the parked project brought back, the sidebar delta).
//!
//! SEE-ALSO: server/src/chat_import/mod.rs (the CDXC:ChatImport decision),
//! apps/desktop (the import screen, ☰ row, sidebar card and onboarding step).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::*;

use crate::chat_import::{
    self, project_key, select, summarize, write_read_only_transcript, Candidate, Filters, Known,
    Locations, OsLayout, IMPORTED_FROM_KEY, READ_ONLY_KEY,
};

pub(crate) const SCAN_IMPORTABLE_CHATS: &str = "/api/scanImportableChats";
pub(crate) const START_CHAT_IMPORT: &str = "/api/startChatImport";
pub(crate) const READ_CHAT_IMPORT_PROGRESS: &str = "/api/readChatImportProgress";

/// The running or last import, for the progress bar.
#[derive(Clone, Default)]
struct Progress {
    job: u64,
    state: &'static str,
    total: usize,
    done: usize,
    imported: usize,
    read_only: usize,
    refreshed: usize,
    skipped: usize,
    failed: usize,
    errors: Vec<String>,
    sessions: Vec<(String, String)>,
}

impl Progress {
    fn json(&self) -> Value {
        json!({
            "jobId": self.job,
            "state": if self.state.is_empty() { "idle" } else { self.state },
            "total": self.total,
            "done": self.done,
            "imported": self.imported,
            "readOnly": self.read_only,
            "refreshed": self.refreshed,
            "skipped": self.skipped,
            "failed": self.failed,
            "errors": self.errors,
            "sessions": self.sessions.iter().map(|(project_id, session_id)| {
                json!({ "projectId": project_id, "sessionId": session_id })
            }).collect::<Vec<_>>(),
        })
    }
}

fn progress() -> &'static Mutex<Progress> {
    static PROGRESS: OnceLock<Mutex<Progress>> = OnceLock::new();
    PROGRESS.get_or_init(Default::default)
}

fn read_progress() -> Progress {
    progress().lock().map(|p| p.clone()).unwrap_or_default()
}

fn update_progress(change: impl FnOnce(&mut Progress)) {
    if let Ok(mut current) = progress().lock() {
        change(&mut current);
    }
}

/// The folders to read: this computer's, or (a test copy of Ghostex only) another OS's layout
/// under the same home, so the Windows and Linux folders can be checked with fixtures.
fn locations_for(params: &Map<String, Value>) -> Locations {
    let here = Locations::this_computer();
    let asked = params
        .get("osLayout")
        .and_then(Value::as_str)
        .and_then(OsLayout::parse)
        .filter(|layout| *layout != here.layout && ghostex_owner_keys::opted_in_to_file_store());
    match asked {
        Some(layout) => {
            Locations::for_layout(layout, &here.home, true, &|name| std::env::var_os(name))
        }
        None => here,
    }
}

pub(crate) async fn handle_chat_import_http(
    state: &AppState,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: Value,
) -> RoutedResponse {
    // Read here: the request's caller does not follow it onto the worker thread.
    let users_own_caller = caller.is_users_own_caller();
    let worker_state = state.clone();
    let worker_endpoint = endpoint_path.clone();
    let worker_request_id = request_id.clone();
    match tokio::task::spawn_blocking(move || {
        handle_domain_http_blocking(
            &worker_state,
            worker_endpoint.clone(),
            worker_request_id,
            &body,
            |_repository, db, params, _| match worker_endpoint.as_str() {
                SCAN_IMPORTABLE_CHATS => scan(&worker_state, db, params),
                START_CHAT_IMPORT => start(&worker_state, users_own_caller, db, params),
                _ => Ok(read_progress().json()),
            },
        )
    })
    .await
    {
        Ok(response) => response,
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError::corrupt_state(format!("Import Chats failed: {error}")),
        ),
    }
}

fn scan(
    state: &AppState,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let filters = Filters::read(params);
    let allowed = crate::agent_data_access::outside_chats_allowed(&state.paths);
    let has_imported = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM chat_import_receipts)",
            [],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false);
    let mut answer = if allowed {
        let locations = locations_for(params);
        let refresh = params.get("refresh").and_then(Value::as_bool) == Some(true);
        let discovery = chat_import::discover(db, &locations, refresh)?;
        summarize(&discovery, &Known::read(db)?, &filters, true)
    } else {
        // Read chats from outside Ghostex is off (Settings > Accounts): nothing is read.
        json!({ "allowed": false, "detected": false, "sources": [], "projects": [], "chats": 0 })
    };
    answer["hasImported"] = json!(has_imported);
    answer["progress"] = read_progress().json();
    Ok(answer)
}

/// Why an agent's import stops here, or `None` when it may go on.
///
/// CDXC:ChatImport 2026-12-25 WHY:
/// The user found old chats in the sidebar that they never imported. A thread's test script loaded the environment of a test server that had not started, so its `ghostex import-chats run --range all` reached the user's real Ghostex and imported 1,315 chats. An import started from a Ghostex session, or by another computer's agents, now stops until it is repeated with `confirm` naming this gxserver and how many chats it takes, so a script written for another Ghostex can't confirm it by accident. The user's own app, phone and terminal import as before.
fn unconfirmed_import(
    state: &AppState,
    params: &Map<String, Value>,
    chosen: &[(Candidate, bool)],
) -> Option<DomainStateError> {
    if chosen.is_empty() {
        return None;
    }
    let server_id = state.metadata.server_id.as_str();
    let total = chosen.len();
    let expected = format!("{server_id}:{total}");
    if params.get("confirm").and_then(Value::as_str) == Some(expected.as_str()) {
        return None;
    }
    let folders = chosen
        .iter()
        .map(|(candidate, _)| candidate.project_key())
        .collect::<std::collections::HashSet<_>>()
        .len();
    let computer = crate::remote_access::identity::host_name()
        .map(|name| format!(" on {name}"))
        .unwrap_or_default();
    Some(DomainStateError::bad_request(format!(
        "Nothing was imported. This would bring {total} {} from {folders} {} into the sidebar of the Ghostex{computer} (server {server_id}, state in {}). If the user asked for exactly this, run the same command again with --confirm {expected}. If this is a test, check that the state folder is your test server's; if it is not, that server did not start or its env.sh was not loaded.",
        if total == 1 { "chat" } else { "chats" },
        if folders == 1 { "folder" } else { "folders" },
        state.paths.root_dir.display(),
    )))
}

fn start(
    state: &AppState,
    users_own_caller: bool,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    if !crate::agent_data_access::outside_chats_allowed(&state.paths) {
        return Err(DomainStateError::bad_request(
            "Read chats from outside Ghostex is off in Settings > Accounts, so nothing can be imported.",
        ));
    }
    let choose = || -> Result<Vec<(Candidate, bool)>, DomainStateError> {
        let filters = Filters::read(params);
        let locations = locations_for(params);
        let refresh = params.get("refresh").and_then(Value::as_bool) == Some(true);
        let discovery = chat_import::discover(db, &locations, refresh)?;
        let known = Known::read(db)?;
        Ok(select(&discovery, &known, &filters)
            .into_iter()
            .map(|(candidate, already)| (candidate.clone(), already))
            .collect())
    };
    if !users_own_caller {
        if let Some(stop) = unconfirmed_import(state, params, &choose()?) {
            return Err(stop);
        }
    }
    // The job is claimed under the same lock that checks for one, so two starts at once (the
    // computer and the phone, a double click) can't both import the same chats.
    let job = {
        let mut current = progress()
            .lock()
            .map_err(|_| DomainStateError::corrupt_state("Import Chats state is unavailable."))?;
        if current.state == "running" {
            return Err(DomainStateError::bad_request(
                "An import is already running.",
            ));
        }
        let job = current.job + 1;
        *current = Progress {
            job,
            state: "running",
            ..Default::default()
        };
        job
    };
    let chosen = match choose() {
        Ok(chosen) => chosen,
        Err(error) => {
            update_progress(|progress| {
                progress.state = "failed";
                progress.errors.push(error.message.clone());
            });
            return Err(error);
        }
    };
    let total = chosen.len();
    update_progress(|progress| progress.total = total);
    let worker = state.clone();
    std::thread::Builder::new()
        .name("chat-import".to_string())
        .spawn(move || run(&worker, chosen))
        .map_err(|error| {
            update_progress(|progress| progress.state = "failed");
            DomainStateError::corrupt_state(error.to_string())
        })?;
    Ok(json!({ "jobId": job, "total": total }))
}

fn run(state: &AppState, chosen: Vec<(Candidate, bool)>) {
    let outcome = (|| -> Result<(), DomainStateError> {
        let db = open_gxserver_database(&state.paths)
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let mut projects: HashMap<String, Value> = repository
            .list_projects_without_session_history()?
            .into_iter()
            .filter_map(|project| Some((project_key(project.get("path")?.as_str()?), project)))
            .collect();
        for (candidate, already) in chosen {
            let result = if already {
                refresh_one(state, &db, &repository, &candidate)
            } else {
                import_one(state, &db, &repository, &mut projects, &candidate)
            };
            update_progress(|progress| {
                progress.done += 1;
                match result {
                    Ok(Imported::Created {
                        project_id,
                        session_id,
                        read_only,
                    }) => {
                        progress.imported += 1;
                        if read_only {
                            progress.read_only += 1;
                        }
                        progress.sessions.push((project_id, session_id));
                    }
                    Ok(Imported::Refreshed) => progress.refreshed += 1,
                    Ok(Imported::Skipped) => progress.skipped += 1,
                    Err(error) => {
                        progress.failed += 1;
                        if progress.errors.len() < 20 {
                            progress
                                .errors
                                .push(format!("{}: {}", candidate.title, error.message));
                        }
                    }
                }
            });
        }
        Ok(())
    })();
    chat_import::forget_discovery();
    update_progress(|progress| {
        progress.state = match &outcome {
            Ok(()) => "done",
            Err(error) => {
                progress.errors.push(error.message.clone());
                "failed"
            }
        }
    });
}

enum Imported {
    Created {
        project_id: String,
        session_id: String,
        read_only: bool,
    },
    Refreshed,
    Skipped,
}

fn import_one(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    projects: &mut HashMap<String, Value>,
    candidate: &Candidate,
) -> Result<Imported, DomainStateError> {
    let read_only = !candidate.resumable();
    let transcript = match (&candidate.transcript, read_only) {
        (Some(path), _) => path.clone(),
        (None, true) if candidate.t3.is_some() => {
            write_read_only_transcript(&state.paths.app_data_dir, candidate)
                .map_err(DomainStateError::corrupt_state)?
        }
        (None, _) => {
            return Err(DomainStateError::bad_request(
                "This chat has nothing left on this computer to show.",
            ))
        }
    };
    let key = candidate.project_key();
    let project = match projects.get(&key) {
        Some(project) => project.clone(),
        None => {
            let name = std::path::Path::new(candidate.cwd.trim_end_matches(['/', '\\']))
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(&candidate.cwd)
                .to_string();
            // Made parked, as outside-chat discovery makes them; the new session brings it out.
            let project = repository.create_project(
                json!({ "name": name, "path": candidate.cwd, "isRecentProject": true })
                    .as_object()
                    .expect("object"),
            )?;
            projects.insert(key, project.clone());
            project
        }
    };
    let project_id = project["projectId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let updated = candidate
        .updated
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut runtime = Map::new();
    runtime.insert(IMPORTED_FROM_KEY.into(), json!(candidate.source.id()));
    runtime.insert(
        "agentSessionPath".into(),
        json!(transcript.to_string_lossy()),
    );
    if crate::agents::subworker_links::transcript_opened_by_agent(&transcript) {
        runtime.insert(
            crate::agents::subworker_links::OPENED_BY_AGENT_KEY.into(),
            json!(true),
        );
    }
    runtime.insert("titleSource".into(), json!("user"));
    runtime.insert("agentActivity".into(), json!("idle"));
    // The tidy pass treats it as one the user just took out (as a restore does) and leaves it.
    runtime.insert("autoPark".into(), json!({ "activityAt": updated }));
    if read_only {
        runtime.insert(READ_ONLY_KEY.into(), json!(true));
    } else if let Some(id) = &candidate.agent_session_id {
        runtime.insert("agentSessionId".into(), json!(id));
        // A chat in another Claude Code folder (`~/.claude-profiles/*`, `CLAUDE_CONFIG_DIR`) resumes
        // with that folder, through the outside-chat resume (agents/resume_plan.rs).
        // One an account keeps apart belongs to that account from the start.
        let claimed = crate::accounts::apart::claim(db, &mut runtime).unwrap_or(false);
        if let Some(home) = candidate.agent_home.as_ref().filter(|_| !claimed) {
            runtime.insert("externalSession".into(), json!(true));
            runtime.insert("externalAgentHome".into(), json!(home.to_string_lossy()));
        }
    }
    // CDXC:ChatImport 2026-12-17 WHY: an imported chat is written asleep with its daemon missing, so
    // it starts only when opened. Written `running` with no provider state it read as awake until a
    // probe, and the desktop's tabs started every one: 350 imported chats were 350 agents at once on
    // Windows (GitHub #1738).
    let params = json!({
        "projectId": project_id,
        "kind": "terminal",
        "surface": "workspace",
        "agentId": candidate.agent,
        "title": candidate.title,
        "cwd": candidate.cwd,
        "lifecycleState": "sleeping",
        "providerState": { "lifecycleState": "missing", "probedAt": updated },
        "createdAt": updated,
        "lastActiveAt": updated,
        "runtimeSettings": runtime,
    });
    let params = params.as_object().expect("object");
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
        .map_err(crate::domain::sql_error)?;
    let created = if read_only {
        repository.import_read_only_chat_session(params)?
    } else {
        repository.create_session(params, false)?
    };
    let session = crate::agents::apply_created_session_identity(repository, &created, params)?;
    let session_id = session["sessionId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    db.execute(
        "INSERT OR REPLACE INTO chat_import_receipts \
         (source, nativeId, agentSessionId, projectId, sessionId, readOnly, importedAt) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![
            candidate.source.id(),
            candidate.native_id,
            candidate.agent_session_id,
            project_id,
            session_id,
            read_only,
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        ],
    )
    .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    retire_outside_history(db, repository, candidate)?;
    tx.commit().map_err(crate::domain::sql_error)?;
    restore_parked_project_for_new_session(state, db, repository, &project_id)?;
    schedule_presentation_session_delta(state, db, repository, &project_id, &session_id)?;
    Ok(Imported::Created {
        project_id,
        session_id,
        read_only,
    })
}

/// The chat is now in the sidebar: the closed outside-chat history row Quick Access's discovery
/// may have made for it goes, and discovery's receipt keeps it from coming back.
fn retire_outside_history(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    candidate: &Candidate,
) -> Result<(), DomainStateError> {
    let Some(id) = candidate.agent_session_id.as_deref() else {
        return Ok(());
    };
    let error = |error: rusqlite::Error| DomainStateError::corrupt_state(error.to_string());
    db.execute_batch("CREATE TABLE IF NOT EXISTS external_session_receipts (agent TEXT NOT NULL, conversationId TEXT NOT NULL, PRIMARY KEY(agent, conversationId))").map_err(error)?;
    db.execute(
        "INSERT OR IGNORE INTO external_session_receipts (agent, conversationId) VALUES (?1, ?2)",
        (&candidate.agent, id),
    )
    .map_err(error)?;
    let rows: Vec<(String, String)> = {
        let mut statement = db
            .prepare(
                "SELECT projectId, sessionId FROM sessions WHERE lifecycleState = 'stopped' \
                 AND json_type(runtimeSettingsJson, '$.externalSession') = 'true' \
                 AND lower(json_extract(runtimeSettingsJson, '$.agentSessionId')) = ?1",
            )
            .map_err(error)?;
        let rows = statement
            .query_map([id.to_lowercase()], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(error)?;
        rows.collect::<Result<_, _>>().map_err(error)?
    };
    for (project_id, session_id) in rows {
        repository.remove_session(
            json!({ "projectId": project_id, "sessionId": session_id })
                .as_object()
                .expect("object"),
        )?;
    }
    Ok(())
}

/// Skip duplicates off: a chat imported before gets its current title and, when it is a
/// read-only T3 Code copy, its new messages; it is never imported a second time.
fn refresh_one(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    candidate: &Candidate,
) -> Result<Imported, DomainStateError> {
    let receipt: Option<(String, String, bool)> = db
        .query_row(
            "SELECT projectId, sessionId, readOnly FROM chat_import_receipts \
             WHERE source = ?1 AND nativeId = ?2",
            (candidate.source.id(), &candidate.native_id),
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok();
    // In Ghostex some other way (a chat Ghostex started): nothing to refresh.
    let Some((project_id, session_id, read_only)) = receipt else {
        return Ok(Imported::Skipped);
    };
    if repository.get_session(&project_id, &session_id)?.is_none() {
        return Ok(Imported::Skipped);
    }
    if read_only && candidate.transcript.is_none() && candidate.t3.is_some() {
        write_read_only_transcript(&state.paths.app_data_dir, candidate)
            .map_err(DomainStateError::corrupt_state)?;
    }
    repository.update_session(
        json!({ "projectId": project_id, "sessionId": session_id, "title": candidate.title })
            .as_object()
            .expect("object"),
    )?;
    schedule_presentation_session_delta(state, db, repository, &project_id, &session_id)?;
    Ok(Imported::Refreshed)
}
