use super::*;
use std::sync::OnceLock;
use tokio::sync::Semaphore;

/// CDXC:Docs 2026-09-11 WHY:
/// Directory scans and Git processes can block for milliseconds or longer; they must not occupy the server's async request workers.
/// Bound concurrency before spawning so a burst of refreshes cannot exhaust the blocking pool.
pub(super) async fn handle(
    state: Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body_json: Value,
) -> RoutedResponse {
    if let Some(request) = read_domain_rpc_params(&body_json)
        .ok()
        .and_then(|params| project_docs::browser_link_request(&params))
    {
        // A browser link opens with no gxserver token, so only the user's own apps (this
        // computer's desktop, web and `ghostex open`, a paired phone or computer) may make one;
        // an agent's session token reads files its own way (CDXC:SessionChat 2026-12-05 WHY in
        // server/src/project_docs/browser_link.rs).
        let answer = if caller.is_user_device() {
            let any_file = matches!(
                caller,
                crate::security::Principal::Owner { .. } | crate::security::Principal::LocalAgent
            ) && caller.is_users_own_caller()
                && !request.chat_only;
            browser_link(&state, &request, any_file, caller.is_users_own_caller()).await
        } else {
            project_docs::browser_link_refused(&request)
        };
        return routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            crate::protocol::rpc_success(request_id, answer),
        );
    }
    // A text file or picture outside the project, opened read-only from a chat link (CDXC:Docs
    // 2026-12-10 in server/src/project_docs/chat_file.rs): any path, no "the chat names it" check.
    if let Some(mut request) = read_domain_rpc_params(&body_json)
        .ok()
        .and_then(|params| project_docs::chat_file_request(&params))
    {
        let task_state = state.clone();
        let answer = tokio::task::spawn_blocking(move || {
            // The project's folder, where a missing file is looked for by its names (GitHub #1583).
            if request.refused.is_none() {
                request.project_root = open_gxserver_database(&task_state.paths)
                    .ok()
                    .and_then(|db| {
                        DomainRepository::new(&db, task_state.metadata.server_id.as_str())
                            .get_project(&request.project_id)
                            .ok()
                            .flatten()
                    })
                    .and_then(|project| {
                        project
                            .get("path")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|path| !path.is_empty())
                            .map(std::path::PathBuf::from)
                    });
            }
            let allowed = request.refused.is_none();
            project_docs::run_chat_file_action(&request, allowed)
        })
        .await;
        return match answer {
            Ok(answer) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                crate::protocol::rpc_success(request_id, answer),
            ),
            Err(error) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: format!("Files request failed: {error}"),
                },
            ),
        };
    }
    static SLOTS: OnceLock<Arc<Semaphore>> = OnceLock::new();
    let permit = SLOTS
        .get_or_init(|| Arc::new(Semaphore::new(4)))
        .clone()
        .acquire_owned()
        .await
        .expect("Docs semaphore stays open");
    let task_state = state.clone();
    let task_path = endpoint_path.clone();
    let task_request_id = request_id.clone();
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        handle_domain_http_blocking(
            &task_state,
            task_path,
            task_request_id,
            &body_json,
            |repository, _db, params, _| {
                let project_id = read_project_id(params)?;
                let project = repository.get_project(&project_id)?.ok_or_else(|| {
                    DomainStateError::not_found(format!("Project {project_id} does not exist."))
                })?;
                let project_path = project
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
                    .ok_or_else(|| {
                        DomainStateError::bad_request("Project has no filesystem path.")
                    })?;
                /*
                CDXC:Docs 2026-08-09:
                Docs reads the project's own folder plus its configured Docs
                directory (then the Global Default). Resolving here keeps
                `run_project_docs_action` taking a plain root.

                CDXC:Docs 2026-08-09: a bad Docs directory no longer
                fails the request. It comes back as one unavailable mount inside
                the listing, so the project's own docs still show and the panel
                still names the path that could not be opened.
                */
                let mut response = project_docs::run_project_docs_action(
                    &project_docs::resolve_project_docs_root(&project, project_path),
                    params,
                );
                if let Some(file) = response
                    .as_object_mut()
                    .and_then(|response| response.remove("pageFile"))
                {
                    response["page"] = open_page_file(&task_state, file.as_str().unwrap_or(""));
                }
                Ok(response)
            },
        )
    })
    .await
    {
        Ok(response) => response,
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!("Files request failed: {error}"),
            },
        ),
    }
}

/// The `browserLink` answer (project_docs/browser_link.rs): the project's folder is read from the
/// database, and a file outside it is asked of the session's chat the way Files asks (a file that
/// is itself a link counts only when the chat names its target too), unless `any_file`: the
/// user's apps on this computer's token, which open any file they are asked to. With `library`, the
/// user's own app or phone, a file the Library lists gets a link to that one file, whatever its
/// kind and whether or not the chat still names it: the list is where they pressed it.
async fn browser_link(
    state: &Arc<AppState>,
    request: &project_docs::BrowserLinkRequest,
    any_file: bool,
    library: bool,
) -> Value {
    let project_path = {
        let state = state.clone();
        let project_id = request.project_id.clone();
        let session_id = request.session_id.clone();
        tokio::task::spawn_blocking(move || -> Result<(String, Option<String>), String> {
            let db = open_gxserver_database(&state.paths)
                .map_err(|error| format!("SQLite gxserver state error: {error}"))?;
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            let project = repository
                .get_project(&project_id)
                .ok()
                .flatten()
                .ok_or_else(|| format!("Project {project_id} does not exist."))?;
            // The session's working folder, which a relative link is also read against.
            let working_directory = (!session_id.is_empty())
                .then(|| {
                    repository
                        .get_session(&project_id, &session_id)
                        .ok()
                        .flatten()
                })
                .flatten()
                .and_then(|session| {
                    crate::session_git_status::effective_session_git_cwd(&session, Some(&project))
                });
            project
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(|path| (path.to_string(), working_directory))
                .ok_or_else(|| "Project has no filesystem path.".to_string())
        })
        .await
        .unwrap_or_else(|error| Err(error.to_string()))
    };
    let path = request.path.clone();
    let target = match project_path {
        Ok((project_path, working_directory)) => tokio::task::spawn_blocking(move || {
            let target = project_docs::browser_link_target(
                &project_path,
                working_directory.as_deref(),
                &path,
            );
            if let Err(error) = &target {
                log_file_link_not_opened(&project_path, working_directory.as_deref(), &path, error);
            }
            target
        })
        .await
        .unwrap_or_else(|error| Err(error.to_string())),
        Err(error) => Err(error),
    };
    let named = match &target {
        Ok(project_docs::BrowserLinkTarget::Outside { .. }) if any_file => true,
        Ok(project_docs::BrowserLinkTarget::Outside { named, asked, .. })
            if !request.session_id.is_empty() =>
        {
            let names = |path: String| async move {
                crate::session_files_links::session_names_file(
                    state,
                    &request.project_id,
                    &request.session_id,
                    &path,
                    false,
                )
                .await
            };
            names(named.clone()).await && {
                let path = asked.clone();
                match tokio::task::spawn_blocking(move || project_docs::linked_target(&path)).await
                {
                    Ok(Some(target)) => names(target).await,
                    Ok(None) => true,
                    Err(_) => false,
                }
            }
        }
        _ => false,
    };
    let in_project = matches!(&target, Ok(project_docs::BrowserLinkTarget::Inside { .. }));
    let pressed = std::path::PathBuf::from(&request.path);
    // Of any kind: an archive or a table, which no browser shows, is downloaded.
    if library && !named && !in_project && pressed.is_absolute() {
        let paths = state.paths.clone();
        let link = tokio::task::spawn_blocking(move || {
            crate::library::listed_file(&paths, &pressed)
                .map(|file| crate::file_links::browser_file_link_path(&file))
        })
        .await;
        if let Ok(Some(link)) = link {
            return project_docs::one_file_link_answer(request, link);
        }
    }
    project_docs::browser_link_answer(request, target, named)
}

/// One warning line for a browser link that was refused, saying why without naming folders
/// (`link_check_details`, CDXC:SessionChat 2026-12-11 in packages/paths/src/chat_link.rs).
fn log_file_link_not_opened(
    project_path: &str,
    working_directory: Option<&str>,
    path: &str,
    error: &str,
) {
    let asked = project_docs::expanded_chat_file_path(path);
    let tried: Vec<std::path::PathBuf> = if asked.is_absolute() {
        vec![asked]
    } else {
        std::iter::once(project_path)
            .chain(working_directory)
            .map(|base| std::path::Path::new(base).join(path))
            .collect()
    };
    static LOGGER: OnceLock<crate::logging::GxserverLogger> = OnceLock::new();
    let logger = LOGGER.get_or_init(|| {
        crate::logging::GxserverLogger::new(crate::paths::get_gxserver_paths(None))
    });
    let _ = logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: "sessionChat.fileLinkNotOpened".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(error.to_string()),
        details: Some(ghostex_paths::chat_link::link_check_details(path, &tried)),
    });
}

/// The `openPage` answer: `{id, path, title, answerable}` for a Ghostex page file, `null` for any
/// other file (it opens as it is), or `{error}` when the page could not be made.
fn open_page_file(state: &AppState, file: &str) -> Value {
    match crate::visual_pages::page_for_file(&state.paths.root_dir, std::path::Path::new(file)) {
        Ok(Some(page)) => {
            crate::visual_pages::number_stored_page(state, &page.id);
            json!({
                "id": page.id,
                "path": format!("{}{}", crate::visual_pages::VISUAL_PAGE_ROUTE_PREFIX, page.id),
                "title": page.title,
                "answerable": page.answerable,
            })
        }
        Ok(None) => Value::Null,
        Err(error) => json!({ "error": error }),
    }
}
