use std::collections::HashMap;

use serde_json::{json, Map, Value};

use crate::ghostex_cli::args::{parse_json_value, Flags};
use crate::ghostex_cli::rpc::{
    call_gxserver_rpc, gxserver_root, request_gxserver_rpc, resolve_gxserver_server_target,
    CliResult, Target, GXSERVER_PRODUCT,
};

use super::*;

// ---------------------------------------------------------------------------
// gxserver state + session inventory
// ---------------------------------------------------------------------------

pub fn fetch_gxserver_state(flags: &Flags) -> CliResult<Value> {
    let projects_result = call_gxserver_rpc("/api/listProjects", &json!({}), flags)?;
    let sessions_result = fetch_gxserver_session_list(flags, ListParts::Sessions)?;
    let projects = match projects_result.get("projects") {
        Some(value) if !value.is_null() => value.clone(),
        _ => json!([]),
    };
    let sessions = match sessions_result.get("sessions") {
        Some(value) if !value.is_null() => value.clone(),
        _ => json!([]),
    };
    Ok(json!({
        "ok": true,
        "product": GXSERVER_PRODUCT,
        "projects": projects,
        "sessions": sessions,
    }))
}

/// What the caller of the session list reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListParts {
    /// Only the session rows. The rest of the answer isn't filled in.
    Sessions,
    /// The projects with their icons, the Spaces and the groups as well.
    Everything,
}

impl ListParts {
    /// CDXC:StateSync 2026-12-24 WHY:
    /// `ghostex agents list --computer` got every project's icon as a data URL and printed none:
    /// 4.9 of 6.6 MB on a computer with 513 projects (each worktree repeats its repository's
    /// icon), too big for the link between two computers. A caller that reads only the rows asks
    /// for only the rows. `iconRefs` is for a gxserver from before `sessionsOnly`, which ignores
    /// that one and would send the icons.
    fn snapshot_params(self, only_sessions: Vec<Value>, icon_refs: bool) -> Value {
        json!({
            "onlySessions": only_sessions,
            "slim": true,
            "iconRefs": icon_refs || self == Self::Sessions,
            "sessionsOnly": self == Self::Sessions,
        })
    }
}

pub fn fetch_gxserver_session_list(flags: &Flags, parts: ListParts) -> CliResult<Value> {
    match fetch_live_gxserver_session_list(flags, parts) {
        Ok(result) => Ok(result),
        Err(error) => {
            if let Some(fallback) = read_persisted_gxserver_session_list(&error, flags) {
                return Ok(fallback);
            }
            Err(error)
        }
    }
}

/// The session list as the running gxserver reports it, with no fallback to its persisted state.
pub fn fetch_live_gxserver_session_list(flags: &Flags, parts: ListParts) -> CliResult<Value> {
    fetch_live_gxserver_session_list_with_caller(flags, parts, None).map(|(list, _)| list)
}

/// [`fetch_live_gxserver_session_list`] narrowed to the sessions `only` names (project id, session
/// id), for a caller that needs one known row (agents/identity.rs; `None` lists every session),
/// also returning the token-proven
/// `(projectId, sessionId)` gxserver reported in `callerSession` when the request used a
/// session's `gxs_` token.
pub fn fetch_live_gxserver_session_list_with_caller(
    flags: &Flags,
    parts: ListParts,
    only: Option<&[(String, String)]>,
) -> CliResult<(Value, Option<(String, String)>)> {
    let target = resolve_gxserver_server_target(flags, &json!({}))?;
    /*
     * CDXC:StateSync 2026-09-01:
     * The default inventory drops stopped rows a few lines below, and mobile
     * re-runs `ghostex sessions --json --mobile-summary` over SSH every few
     * seconds per machine, so asking for them at all meant shipping the whole
     * stopped agent history across the hop just to throw it away. Ask the
     * daemon for the same set this list is going to keep. `--all` /
     * `--include-stopped` (and every session-action resolver, which sets both)
     * still request the full history.
     */
    let include_stopped = should_include_stopped_gxserver_sessions(flags);
    let need_recent_projects = parts == ListParts::Everything;
    // One named session needs one project; both narrowings are ignored by an older gxserver, whose
    // whole answer is filtered below as before.
    let only_project = match only {
        Some([(project_id, _), rest @ ..]) if rest.iter().all(|(other, _)| other == project_id) => {
            Some(project_id)
        }
        _ => None,
    }
    .filter(|_| parts == ListParts::Sessions && !flags.truthy("chosenIconRefs"));
    let projects_params = if let Some(project_id) = only_project {
        one_project_params(project_id)
    } else if flags.truthy("chosenIconRefs") {
        json!({ "slim": true, "chosenIconRefs": true })
    } else {
        json!({ "slim": true })
    };
    let recent_params = json!({});
    // `slim`: rows without the texts this list never reads (CDXC:StateSync 2026-12-08 in
    // server/route_http/slim_payloads.rs); an older gxserver ignores it.
    let mut sessions_params = json!({ "includeStopped": include_stopped, "slim": true });
    if let Some(only) = only {
        sessions_params["onlySessions"] = only
            .iter()
            .map(|(project_id, session_id)| json!({ "projectId": project_id, "sessionId": session_id }))
            .collect();
    }
    // Reuse the resolved target and parallelize independent metadata reads for reusable
    // HTTP/relay targets so remote `ghostex sessions --computer` pays 1 RTT instead of 2–3
    // sequential RTTs. Ephemeral per-call SSH/tailcat tunnel plans resolve a fresh target for
    // each subsequent RPC so a previous `TunnelGuard`'s 500 ms idle-kill timer cannot kill an
    // active tunnel out from under the next call.
    let reuse_target = target.forward_plan.is_none() && target.tailcat_plan.is_none();
    let (projects_response, recent_projects_response, sessions_response) = if reuse_target {
        std::thread::scope(|scope| {
            let projects = scope.spawn(|| {
                request_gxserver_rpc(&target, "/api/listProjects", &projects_params, flags)
            });
            let recent = need_recent_projects.then(|| {
                scope.spawn(|| {
                    request_gxserver_rpc(&target, "/api/listRecentProjects", &recent_params, flags)
                })
            });
            let sessions =
                request_gxserver_rpc(&target, "/api/listSessions", &sessions_params, flags);
            let projects = projects.join().unwrap_or_else(|_| {
                request_gxserver_rpc(&target, "/api/listProjects", &projects_params, flags)
            })?;
            let recent = match recent {
                Some(handle) => Some(handle.join().unwrap_or_else(|_| {
                    request_gxserver_rpc(&target, "/api/listRecentProjects", &recent_params, flags)
                })?),
                None => None,
            };
            let sessions = sessions?;
            CliResult::Ok((projects, recent, sessions))
        })?
    } else {
        let projects = request_gxserver_rpc(&target, "/api/listProjects", &projects_params, flags)?;
        let recent = if need_recent_projects {
            Some(call_gxserver_rpc(
                "/api/listRecentProjects",
                &recent_params,
                flags,
            )?)
        } else {
            None
        };
        let sessions = call_gxserver_rpc("/api/listSessions", &sessions_params, flags)?;
        (projects, recent, sessions)
    };
    let caller_session = sessions_response.get("callerSession").and_then(|caller| {
        let project_id = caller.get("projectId")?.as_str()?.trim();
        let session_id = caller.get("sessionId")?.as_str()?.trim();
        (!project_id.is_empty() && !session_id.is_empty())
            .then(|| (project_id.to_string(), session_id.to_string()))
    });
    let list = cli_session_list_from(
        reuse_target.then_some(&target),
        flags,
        &projects_response,
        recent_projects_response.as_ref(),
        &sessions_response,
        parts,
        only,
    )?;
    Ok((list, caller_session))
}

/// `/api/listProjects` for one project's row; a gxserver from before `onlyProjectId` answers with
/// every project, slim as before.
fn one_project_params(project_id: &str) -> Value {
    json!({ "slim": true, "onlyProjectId": project_id })
}

/// The CLI rows of only the sessions `selector` can name by an id (`/api/findSessions`), built and
/// filtered as the full list builds them. `None` means the caller lists every session instead: a
/// gxserver too old to have the lookup (another computer not yet updated), a lookup that failed or
/// could not cover every id rule, or no row at all (a title, an alias or nothing, which only the
/// whole list decides).
///
/// CDXC:Cli 2026-11-10 WHY: resolving one session listed all of them, stopped ones included
/// (domain/repository/session_find.rs has the numbers); the candidates are a few rows.
pub fn fetch_selector_candidates(selector: &str, flags: &Flags) -> Option<Vec<Value>> {
    let find_params = json!({ "selector": selector });
    let target = resolve_gxserver_server_target(flags, &find_params).ok()?;
    let reuse_target = target.forward_plan.is_none() && target.tailcat_plan.is_none();
    let found = request_gxserver_rpc(&target, "/api/findSessions", &find_params, flags).ok()?;
    if found.get("complete") != Some(&Value::Bool(true)) {
        return None;
    }
    let rows = found
        .get("sessions")
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty())?;
    let mut project_ids = rows
        .iter()
        .filter_map(|row| row.get("projectId").and_then(Value::as_str));
    let projects_params = match project_ids.next() {
        Some(first) if project_ids.all(|other| other == first) => one_project_params(first),
        _ => json!({ "slim": true }),
    };
    let projects_response = if reuse_target {
        request_gxserver_rpc(&target, "/api/listProjects", &projects_params, flags).ok()?
    } else {
        call_gxserver_rpc("/api/listProjects", &projects_params, flags).ok()?
    };
    let sessions_response = json!({ "sessions": rows, "requestId": found.get("requestId") });
    let result = cli_session_list_from(
        reuse_target.then_some(&target),
        flags,
        &projects_response,
        None,
        &sessions_response,
        ListParts::Sessions,
        None,
    )
    .ok()?;
    result.get("sessions").and_then(Value::as_array).cloned()
}

/// The CLI session list from gxserver's project and session answers: active projects only,
/// stopped sessions only when the flags ask for them, the presentation snapshot overlaid.
fn cli_session_list_from(
    target: Option<&Target>,
    flags: &Flags,
    projects_response: &Value,
    recent_projects_response: Option<&Value>,
    sessions_response: &Value,
    parts: ListParts,
    only: Option<&[(String, String)]>,
) -> CliResult<Value> {
    let empty = Vec::new();
    let projects = projects_response
        .get("projects")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let sessions = sessions_response
        .get("sessions")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let active_projects: Vec<&Value> = projects
        .iter()
        .filter(|project| is_active_gxserver_inventory_project(project))
        .collect();
    let mut project_by_id: HashMap<Option<String>, &Value> = HashMap::new();
    for project in &active_projects {
        project_by_id.insert(value_key(project.get("projectId")), *project);
    }
    /*
     * CDXC:StateSync 2026-05-31-08:45 / 2026-06-04-03:33:
     * Default lists include running and sleeping sessions and hide stopped
     * rows; diagnostic callers may opt into stopped rows with
     * --all/--include-stopped. Presentation activity is overlaid onto the CLI
     * inventory so React Native Android, TUI, and gx share the same status contract.
     */
    let project_sessions: Vec<&Value> = sessions
        .iter()
        .filter(|session| project_by_id.contains_key(&value_key(session.get("projectId"))))
        .collect();
    let listed_sessions: Vec<&Value> = if should_include_stopped_gxserver_sessions(flags) {
        project_sessions
    } else {
        project_sessions
            .into_iter()
            .filter(|session| !is_stopped_gxserver_session(session))
            .collect()
    };
    /*
     * CDXC:StateSync 2026-11-05 DECISION:
     * User (Q1244): the CLI asks only for what it shows. The snapshot overlays presentation
     * fields and order on the sessions listed here, so it is asked for exactly those
     * (`onlySessions`, read by key in the full list's order) instead of every project and
     * session, about 0.9 MB on a Mac with 45 sessions for each `ghostex sessions` an agent or
     * the phone runs.
     */
    let listed_sessions: Vec<&Value> = match only {
        Some(keys) => listed_sessions
            .into_iter()
            .filter(|session| {
                keys.iter().any(|(project_id, session_id)| {
                    session.get("projectId").and_then(Value::as_str) == Some(project_id.as_str())
                        && session.get("sessionId").and_then(Value::as_str)
                            == Some(session_id.as_str())
                })
            })
            .collect(),
        None => listed_sessions,
    };
    let only_sessions: Vec<Value> = listed_sessions
        .iter()
        .filter_map(|session| {
            Some(json!({
                "projectId": session.get("projectId")?.as_str()?,
                "sessionId": session.get("sessionId")?.as_str()?,
            }))
        })
        .collect();
    // `slim` and, for a summary that sends icons by ref anyway, `iconRefs` (CDXC:StateSync
    // 2026-12-08 in server/route_http/slim_payloads.rs); an older gxserver ignores both and the
    // summary swaps the icons itself (icon_refs.rs).
    let snapshot_params = parts.snapshot_params(only_sessions, flags.truthy("iconRefs"));
    let presentation_response = match target {
        Some(target) => request_gxserver_rpc(
            target,
            "/api/readPresentationSnapshot",
            &snapshot_params,
            flags,
        )?,
        None => call_gxserver_rpc("/api/readPresentationSnapshot", &snapshot_params, flags)?,
    };
    let snapshot = presentation_response.get("snapshot");
    let recent_projects = recent_projects_response
        .and_then(|response| response.get("recentProjects"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    Ok(build_cli_session_list_object(
        &active_projects,
        &project_by_id,
        &listed_sessions,
        recent_projects,
        sessions_response.get("requestId"),
        snapshot,
        false,
        None,
    ))
}

/// In-process counterpart to [`cli_session_list_from`] used by gxserver's `sessionsList` stream:
/// consumes borrowed project rows, live (non-stopped) sessions, recent projects, and the cached
/// full presentation snapshot directly without loopback HTTP serialization.
pub(crate) fn assemble_cli_session_list_in_process(
    projects: &[Value],
    recent_projects: Vec<Value>,
    sessions: &[Value],
    revision: &Value,
    snapshot: &Value,
    chosen_icon_refs: bool,
) -> Value {
    let active_projects: Vec<&Value> = projects
        .iter()
        .filter(|project| is_active_gxserver_inventory_project(project))
        .collect();
    let mut project_by_id: HashMap<Option<String>, &Value> =
        HashMap::with_capacity(active_projects.len());
    for project in &active_projects {
        project_by_id.insert(value_key(project.get("projectId")), *project);
    }
    let listed_sessions: Vec<&Value> = sessions
        .iter()
        .filter(|session| project_by_id.contains_key(&value_key(session.get("projectId"))))
        .filter(|session| !is_stopped_gxserver_session(session))
        .collect();
    build_cli_session_list_object(
        &active_projects,
        &project_by_id,
        &listed_sessions,
        Value::Array(recent_projects),
        Some(revision),
        Some(snapshot),
        true,
        Some(chosen_icon_refs),
    )
}

#[allow(clippy::too_many_arguments)]
fn build_cli_session_list_object(
    active_projects: &[&Value],
    project_by_id: &HashMap<Option<String>, &Value>,
    listed_sessions: &[&Value],
    recent_projects: Value,
    revision: Option<&Value>,
    snapshot: Option<&Value>,
    filter_snapshot_order_to_listed: bool,
    slim_chosen_icon_refs: Option<bool>,
) -> Value {
    let snapshot_sessions = snapshot.and_then(|snapshot| snapshot.get("sessions"));
    let presentation_by_session_key = presentation_session_map(snapshot_sessions);
    let presentation_order_by_session_key = if filter_snapshot_order_to_listed {
        let listed_keys: std::collections::HashSet<String> = listed_sessions
            .iter()
            .map(|session| cli_session_key(session.get("projectId"), session.get("sessionId")))
            .filter(|key| !key.is_empty())
            .collect();
        presentation_session_order_map_filtered(snapshot_sessions, &listed_keys)
    } else {
        presentation_session_order_map(snapshot_sessions)
    };
    let cli_sessions: Vec<Value> = listed_sessions
        .iter()
        .enumerate()
        .map(|(index, session)| {
            let key = cli_session_key(session.get("projectId"), session.get("sessionId"));
            to_cli_session(
                session,
                project_by_id
                    .get(&value_key(session.get("projectId")))
                    .copied(),
                index,
                presentation_by_session_key.get(&key).copied(),
                presentation_order_by_session_key.get(&key).copied(),
            )
        })
        .collect();
    let mut result = Map::new();
    result.insert("ok".to_string(), json!(true));
    result.insert("product".to_string(), json!(GXSERVER_PRODUCT));
    /*
     * CDXC:Icons 2026-08-21:
     * A project's DISCOVERED icon (the favicon its own repository ships) lives
     * only in the daemon's project_icon cache, so the CLI cannot read it: it is
     * a separate process with an empty cache. The presentation snapshot already
     * publishes it per project, so fold that key back onto the inventory rows
     * here and every consumer — mobile, TUI, `--json` — sees the same icon
     * chain the gpui sidebar ranks.
     */
    let discovered_project_icons = presentation_project_field_map(
        snapshot.and_then(|snapshot| snapshot.get("projects")),
        "discoveredIconDataUrl",
    );
    // CDXC:Sidebar 2026-10-30 WHY: a project's git origin is probed by gxserver's background pass (project_git_remote.rs) and kept in its memory, which this separate process does not have, so it is folded in from the snapshot like the discovered icon; the phone's Unified list names projects by repository from it.
    let project_git_remotes = presentation_project_field_map(
        snapshot.and_then(|snapshot| snapshot.get("projects")),
        "gitRemoteOriginUrl",
    );
    // CDXC:RemoteMachines 2026-11-09 WHY: the phone's Project list merges one computer's copies of a repository at the same folder inside it, as gx-core sidebar_view/merged.rs does (#461 keys a subfolder apart), so the repository root the same probe keeps is folded in too.
    let project_git_providers = presentation_project_field_map(
        snapshot.and_then(|snapshot| snapshot.get("projects")),
        "gitProvider",
    );
    let project_git_roots = presentation_project_field_map(
        snapshot.and_then(|snapshot| snapshot.get("projects")),
        "gitRepositoryRootPath",
    );
    // CDXC:WorkMode 2026-10-24 WHY: whether Issues Workflow is on for a project, its Linear and GitHub parts and its primary tracker are worked out from what gxserver's background passes keep in memory (its Linear key, `gh auth status`), which this separate process does not have, so they are folded in from the snapshot; the phone picks its Link to rows from them.
    // CDXC:GBots 2026-11-09 WHY: a GBot's look (`gbotsBot`) and the mark that its project is a GBot's folder (`gbotsProject`) come from gxserver's copy of the bots and its GBots switch state, which this process does not hold, so they are folded in the same way; the phone draws GBots under Chief of Staff and keeps their projects out of its projects list from them.
    let project_work_fields: Vec<(&str, HashMap<String, &Value>)> = [
        // The icon's content ref when gxserver sent refs (`iconRefs` above).
        "discoveredIconRef",
        "workMode",
        "workLinear",
        "workGithubOff",
        "workTracker",
        "gbotsBot",
        "gbotsProject",
        "autopilotSupervisorProject",
        // The No project project (server/src/no_project/project.rs), found by gxserver's folder.
        "isNoProject",
        // Muted by itself or with its Space (inbox_list/mutes.rs).
        "muted",
        "mutedBySpace",
        // CDXC:Projects 2026-11-20 WHY: whether the project's folder is missing and why are read by
        // gxserver's folder watch (project_folder_problem.rs); the phone draws the header's mark and
        // its sheet from them.
        "pathState",
        "pathProblem",
    ]
    .into_iter()
    .map(|field| {
        (
            field,
            presentation_project_field_map(
                snapshot.and_then(|snapshot| snapshot.get("projects")),
                field,
            ),
        )
    })
    .collect();
    result.insert(
        "projects".to_string(),
        Value::Array(
            active_projects
                .iter()
                .map(|project| {
                    let mut merged = match slim_chosen_icon_refs {
                        None => (*project).clone(),
                        Some(false) => crate::domain::repository::slim_project(project),
                        Some(true) => {
                            crate::domain::repository::slim_project_with_chosen_icon_ref(project)
                        }
                    };
                    let project_id = value_key(project.get("projectId"));
                    let discovered = project_id
                        .as_ref()
                        .and_then(|project_id| discovered_project_icons.get(project_id))
                        .map(|value| (*value).clone());
                    if let Some(map) = merged.as_object_mut() {
                        if let Some(discovered) = discovered {
                            map.insert("discoveredIconDataUrl".to_string(), discovered);
                        }
                        if let Some(origin) = project_id
                            .as_ref()
                            .and_then(|project_id| project_git_remotes.get(project_id))
                        {
                            map.insert("gitRemoteOriginUrl".to_string(), (*origin).clone());
                        }
                        if let Some(provider) = project_id
                            .as_ref()
                            .and_then(|project_id| project_git_providers.get(project_id))
                        {
                            map.insert("gitProvider".to_string(), (*provider).clone());
                        }
                        if let Some(root) = project_id
                            .as_ref()
                            .and_then(|project_id| project_git_roots.get(project_id))
                        {
                            map.insert("gitRepositoryRootPath".to_string(), (*root).clone());
                        }
                        for (field, values) in &project_work_fields {
                            if let Some(value) = project_id
                                .as_ref()
                                .and_then(|project_id| values.get(project_id))
                            {
                                map.insert((*field).to_string(), (*value).clone());
                            }
                        }
                    }
                    merged
                })
                .collect(),
        ),
    );
    result.insert("recentProjects".to_string(), recent_projects);
    insert_present(&mut result, "revision", revision);
    result.insert("sessions".to_string(), Value::Array(cli_sessions));
    /*
     * CDXC:Sessions 2026-07-12-00:00:
     * gxserver's presentation snapshot carries the GPUI-authored named session
     * groups and sidebar project order; pass them through for mobile.
     */
    insert_present(
        &mut result,
        "workspaceGroups",
        snapshot.and_then(|snapshot| snapshot.get("workspaceGroups")),
    );
    /*
     * CDXC:Projects 2026-07-18-00:00:
     * The presentation snapshot also carries the colored project-collection
     * overlay ("Group N" wrappers) so phones can render and edit the same
     * grouped project list as the desktop sidebar.
     */
    insert_present(
        &mut result,
        "sidebarProjectCollections",
        snapshot.and_then(|snapshot| snapshot.get("sidebarProjectCollections")),
    );
    /*
     * CDXC:Spaces 2026-08-27:
     * The snapshot also carries the daemon-owned saved sidebar filters so
     * phones render and edit the same Space row as the desktop sidebar.
     *
     * CDXC:Spaces 2026-10-06 WHY:
     * Spaces follow the machine's own switch (`sidebarSpacesEnabled`, which
     * the snapshot publishes beside them), and the phone draws a Space row
     * whenever this list carries Spaces, so a machine with Spaces off sends
     * none. A daemon too old to publish the switch keeps sending them.
     */
    let spaces_enabled = snapshot
        .and_then(|snapshot| snapshot.get("sidebarSpacesEnabled"))
        .and_then(Value::as_bool)
        != Some(false);
    insert_present(
        &mut result,
        "sidebarSpaces",
        snapshot
            .filter(|_| spaces_enabled)
            .and_then(|snapshot| snapshot.get("sidebarSpaces")),
    );
    /*
     * CDXC:Sessions 2026-09-11 WHY:
     * Session rows above carry custom tag ids, and the phone reaches gxserver
     * only through this CLI, so the catalog that names and colors those ids
     * rides the same result instead of needing a second SSH exec.
     */
    insert_present(
        &mut result,
        "customSessionTags",
        snapshot.and_then(|snapshot| snapshot.get("customSessionTags")),
    );
    // CDXC:Workspaces 2026-10-09 WHY: the phone's workspace switcher lists this computer's workspaces and filters projects and Spaces by them, and it reaches gxserver only through this CLI, so the workspaces document rides the same result. Absent on a daemon without workspaces, and while the Workspaces extension is off, which is what hides the phone's switcher and filter.
    insert_present(
        &mut result,
        "sidebarWorkspaces",
        snapshot
            .filter(|_| crate::workspaces::workspaces_feature_enabled())
            .and_then(|snapshot| snapshot.get("sidebarWorkspaces")),
    );
    // Sidebar extensions' panels: the phone reaches gxserver only through this CLI, so they ride
    // the same result. Absent while no sidebar extension is on; phones up to 11.6 ignore the key
    // (their summary parser reads named keys only).
    insert_present(
        &mut result,
        "extensionPanels",
        snapshot.and_then(|snapshot| snapshot.get("extensionPanels")),
    );
    // Script extensions' chat actions and slots ride the same way; absent while none is on, and
    // older phones ignore the key like extensionPanels.
    insert_present(
        &mut result,
        "chatExtensions",
        snapshot.and_then(|snapshot| snapshot.get("chatExtensions")),
    );
    /*
     * CDXC:StateSync 2026-07-29-00:00:
     * Machine-scoped capability flags travel with the inventory so a client
     * talking to an older daemon hides settle/snooze affordances instead of
     * issuing RPCs that endpoint does not have.
     */
    insert_present(
        &mut result,
        "capabilities",
        snapshot.and_then(|snapshot| snapshot.get("capabilities")),
    );
    Value::Object(result)
}

/// One key (`discoveredIconDataUrl`, `workTracker`) per projectId from the
/// daemon's presentation snapshot. Projects that publish no such key (the icon
/// pass has not reached them, work mode is off) are simply absent from the map.
fn presentation_project_field_map<'a>(
    projects: Option<&'a Value>,
    key: &str,
) -> HashMap<String, &'a Value> {
    let mut map = HashMap::new();
    if let Some(list) = projects.and_then(Value::as_array) {
        for project in list {
            let Some(project_id) = value_key(project.get("projectId")) else {
                continue;
            };
            if let Some(value) = project.get(key) {
                map.insert(project_id, value);
            }
        }
    }
    map
}

fn presentation_session_map(sessions: Option<&Value>) -> HashMap<String, &Value> {
    let mut map = HashMap::new();
    if let Some(list) = sessions.and_then(Value::as_array) {
        for session in list {
            let key = cli_session_key(session.get("projectId"), session.get("sessionId"));
            if !key.is_empty() {
                map.insert(key, session);
            }
        }
    }
    map
}

fn presentation_session_order_map(sessions: Option<&Value>) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    if let Some(list) = sessions.and_then(Value::as_array) {
        for (index, session) in list.iter().enumerate() {
            let key = cli_session_key(session.get("projectId"), session.get("sessionId"));
            if !key.is_empty() {
                map.entry(key).or_insert(index);
            }
        }
    }
    map
}

/// Assigns contiguous `0, 1, 2, ...` `sortOrder` indices over only the presentation sessions that
/// belong to `listed_keys`, matching the indices produced after `onlySessions` snapshot filtering
/// without cloning or filtering the snapshot array.
fn presentation_session_order_map_filtered(
    sessions: Option<&Value>,
    listed_keys: &std::collections::HashSet<String>,
) -> HashMap<String, usize> {
    let mut map = HashMap::with_capacity(listed_keys.len());
    if let Some(list) = sessions.and_then(Value::as_array) {
        let mut index = 0usize;
        for session in list {
            let key = cli_session_key(session.get("projectId"), session.get("sessionId"));
            if !key.is_empty() && listed_keys.contains(&key) {
                map.entry(key).or_insert(index);
                index += 1;
            }
        }
    }
    map
}

fn cli_session_key(project_id: Option<&Value>, session_id: Option<&Value>) -> String {
    let normalized_project_id = js_string(project_id).trim().to_string();
    let normalized_session_id = js_string(session_id).trim().to_string();
    if !normalized_project_id.is_empty() && !normalized_session_id.is_empty() {
        format!("{normalized_project_id}:{normalized_session_id}")
    } else {
        String::new()
    }
}

pub(super) fn is_active_gxserver_inventory_project(project: &Value) -> bool {
    /*
     * CDXC:Projects 2026-06-30-21:23:
     * Filter shared inventory from gxserver domain visibility fields so parked
     * Recent Projects and hidden Remote Attach carrier projects do not reach
     * mobile summaries or full session lists.
     */
    project.get("isRecentProject") != Some(&Value::Bool(true))
        && project.get("visibility").and_then(Value::as_str) != Some("hidden")
        && project.get("systemKind").and_then(Value::as_str) != Some("remoteAttachCarrier")
}

pub(super) fn should_use_local_gxserver_state_fallback(flags: &Flags) -> bool {
    // Another computer's sessions are never this computer's saved ones.
    if flags.contains("computer") {
        return false;
    }
    let server = flags
        .text("server")
        .or_else(|| std::env::var("GHOSTEX_GXSERVER_SERVER").ok())
        .unwrap_or_else(|| "local".to_string());
    let server = server.trim();
    let server = if server.is_empty() { "local" } else { server };
    server == "local"
}

pub(super) fn read_persisted_gxserver_server_id() -> Option<String> {
    let text = std::fs::read_to_string(gxserver_root().join("identity.json")).unwrap_or_default();
    let identity = parse_json_value(&text)?;
    identity
        .get("serverId")
        .and_then(Value::as_str)
        .map(str::to_string)
}

pub(super) fn should_include_stopped_gxserver_sessions(flags: &Flags) -> bool {
    strict_true(flags, "all")
        || strict_true(flags, "includeStopped")
        || strict_true(flags, "stopped")
}

pub(super) fn is_stopped_gxserver_session(session: &Value) -> bool {
    js_string(session.get("lifecycleState")) == "stopped"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_that_shows_only_rows_never_asks_for_the_projects_icons() {
        let rows = ListParts::Sessions.snapshot_params(vec![], false);
        assert_eq!(
            (&rows["sessionsOnly"], &rows["iconRefs"]),
            (&json!(true), &json!(true))
        );
        // `sessions --json --full` and the phone's summary carry the projects.
        for icon_refs in [false, true] {
            let all = ListParts::Everything.snapshot_params(vec![], icon_refs);
            assert_eq!(all["sessionsOnly"], json!(false));
            assert_eq!(all["iconRefs"], json!(icon_refs));
        }
    }
}
