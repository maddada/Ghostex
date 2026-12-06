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
            browser_link(&state, &request, any_file).await
        } else {
            project_docs::browser_link_refused(&request)
        };
        return routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            crate::protocol::rpc_success(request_id, answer),
        );
    }
    // A text file or picture the session's chat linked to, outside the project (CDXC:Docs
    // 2026-11-07 and 2026-11-11 in server/src/project_docs/chat_file.rs): opened only when that
    // chat names it.
    if let Some(request) = read_domain_rpc_params(&body_json)
        .ok()
        .and_then(|params| project_docs::chat_file_request(&params))
    {
        // A refused path (a network share) is answered without asking the chat or the disk, and
        // only the Files view's frequent `stat` may use a remembered answer.
        let remembered = request.action == "stat";
        let names = |path: String| {
            let state = state.clone();
            let (project_id, session_id) = (request.project_id.clone(), request.session_id.clone());
            async move {
                crate::session_files_links::session_names_file(
                    &state,
                    &project_id,
                    &session_id,
                    &path,
                    remembered,
                )
                .await
            }
        };
        let named = request.refused.is_none() && names(request.path.clone()).await && {
            // A file that is itself a link counts only when the chat names its target too.
            let path = request.path.clone();
            match tokio::task::spawn_blocking(move || project_docs::linked_target(&path)).await {
                Ok(Some(target)) => names(target).await,
                Ok(None) => true,
                Err(_) => false,
            }
        };
        let answer = tokio::task::spawn_blocking(move || {
            project_docs::run_chat_file_action(&request, named)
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
        handle_domain_http(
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
/// user's apps on this computer's token, which open any file they are asked to.
async fn browser_link(
    state: &Arc<AppState>,
    request: &project_docs::BrowserLinkRequest,
    any_file: bool,
) -> Value {
    let project_path = {
        let state = state.clone();
        let project_id = request.project_id.clone();
        tokio::task::spawn_blocking(move || -> Result<String, String> {
            let db = open_gxserver_database(&state.paths)
                .map_err(|error| format!("SQLite gxserver state error: {error}"))?;
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            let project = repository
                .get_project(&project_id)
                .ok()
                .flatten()
                .ok_or_else(|| format!("Project {project_id} does not exist."))?;
            project
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_string)
                .ok_or_else(|| "Project has no filesystem path.".to_string())
        })
        .await
        .unwrap_or_else(|error| Err(error.to_string()))
    };
    let path = request.path.clone();
    let target = match project_path {
        Ok(project_path) => tokio::task::spawn_blocking(move || {
            project_docs::browser_link_target(&project_path, &path)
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
    project_docs::browser_link_answer(request, target, named)
}

/// The `openPage` answer: `{id, path, title, answerable}` for a Ghostex page file, `null` for any
/// other file (it opens as it is), or `{error}` when the page could not be made.
fn open_page_file(state: &AppState, file: &str) -> Value {
    match crate::visual_pages::page_for_file(&state.paths.root_dir, std::path::Path::new(file)) {
        Ok(Some(page)) => json!({
            "id": page.id,
            "path": format!("{}{}", crate::visual_pages::VISUAL_PAGE_ROUTE_PREFIX, page.id),
            "title": page.title,
            "answerable": page.answerable,
        }),
        Ok(None) => Value::Null,
        Err(error) => json!({ "error": error }),
    }
}
