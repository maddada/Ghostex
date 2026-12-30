//! The apps' calls. A path never comes from the caller except in `saveToLibrary`, which the app
//! that just saved the file makes on its own computer.
//!
//! CDXC:Library 2026-12-30 WHY:
//! The user's own apps do everything here. An agent may read the list, but not from a chat an outsider writes in (a GBot API chat, one shared with a guest), nor with the computer's own token while it names a chat: an answer there would show an outsider the files of every project. Guests, extensions and other computers' agents get nothing. Opening a file goes through the calls that exist (`readSessionChatImage`, `openSessionFileLink`, `browserLink`, `/visual/<id>`) with their own checks; there is no route here that hands out a file.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::http::StatusCode;
use ghostex_paths::agents_folder::{AGENTS_FOLDER_NAME, AGENTS_FOLDER_SETTING};
use serde_json::{json, Map, Value};

use super::index::Index;
use super::listing::{self, Asked};
use super::worker::{self, Job};
use super::{actions, copying, place, small_pictures};
use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

const READ: &str = "/api/readLibrary";
const READ_ITEMS: &str = "/api/readLibraryItems";
const READ_PICTURES: &str = "/api/readLibraryPictures";
const READ_FOLDER: &str = "/api/readAgentsFolder";
const RENAME: &str = "/api/renameLibraryItem";
const DELETE: &str = "/api/deleteLibraryItems";
const PUT_BACK: &str = "/api/putBackLibraryItems";
const SAVE: &str = "/api/saveToLibrary";

pub(crate) const LIBRARY_ENDPOINTS: [&str; 8] = [
    READ,
    READ_ITEMS,
    READ_PICTURES,
    READ_FOLDER,
    RENAME,
    DELETE,
    PUT_BACK,
    SAVE,
];
/// Deleted with one press at most.
const MOST_DELETED: usize = 500;

pub(crate) fn is_library_endpoint(path: &str) -> bool {
    LIBRARY_ENDPOINTS.contains(&path)
}

fn refused(message: &str) -> DomainStateError {
    DomainStateError {
        code: "forbidden",
        message: message.to_string(),
    }
}

/// Who asks. `is_user` and `names_chat` are known only while the request itself is served, not on
/// the thread that answers it.
struct Asker {
    caller: Principal,
    /// One of the user's own apps.
    is_user: bool,
    /// The call came with this computer's token file and says it runs in a chat: a chat's call
    /// without its own token, so nobody knows whether an outsider writes there.
    names_chat: bool,
}

/// Whether `asker` may read the list. BLOCKING for an agent.
fn may_list(state: &AppState, asker: &Asker) -> bool {
    match &asker.caller {
        Principal::Owner { .. } | Principal::Device { .. } => true,
        Principal::LocalAgent => !asker.names_chat,
        Principal::Session {
            project_id,
            session_id,
            ..
        } => {
            !crate::gbots::is_api_chat_session(state, project_id, session_id)
                && crate::collab_shim::registry::for_chat(project_id, session_id).is_none()
        }
        Principal::Peer { .. }
        | Principal::Guest { .. }
        | Principal::Extension { .. }
        | Principal::Anonymous => false,
    }
}

pub(crate) async fn handle_library_http(
    state: Arc<AppState>,
    path: &str,
    body_json: Value,
    request_id: String,
    caller: &Principal,
) -> RoutedResponse {
    let endpoint = path.to_string();
    let asker = Asker {
        caller: caller.clone(),
        is_user: caller.is_users_own_caller(),
        names_chat: crate::audit::token_file_names_session(),
    };
    let params = body_json.get("params").cloned().unwrap_or(json!({}));
    let answer = {
        let endpoint = endpoint.clone();
        tokio::task::spawn_blocking(move || answer(&state, &endpoint, &params, &asker)).await
    };
    let answer = answer.unwrap_or_else(|_| {
        Err(DomainStateError {
            code: "internalError",
            message: "Couldn't read the Library.".to_string(),
        })
    });
    match answer {
        Ok(value) => routed_json(
            Some(endpoint),
            StatusCode::OK,
            rpc_success(request_id, value),
        ),
        Err(error) => domain_error_response(endpoint, request_id, error),
    }
}

fn answer(
    state: &AppState,
    endpoint: &str,
    params: &Value,
    asker: &Asker,
) -> Result<Value, DomainStateError> {
    let changes = [RENAME, DELETE, PUT_BACK, SAVE].contains(&endpoint);
    if changes && !asker.is_user {
        return Err(refused(
            "Only you can change what is in your Agents folder.",
        ));
    }
    if !changes && !may_list(state, asker) {
        return Err(refused("This chat can't read the Library."));
    }
    let paths = &state.paths;
    match endpoint {
        READ_FOLDER => return Ok(folder_answer(state, params)),
        SAVE => {
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .ok_or_else(|| {
                    DomainStateError::bad_request("saveToLibrary requires a full path.")
                })?;
            worker::send(Job::Saved {
                path,
                source: "capture",
            });
            return Ok(json!({ "accepted": true }));
        }
        READ => worker::send(Job::Look),
        _ => {}
    }
    let asked = Asked::from(params);
    if asked.for_removed() && !asker.is_user {
        return Err(refused("Only you can see what you removed from the list."));
    }
    let failed = |error: rusqlite::Error| DomainStateError {
        code: "internalError",
        message: format!("Couldn't read the Library: {error}"),
    };
    let Some(index) = Index::open(paths, false) else {
        // Nothing came in yet.
        return match endpoint {
            READ => Ok(with_frame(
                json!({ "groups": [], "kinds": {}, "projects": [], "mediaCount": 0, "items": [] }),
                paths,
                None,
            )),
            READ_ITEMS => Ok(json!({ "items": [] })),
            READ_PICTURES => Ok(json!({ "pictures": {} })),
            _ => Err(DomainStateError::bad_request(
                "This file isn't in the Library any more.",
            )),
        };
    };
    let number = |key: &str| params.get(key).and_then(Value::as_u64).unwrap_or(0) as usize;
    let ids: Vec<i64> = params
        .get("ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    match endpoint {
        READ => {
            let mut list = listing::read(&index, &asked).map_err(failed)?;
            if !asker.is_user {
                if let Some(kinds) = list["kinds"].as_object_mut() {
                    kinds.remove(listing::REMOVED);
                }
            }
            mark_open_pages(&mut list, paths);
            list["visualBase"] = json!(format!(
                "http://127.0.0.1:{}{}",
                state.metadata.port,
                crate::visual_pages::VISUAL_PAGE_ROUTE_PREFIX
            ));
            Ok(with_frame(list, paths, Some(&index)))
        }
        READ_ITEMS => {
            let key = params
                .get("groupKey")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mut part = listing::read_items(
                &index,
                &asked,
                key,
                number("offset"),
                number("limit").max(1),
            )
            .map_err(failed)?;
            mark_open_pages(&mut part, paths);
            Ok(part)
        }
        READ_PICTURES => {
            let may_see =
                |id: &i64| asker.is_user || index.item(*id).is_some_and(|item| !item.removed);
            let ids: Vec<i64> = ids.into_iter().filter(may_see).collect();
            Ok(json!({ "pictures": small_pictures::read(paths, &index, &ids) }))
        }
        RENAME => {
            let id = params.get("id").and_then(Value::as_i64).unwrap_or_default();
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let item = actions::rename(paths, &index, &projects_of(state)?, id, name)
                .map_err(DomainStateError::bad_request)?;
            Ok(json!({ "item": item.json() }))
        }
        PUT_BACK => {
            let problems: Map<String, Value> = (ids.into_iter().take(MOST_DELETED))
                .filter_map(|id| {
                    let problem = actions::put_back(&index, id).err()?;
                    Some((id.to_string(), json!(problem)))
                })
                .collect();
            Ok(json!({ "problems": problems }))
        }
        DELETE => {
            let keep_files = params.get("keepFiles").and_then(Value::as_bool) == Some(true);
            let projects = projects_of(state)?;
            let mut deleted = Vec::new();
            let mut problems = Map::new();
            for id in ids.into_iter().take(MOST_DELETED) {
                let done = if keep_files {
                    actions::take_out(&index, id)
                } else {
                    actions::delete(paths, &index, &projects, id)
                };
                match done {
                    Ok(()) => deleted.push(id),
                    Err(problem) => {
                        problems.insert(id.to_string(), json!(problem));
                    }
                }
            }
            Ok(json!({ "deleted": deleted, "problems": problems }))
        }
        _ => Err(DomainStateError::bad_request("Unknown Library call.")),
    }
}

/// The real folders of this computer's projects. Without them nothing is renamed or deleted.
fn projects_of(state: &AppState) -> Result<Vec<PathBuf>, DomainStateError> {
    let failed = |error: String| DomainStateError {
        code: "internalError",
        message: format!("Couldn't read your projects: {error}"),
    };
    let db = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| failed(error.to_string()))?;
    let home = place::real_place(&state.paths.home_dir);
    let projects = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .list_projects_without_session_history()
        .map_err(|error| failed(error.to_string()))?;
    Ok(projects
        .iter()
        .filter(|project| !crate::no_project::is_no_project_project(project))
        .filter_map(|project| place::project_folder(project, &home))
        .collect())
}

/// Marks the Live pages that are still there as pages, with their answers; of the others only the
/// file is left.
fn mark_open_pages(list: &mut Value, paths: &GxserverPaths) {
    for item in list["items"].as_array_mut().into_iter().flatten() {
        let open = item["pageId"].as_str().is_some_and(|id| {
            !crate::visual_pages::is_page_retired(&paths.root_dir, id)
                && crate::visual_pages::read_import_page_record(&paths.root_dir, id).is_some()
        });
        if open {
            item["pageOpen"] = json!(true);
        }
    }
}

/// The list with what stands around it: the folder, how far the old files are, what waits.
fn with_frame(mut list: Value, paths: &GxserverPaths, index: Option<&Index>) -> Value {
    let root = place::root(paths);
    let progress = worker::progress();
    list["folder"] = json!(root.to_string_lossy());
    list["folderIsDefault"] = json!(root == paths.home_dir.join(AGENTS_FOLDER_NAME));
    list["oldFiles"] = json!({ "done": progress.done, "left": progress.left });
    let (count, bytes) = index.map(Index::waiting_size).unwrap_or_default();
    if count > 0 {
        list["waiting"] = json!({
            "count": count,
            "bytes": bytes,
            "freeBytes": copying::free_bytes(&root),
        });
    }
    if place::is_left_aside() {
        list["folderLeftAside"] = json!(true);
    }
    let trouble = index
        .and_then(|index| index.state("folderTrouble"))
        .filter(|trouble| !trouble.is_empty());
    if let Some(trouble) = trouble {
        list["folderTrouble"] = json!(trouble);
    }
    list
}

/// Which folder it is, and with `folder`, whether that one could be it: asked by Settings before
/// it saves one.
fn folder_answer(state: &AppState, params: &Value) -> Value {
    let paths = &state.paths;
    let root = place::root(paths);
    let mut answer = json!({
        "folder": root.to_string_lossy(),
        "isDefault": root == paths.home_dir.join(AGENTS_FOLDER_NAME),
        "setting": AGENTS_FOLDER_SETTING,
    });
    let asked = params
        .get("folder")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|folder| !folder.is_empty());
    if let Some(asked) = asked {
        let folder = ghostex_paths::agents_folder::agents_folder(&paths.home_dir, Some(asked));
        let named = Path::new(asked).is_absolute() || asked.starts_with('~');
        let problem = if named {
            place::refusal(paths, &folder).or_else(|| {
                let db = crate::storage::open_gxserver_database(paths).ok()?;
                let projects = DomainRepository::new(&db, state.metadata.server_id.as_str())
                    .list_projects_without_session_history()
                    .ok()?;
                place::project_refusal(&folder, &paths.home_dir, &projects)
            })
        } else {
            Some("Give the folder's full path.")
        };
        answer["asked"] = json!(folder.to_string_lossy());
        answer["problem"] = json!(problem);
    }
    answer
}
