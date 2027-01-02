use ghostex_gx_core::{order_projects_with_worktrees, ProjectOrderItem};
use serde_json::{json, Map, Value};

use crate::ghostex_cli::args::Flags;
use crate::ghostex_cli::output::is_failed_cli_result;
use crate::ghostex_cli::rpc::{CliError, CliResult};
use crate::ghostex_cli::selector;

use super::*;

// ---------------------------------------------------------------------------
// fetchSessionList + mobile summary contract
// ---------------------------------------------------------------------------

/// fetchSessionList(flags, options): returns the CLI session objects
/// (toCliSession shape). The bool mirrors the Node CLI's only option,
/// `writeCache` (refresh the session-alias cache in Ghostex state storage).
pub fn fetch_session_list(flags: &Flags, write_cache: bool) -> CliResult<Vec<Value>> {
    let result = fetch_session_list_result(flags, ListParts::Sessions, write_cache)?;
    Ok(result
        .get("sessions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

/// Full fetchSessionList result object (`{ ...listSessions result, sessions }`).
pub(super) fn fetch_session_list_result(
    flags: &Flags,
    parts: ListParts,
    write_cache: bool,
) -> CliResult<Value> {
    let result = fetch_gxserver_session_list(flags, parts)?;
    /*
     * CDXC:Mobile 2026-06-11-23:52:
     * `ghostex sessions --json` is the React Native Android reconnect/status
     * contract. The inventory must come from gxserver list/snapshot APIs and
     * must not read the retired macOS sidebar persistence file when the daemon
     * is unreachable.
     */
    if is_failed_cli_result(&result) {
        let message = match result.get("error") {
            Some(value) if !value.is_null() => js_display(value),
            _ => "Could not list Ghostex sessions.".to_string(),
        };
        return Err(CliError::Other(message));
    }
    let sessions = result
        .get("sessions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if write_cache {
        write_alias_cache(sessions.clone(), result.get("revision"));
    }
    let mut merged = result.as_object().cloned().unwrap_or_default();
    merged.insert("sessions".to_string(), Value::Array(sessions));
    Ok(Value::Object(merged))
}

fn write_alias_cache(sessions: Vec<Value>, revision: Option<&Value>) {
    let mut cache = Map::new();
    cache.insert(
        "createdAt".to_string(),
        json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
    );
    insert_present(&mut cache, "revision", revision);
    cache.insert("sessions".to_string(), Value::Array(sessions));
    selector::write_session_alias_cache(&Value::Object(cache));
}

/// Keeps which session each number of this list stands for, as every list the CLI prints does.
/// Only that: it is all a selector reads back from the file.
pub(super) fn note_session_aliases(sessions: &[Value], revision: Option<&Value>) {
    let aliases = sessions
        .iter()
        .filter(|session| session.get("alias").is_some())
        .map(|session| json!({ "alias": session["alias"], "sessionId": session["sessionId"] }))
        .collect();
    write_alias_cache(aliases, revision);
}

/// `settings` is the computer's settings file, which carries the two session-links choices the
/// phone follows; the caller reads it, so this stays a pure reshaping of `result`.
pub(super) fn to_mobile_session_list(result: &Value, settings: &Map<String, Value>) -> Value {
    mobile_session_list_with_preview(result, settings, false)
}

/// `projects` as the computer's sidebar lists them while it has no saved order.
///
/// CDXC:Projects 2026-12-25 WHY: a phone lists the projects that `workspaceGroups.projectOrder` does not name in the order they come here. gxserver lists projects by their last change, so any change to a project moved it to the top of the phone's list, while the computer's sidebar has what Home holds first (`at_home` in packages/gx-core/src/sidebar_view/assemble.rs), then the others by pin, favorite and name, each worktree under its project (`order_sidebar_projects` in projects.rs there). Ordering here gives every phone version the computer's order.
fn in_sidebar_order(mut projects: Vec<&Value>) -> Vec<&Value> {
    projects.sort_by_cached_key(|project| {
        let at_home = crate::chief::presents_as_home(project)
            || crate::chief::is_help_home_project(project)
            || crate::no_project::is_no_project_project(project);
        (!at_home, crate::presentation::project_sort_key(project))
    });
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_string);
    let items: Vec<ProjectOrderItem> = projects
        .iter()
        .enumerate()
        .map(|(index, project)| ProjectOrderItem {
            order_id: index.to_string(),
            project_id: text(project.get("projectId")).unwrap_or_default(),
            parent_project_id: text(
                project
                    .pointer("/worktreeJson/parentProjectId")
                    .or_else(|| project.pointer("/worktree/parentProjectId")),
            ),
        })
        .collect();
    order_projects_with_worktrees(&items)
        .iter()
        .filter_map(|item| projects.get(item.order_id.parse::<usize>().ok()?).copied())
        .collect()
}

pub(crate) fn mobile_session_list_with_preview(
    result: &Value,
    settings: &Map<String, Value>,
    recent_preview: bool,
) -> Value {
    /*
     * CDXC:Mobile 2026-06-30-04:37:
     * The mobile summary JSON keeps only row/action identity fields so the
     * phone does less network transfer, JSON parsing, and SwiftUI diff work
     * than the full diagnostic `sessions --json` contract.
     *
     * CDXC:Projects 2026-06-30-21:23:
     * Mobile summaries must preserve gxserver's active-project filter even if
     * a future caller passes unfiltered inventory into this compactor.
     */
    let projects: Option<Vec<&Value>> =
        result
            .get("projects")
            .and_then(Value::as_array)
            .map(|list| {
                in_sidebar_order(
                    list.iter()
                        .filter(|project| is_active_gxserver_inventory_project(project))
                        .collect(),
                )
            });
    let active_project_ids: Option<std::collections::HashSet<String>> =
        projects.as_ref().map(|list| {
            list.iter()
                .filter_map(|project| project.get("projectId"))
                .filter(|value| js_truthy(Some(value)))
                .map(|value| value.to_string())
                .collect()
        });
    let sessions: Vec<&Value> = result
        .get("sessions")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|session| session.get("isFlowChat") != Some(&Value::Bool(true)))
                .filter(|session| match &active_project_ids {
                    None => true,
                    Some(ids) => session
                        .get("projectId")
                        .map(|value| ids.contains(&value.to_string()))
                        .unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    /*
     * CDXC:Sessions 2026-07-12-00:00:
     * Mobile rows must render in the same order as the GPUI sidebar: pre-sort
     * by gxserver's presentation snapshot order (`sortOrder`) and forward the
     * named-group overlay (`workspaceGroups`).
     */
    let mut ordered_sessions = sessions;
    ordered_sessions.sort_by(|left, right| {
        mobile_sort_order(left)
            .partial_cmp(&mobile_sort_order(right))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut map = Map::new();
    insert_present(&mut map, "capabilities", result.get("capabilities"));
    insert_present(&mut map, "fallback", result.get("fallback"));
    map.insert(
        "ok".to_string(),
        json!(result.get("ok") != Some(&Value::Bool(false))),
    );
    insert_present(&mut map, "product", result.get("product"));
    // CDXC:SessionLinks 2026-10-24 DECISION: User: "user can pick to open in embedded or external browser in settings (default to embedded)". The phone has no copy of the computer's settings, so the summary carries this one: `embedded` opens a session link in the phone's own browser view, `external` in its default browser.
    // Sent only when it is not the default, which the phone assumes when the key is absent.
    if settings
        .get("sessionLinkOpenTarget")
        .and_then(Value::as_str)
        == Some("external")
    {
        map.insert("sessionLinkOpenTarget".to_string(), json!("external"));
    }
    // CDXC:SessionLinks 2026-10-27 SEE-ALSO: `SessionLinksDisplay` in packages/gx-core/src/sidebar_view/links.rs; the phone's session list draws its rows by the computer's "Session links in the sidebar" (apps/mobile/app/src/chat/native/sessionLinks.ts). Always sent, also when nobody chose: a phone reads a missing value as `badge`, the default until 2026-12-28.
    let session_links = settings
        .get("sidebarSessionLinks")
        .and_then(Value::as_str)
        .unwrap_or("off");
    map.insert("sidebarSessionLinks".to_string(), json!(session_links));
    // Like sidebarSessionLinks, this is the computer's choice. Older phones ignore it.
    if settings
        .get("showCoordinatorLinks")
        .and_then(Value::as_bool)
        == Some(true)
    {
        map.insert("showCoordinatorLinks".to_string(), json!(true));
    }
    // CDXC:Changes 2026-11-07 SEE-ALSO: the Changes toolbar's Hide test files (apps/desktop/src/app/native_changes/render.rs); the phone's Changes screen starts with test files hidden by the computer's `changesHideTestFiles` (apps/mobile/app/src/screens/ChangesScreen.tsx). Sent only when on (the default is off).
    if settings
        .get("changesHideTestFiles")
        .and_then(Value::as_bool)
        == Some(true)
    {
        map.insert("changesHideTestFiles".to_string(), json!(true));
    }
    // CDXC:SessionSleep 2026-10-27 SEE-ALSO: the 2026-09-29 decision in apps/desktop/src/app/native_sidebar/sessions.rs; the phone's session list fades a sleeping row by the computer's Advanced > Dim sleeping sessions (apps/mobile/app/src/components/sessions/SessionRow.tsx). Sent only when on (the default is off).
    if settings.get("dimSleepingSessions").and_then(Value::as_bool) == Some(true) {
        map.insert("dimSleepingSessions".to_string(), json!(true));
    }
    // CDXC:AgentLauncher 2026-10-30 SEE-ALSO: packages/gx-core/src/sidebar_menu/agent_choice.rs; the phone remembers the agent picked on a project's agent button by the computer's Settings > Agents > Remember the agent you pick (apps/mobile/app/src/components/sessions/agentChoice.ts). Sent only when it is Per Space or Everywhere (the default is per project).
    if let Some(scope) = settings
        .get("newSessionAgentScope")
        .and_then(Value::as_str)
        .filter(|scope| matches!(*scope, "space" | "everywhere"))
    {
        map.insert("newSessionAgentScope".to_string(), json!(scope));
    }
    // CDXC:AgentLauncher 2026-12-20 SEE-ALSO: packages/settings-catalog/src/default_agent.rs; the phone starts a project with no pick of its own with the computer's Settings > Agents > Default agent (agentChoice.ts). Sent only once one is picked.
    if let Some(agent_id) = ghostex_settings_catalog::default_agent::default_agent_id(settings) {
        map.insert("defaultAgentId".to_string(), json!(agent_id));
    }
    // CDXC:Sidebar 2026-10-30 SEE-ALSO: packages/gx-core/src/unified_sidebar/; the phone's session list follows the computer's Settings > Sessions > Sidebar (apps/mobile/app/src/contract/unified/). Sent only when it is not the default: `sidebarView` when Unified is picked, `unifiedWorkingSection` when its Working section is switched off, `enableSessionParking` when parking is.
    if settings.get("sidebarView").and_then(Value::as_str) == Some("unified") {
        map.insert("sidebarView".to_string(), json!("unified"));
    }
    if settings
        .get("unifiedWorkingSection")
        .and_then(Value::as_bool)
        == Some(false)
    {
        map.insert("unifiedWorkingSection".to_string(), json!(false));
    }
    // CDXC:Sidebar 2026-10-31 SEE-ALSO: gx-core unified_sidebar/grouping.rs and sidebar_menu/hover.rs; User (Q856): the phone follows the same build. Group by Project, the dragged project order, the Unified strip the phone's swipe buttons follow, and the Project sidebar's hide switch, each sent only when set.
    if settings
        .get("unifiedGroupByProject")
        .and_then(Value::as_bool)
        == Some(true)
    {
        map.insert("unifiedGroupByProject".to_string(), json!(true));
    }
    // Group sessions by tags, sent only when on (gx-core unified_sidebar/status_groups.rs); a phone
    // reads its absence, and an older gxserver's, as off.
    if settings.get("groupSessionsByTags").and_then(Value::as_bool) == Some(true) {
        map.insert("groupSessionsByTags".to_string(), json!(true));
    }
    if let Some(order) = settings
        .get("unifiedProjectOrder")
        .filter(|order| order.as_array().is_some_and(|keys| !keys.is_empty()))
    {
        map.insert("unifiedProjectOrder".to_string(), order.clone());
    }
    if let Some(strip) = settings
        .get("unifiedSessionCardHoverButtons")
        .filter(|strip| strip.is_array())
    {
        map.insert("unifiedSessionCardHoverButtons".to_string(), strip.clone());
    }
    if settings
        .get("sidebarHideProjectsWithoutSessions")
        .and_then(Value::as_bool)
        == Some(true)
    {
        map.insert(
            "sidebarHideProjectsWithoutSessions".to_string(),
            json!(true),
        );
    }
    // CDXC:Chief 2026-11-08 SEE-ALSO: packages/gx-core/src/sidebar_view/assemble.rs (Show on all Spaces); the phone follows the computer's switch, sent only when on. `chiefConfirmNewChat` is no longer sent (CDXC:Chief 2026-12-14 in apps/desktop/src/app/window/chief_new_chat_modal.rs), so every phone asks before New Chat, an older one included.
    if settings
        .get("chiefShowOnAllSpaces")
        .and_then(Value::as_bool)
        == Some(true)
    {
        map.insert("chiefShowOnAllSpaces".to_string(), json!(true));
    }
    // CDXC:Spaces 2026-11-12 SEE-ALSO: packages/gx-core/src/sidebar_view/active_projects.rs; the phone's Space row leads with the Active projects star while the computer's switch is on (apps/mobile/app/src/spaces/activeProjects.ts). Sent only when off (the default is on); an older phone ignores it.
    if settings
        .get("sidebarActiveProjects")
        .and_then(Value::as_bool)
        == Some(false)
    {
        map.insert("sidebarActiveProjects".to_string(), json!(false));
    }
    // CDXC:Autopilot 2026-12-31 DECISION: User, of Autopilot in the phone's Spaces: "Autopilot is hidden on my PC, so I need to hide it". On the computer it is an icon of the rail (gx-core sidebar_rail_off.rs), tucked away behind the arrow unless the user keeps it in view; the phone lists it only while it is in view there, else under its Show hidden. An older computer sends nothing, which reads as tucked away, the default there too.
    if ghostex_gx_core::sidebar_rail_off::rail_item_in_view(settings, "autopilot") {
        map.insert("sidebarAutopilotInView".to_string(), json!(true));
    }
    // CDXC:GxAir 2026-12-26 SEE-ALSO: apps/desktop/src/app/gx_air/list.rs and switch.rs; the phone's Gx Air list follows the computer's big picture and Archive quiet projects (apps/mobile/app/src/contract/airList.ts). Sent only when picked; older phones ignore them.
    for key in ["gxAirShowBig", "gxAirArchiveAfter"] {
        insert_present(&mut map, key, settings.get(key));
    }
    // Its Parked shelf shows only while session parking is on (the default).
    if settings
        .get("enableSessionParking")
        .and_then(Value::as_bool)
        == Some(false)
    {
        map.insert("enableSessionParking".to_string(), json!(false));
    }
    // CDXC:Sidebar 2026-11-07 SEE-ALSO: packages/gx-core/src/sidebar_view/inputs.rs (Pinned order); the phone orders pinned sessions as the computer does (apps/mobile/app/src/contract/grouping.ts and unified/build.ts). Sent only when it is Most recently updated (the default is Manual).
    if settings.get("pinnedSessionOrder").and_then(Value::as_str) == Some("recent") {
        map.insert("pinnedSessionOrder".to_string(), json!("recent"));
    }
    // CDXC:Sidebar 2026-11-17 SEE-ALSO: packages/gx-core/src/unified_sidebar/build.rs (`unified_session_cmp`); the phone's Unified list orders its cards as the computer does (apps/mobile/app/src/contract/unified/build.ts). Sent only when it is Alphabetical or Created (the default is Recent activity); an older phone ignores it and keeps Recent.
    if let Some(order) = settings
        .get("unifiedSessionOrder")
        .and_then(Value::as_str)
        .filter(|order| matches!(*order, "alphabetical" | "created"))
    {
        map.insert("unifiedSessionOrder".to_string(), json!(order));
    }
    // CDXC:Sidebar 2026-12-05 SEE-ALSO: packages/gx-core/src/sidebar_view/ordering.rs (Session order); the phone's Project list orders Working and Sessions as the computer does (apps/mobile/app/src/contract/grouping.ts). Sent only when it is Alphabetical, Created or Manual, which is also what an unsaved order is once this computer's rows are numbered for it (server/src/session_order_start.rs); the phone reads a missing one as Recent, and an older phone ignores it and keeps Recent.
    let unsaved_order = result
        .pointer("/capabilities/manualSessionOrder")
        .and_then(Value::as_bool)
        .and_then(|ready| ready.then_some("manual"));
    if let Some(order) = settings
        .get("projectSessionOrder")
        .and_then(Value::as_str)
        .or(unsaved_order)
        .filter(|order| matches!(*order, "alphabetical" | "created" | "manual"))
    {
        map.insert("projectSessionOrder".to_string(), json!(order));
    }
    if settings.get("groupWorkingSessions") == Some(&Value::Bool(true)) {
        map.insert("groupWorkingSessions".to_string(), Value::Bool(true));
    }
    // CDXC:Worktrees 2026-11-06 SEE-ALSO: packages/gx-core/src/sidebar_view/worktree_fold.rs; the phone's Project list follows the computer's Worktree sessions show in their project (apps/mobile/app/src/contract/grouping.ts). Sent only when off (the default is on).
    if settings
        .get("worktreeSessionsInProject")
        .and_then(Value::as_bool)
        == Some(false)
    {
        map.insert("worktreeSessionsInProject".to_string(), json!(false));
    }
    // CDXC:RemoteMachines 2026-11-09 SEE-ALSO: packages/gx-core/src/sidebar_view/merged.rs; the phone's Project list merges one computer's copies of a repository as the computer's list does (apps/mobile/app/src/contract/grouping.ts). Sent only when off (the default is on).
    if settings
        .get("sidebarMergeRepositoryCopies")
        .and_then(Value::as_bool)
        == Some(false)
    {
        map.insert("sidebarMergeRepositoryCopies".to_string(), json!(false));
    }
    // CDXC:RemoteMachines 2026-11-15 SEE-ALSO: packages/gx-core/src/sidebar_view/merged.rs; the phone's Project list leaves a computer that isn't connected out as the computer's does (apps/mobile/app/src/components/sessions/drawerModel.ts `everyComputerList`). Sent only when on (the default is off).
    if settings
        .get("sidebarHideDisconnectedMachines")
        .and_then(Value::as_bool)
        == Some(true)
    {
        map.insert("sidebarHideDisconnectedMachines".to_string(), json!(true));
    }
    if let Some(projects) = &projects {
        map.insert(
            "projects".to_string(),
            Value::Array(
                projects
                    .iter()
                    .map(|project| {
                        let mut project_map = Map::new();
                        insert_present(&mut project_map, "name", project.get("name"));
                        insert_present(&mut project_map, "path", project.get("path"));
                        // Extra folders beside the main folder (domain/project_folders.rs): additive,
                        // older phones ignore the key.
                        insert_present(
                            &mut project_map,
                            "extraFolders",
                            project.get("extraFolders"),
                        );
                        insert_present(&mut project_map, "projectId", project.get("projectId"));
                        // Muted by itself or with its Space (inbox_list/mutes.rs); an older phone
                        // ignores both.
                        insert_present(&mut project_map, "muted", project.get("muted"));
                        insert_present(
                            &mut project_map,
                            "mutedBySpace",
                            project.get("mutedBySpace"),
                        );
                        // The project whose header is Main Hub's row (server/src/chief/home.rs `presents_as_home`).
                        if crate::chief::presents_as_home(project) {
                            project_map.insert("isHome".to_string(), json!(true));
                        }
                        // Where the help chats are, which the phone lists under Chats; an older phone ignores it.
                        if crate::chief::is_help_home_project(project) {
                            project_map.insert("isHelpHome".to_string(), json!(true));
                        }
                        // The No project project (server/src/no_project/project.rs): additive, so an
                        // older phone lists it as a plain project named "No project".
                        if project.get("isNoProject").and_then(Value::as_bool) == Some(true)
                            || crate::no_project::is_no_project_project(project)
                        {
                            project_map.insert("isNoProject".to_string(), json!(true));
                        }
                        // A folder only an agent's worker made a project (server/src/agents/worker_folders.rs): additive too.
                        if crate::agents::worker_folders::is_worker_folder(project) {
                            project_map.insert("addedByAgent".to_string(), json!(true));
                        }
                        // A GBot's project: its look while GBots are on, and always the mark that keeps it out of the projects list (server/src/gbots/presentation.rs).
                        insert_present(&mut project_map, "gbotsBot", project.get("gbotsBot"));
                        // The newest bot nobody has placed leads Home (gx-core `among_projects`).
                        if project.get("gbotsBot").is_some() {
                            insert_present(&mut project_map, "createdAt", project.get("createdAt"));
                        }
                        insert_present(
                            &mut project_map,
                            "gbotsProject",
                            project.get("gbotsProject"),
                        );
                        // Autopilot's own supervisor project: additive boolean ignored by older phones (11.2.1+);
                        // newer phones lift its supervisor session(s) into Main Hub and hide it from the projects list.
                        if project
                            .get("autopilotSupervisorProject")
                            .and_then(Value::as_bool)
                            == Some(true)
                            || crate::autopilot::is_supervisor_project(project)
                        {
                            project_map
                                .insert("autopilotSupervisorProject".to_string(), json!(true));
                        }
                        // The Unified list names a project by its repository, so one repository on two computers is one project (packages/gx-core/src/unified_sidebar/repo.rs).
                        insert_present(
                            &mut project_map,
                            "gitRemoteOriginUrl",
                            project.get("gitRemoteOriginUrl"),
                        );
                        // The hosting provider gxserver resolved for that origin, so the phone never guesses it from the URL.
                        insert_present(&mut project_map, "gitProvider", project.get("gitProvider"));
                        // Which folder of that repository it is, so one computer's copies merge only at the same folder (packages/gx-core/src/sidebar_view/merged.rs).
                        insert_present(
                            &mut project_map,
                            "gitRepositoryRootPath",
                            project.get("gitRepositoryRootPath"),
                        );
                        /*
                         * CDXC:Icons 2026-08-21:
                         * The phone's sessions list ranks project icons exactly
                         * like SidebarV2ProjectIcon does — user image, then the
                         * icon the repository ships, then a typed glyph — so it
                         * needs all three inputs plus the workspace theme color
                         * the branched project rail is drawn from.
                         */
                        let identity_icon = project.get("identityIcon");
                        insert_present(
                            &mut project_map,
                            "icon",
                            identity_icon.and_then(|icon| icon.get("icon")),
                        );
                        insert_present(
                            &mut project_map,
                            "iconDataUrl",
                            identity_icon.and_then(|icon| icon.get("iconDataUrl")),
                        );
                        insert_present(
                            &mut project_map,
                            "iconRef",
                            identity_icon.and_then(|icon| icon.get("iconRef")),
                        );
                        insert_present(
                            &mut project_map,
                            "themeColor",
                            identity_icon.and_then(|icon| icon.get("themeColor")),
                        );
                        insert_present(
                            &mut project_map,
                            "ghostColor",
                            identity_icon.and_then(|icon| icon.get("ghostColor")),
                        );
                        insert_present(
                            &mut project_map,
                            "discoveredIconDataUrl",
                            project.get("discoveredIconDataUrl"),
                        );
                        // The same icon as a content ref, when gxserver sent refs for an
                        // `--icon-refs` summary (inventory.rs).
                        insert_present(
                            &mut project_map,
                            "discoveredIconRef",
                            project.get("discoveredIconRef"),
                        );
                        insert_present(
                            &mut project_map,
                            "worktree",
                            project
                                .get("worktreeJson")
                                .or_else(|| project.get("worktree")),
                        );
                        // A missing folder's mark and sheet on the phone's project header
                        // (server/src/project_folder_problem.rs); sent only while it is missing.
                        if project
                            .get("pathState")
                            .and_then(Value::as_str)
                            .is_some_and(|state| state != "available")
                        {
                            insert_present(&mut project_map, "pathState", project.get("pathState"));
                            insert_present(
                                &mut project_map,
                                "pathProblem",
                                project.get("pathProblem"),
                            );
                        }
                        // Issues Workflow's parts, folded in from the daemon's snapshot (inventory.rs) under the snapshot's own keys: `workMode` (on), `workLinear`, `workGithubOff` and `workTracker`, which pick the phone's Link to rows.
                        if project.get("workMode").and_then(Value::as_bool) == Some(true) {
                            project_map.insert("workMode".to_string(), json!(true));
                            for key in ["workLinear", "workGithubOff"] {
                                if project.get(key).and_then(Value::as_bool) == Some(true) {
                                    project_map.insert(key.to_string(), json!(true));
                                }
                            }
                            insert_present(
                                &mut project_map,
                                "workTracker",
                                project.get("workTracker"),
                            );
                        }
                        // CDXC:Workspaces 2026-10-09 SEE-ALSO: the phone filters by these exactly as gx-core `WindowWorkspace::shows_project` does (apps/mobile/app/src/workspaces/workspaceFilter.ts); sent under the presentation snapshot's own keys and rules.
                        if crate::workspaces::workspaces_feature_enabled() {
                            if let Some(workspace_id) =
                                crate::workspaces::stored_project_workspace_id(project)
                            {
                                project_map.insert("workspaceId".to_string(), json!(workspace_id));
                            }
                        }
                        Value::Object(project_map)
                    })
                    .collect(),
            ),
        );
    }
    // CDXC:Projects 2026-12-21 WHY: Only a phone that can load listRecentProjects on
    // demand asks for a preview. Preserve repository order and offline folders. Looking
    // at one extra valid row tells the phone whether another read is needed.
    const PREVIEW: usize = 30;
    let mut recent_projects = result
        .get("recentProjects")
        .and_then(Value::as_array)
        .map(|projects| {
            projects
                .iter()
                .filter_map(|project| {
                    let project_id = project.get("projectId")?.as_str()?.trim();
                    if project_id.is_empty() {
                        return None;
                    }
                    let mut recent = Map::new();
                    insert_present(&mut recent, "path", project.get("path"));
                    recent.insert("projectId".to_string(), json!(project_id));
                    insert_present(&mut recent, "recentClosedAt", project.get("recentClosedAt"));
                    insert_present(&mut recent, "sessionCount", project.get("sessionCount"));
                    insert_present(&mut recent, "title", project.get("title"));
                    Some(Value::Object(recent))
                })
                .take(if recent_preview {
                    PREVIEW + 1
                } else {
                    usize::MAX
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if recent_preview && recent_projects.len() > PREVIEW {
        recent_projects.truncate(PREVIEW);
        map.insert("moreRecentProjects".to_string(), json!(true));
    }
    map.insert("recentProjects".to_string(), Value::Array(recent_projects));
    insert_present(&mut map, "revision", result.get("revision"));
    map.insert(
        "sessions".to_string(),
        Value::Array(
            ordered_sessions
                .iter()
                .map(|session| to_mobile_session_summary(session))
                .collect(),
        ),
    );
    if let Some(collections) =
        to_mobile_sidebar_project_collections(result.get("sidebarProjectCollections"))
    {
        map.insert("sidebarProjectCollections".to_string(), collections);
    }
    if let Some(spaces) = to_mobile_sidebar_spaces(result.get("sidebarSpaces")) {
        map.insert("sidebarSpaces".to_string(), spaces);
    }
    if let Some(tags) = to_mobile_custom_session_tags(result.get("customSessionTags")) {
        map.insert("customSessionTags".to_string(), tags);
    }
    if let Some(groups) = to_mobile_workspace_groups(result.get("workspaceGroups")) {
        map.insert("workspaceGroups".to_string(), groups);
    }
    // Already checked by gxserver (extensions/panel.rs); the phone draws them from phase 3.
    insert_present(&mut map, "extensionPanels", result.get("extensionPanels"));
    // Built by gxserver (extensions/script/host.rs); the phone draws the chat's actions and slots.
    insert_present(&mut map, "chatExtensions", result.get("chatExtensions"));
    // Already normalized by gxserver (`SidebarWorkspacesState`); the phone re-narrows it on parse.
    if crate::workspaces::workspaces_feature_enabled() {
        insert_present(
            &mut map,
            "sidebarWorkspaces",
            result.get("sidebarWorkspaces"),
        );
    }
    Value::Object(map)
}

/// `builtInFeatures`: the ids of this computer's whole-feature built-in extensions that are on,
/// and `builtInFeaturesOff` the ones that are off, evaluated from an already-read settings map so
/// callers do not re-read the settings file four times per summary build.
///
/// CDXC:VoiceMode 2026-10-21 WHY: the phone reads no settings of the computer, and Read aloud is a built-in extension of the computer the chat lives on, so the phone learns its switch here, in the one poll it already makes per computer. One generic list serves every future built-in feature; a computer too old to send it means every one is off. The rule is the settings catalog's (`enabled_features_with`), so the phone, the desktop and `ghostex settings` agree.
/// SEE-ALSO: packages/settings-catalog/src/data/official_extensions.rs (`readAloud`), docs/2026-10-20/voice-mode/read-aloud-client-contract.md.
pub(crate) fn insert_built_in_features_from_settings(
    map: &mut Map<String, Value>,
    settings: &Map<String, Value>,
) {
    use ghostex_settings_catalog::built_in_extensions;
    let mut features = built_in_extensions::enabled_features_with(|key| {
        settings.get(key).and_then(Value::as_bool)
    });
    /*
    CDXC:ProjectBoard 2026-11-13 DECISION:
    User: "don't show on phone if beads disabled on pc and skip this code, don't run it unless beads extension is enabled on that pc". The Beads view is a view, not a whole-feature entry, so its id (`kanban`) joins `builtInFeatures` here only while its switch (Settings > Extensions > Beads, `kanbanViewTabHidden`) is on. The phone shows its Beads rows and makes Beads calls only for a computer that lists it, so a computer too old to send it counts as off. Older phones ignore ids they do not know.
    SEE-ALSO: apps/mobile/app/src/beads/featureSwitch.ts, server/src/ghostex_cli/session_chat_rpc.rs (the bridge refuses Beads calls while it is off).
    */
    if built_in_extensions::enabled(settings, built_in_extensions::BEADS) {
        features.push(built_in_extensions::BEADS);
    }
    // The Control panel button had a Beta switch until 2027-01-02 and is there for everybody since
    // (CDXC:Coordinators 2027-01-02 in server/src/coordinators/kinds.rs). Phones show theirs only
    // for a computer that lists it, so one from before that day still counts as switched off.
    // SEE-ALSO: apps/mobile/app/src/coordinators/controlPanelSwitch.ts.
    features.push("coordinatorControlPanel");
    let mut features_off = built_in_extensions::disabled_features_with(|key| {
        settings.get(key).and_then(Value::as_bool)
    });
    /*
    CDXC:Experience 2026-12-27 DECISION:
    The user put the question "How often do you use agents in the terminal?" on the phone too, and "the phone follows the answer on each computer". `agentsInTerminal` is a setting, not a built-in feature, so its id joins one of the two lists here: `builtInFeatures` while this computer's answer shows agents in the terminal (Daily), `builtInFeaturesOff` while it hides them (Rarely or Sometimes). A computer too old to know the question is in neither, which the phone reads as shown and leaves the question out of its Settings; an older phone ignores the id.
    SEE-ALSO: apps/mobile/app/src/sessions/agentsInTerminalSwitch.ts, packages/settings-catalog/src/agents_in_terminal.rs.
    */
    if ghostex_settings_catalog::agents_in_terminal::shown(settings) {
        features.push(ghostex_settings_catalog::agents_in_terminal::KEY);
    } else {
        features_off.push(ghostex_settings_catalog::agents_in_terminal::KEY);
    }
    map.insert("builtInFeatures".to_string(), json!(features));
    // CDXC:VoiceMode 2026-10-25 WHY: a feature that is on by default (the voice agent) cannot be read from `builtInFeatures`, where a computer too old to know its switch leaves it out; `builtInFeaturesOff` names it only when this computer has it switched off (`disabled_features_with`).
    map.insert("builtInFeaturesOff".to_string(), json!(features_off));
}

fn mobile_sort_order(session: &Value) -> f64 {
    const MAX_SAFE_INTEGER: f64 = 9007199254740991.0;
    session
        .get("sortOrder")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(MAX_SAFE_INTEGER)
}

pub(super) fn to_mobile_workspace_groups(workspace_groups: Option<&Value>) -> Option<Value> {
    let object = workspace_groups?.as_object()?;
    let project_order: Vec<Value> = object
        .get("projectOrder")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|value| matches!(value, Value::String(text) if !text.is_empty()))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let mut projects = Map::new();
    if let Some(project_map) = object.get("projects").and_then(Value::as_object) {
        for (project_id, project_groups) in project_map {
            let mut groups: Vec<Value> = Vec::new();
            if let Some(list) = project_groups.get("groups").and_then(Value::as_array) {
                for group in list {
                    let group_id = match group.get("groupId") {
                        Some(Value::String(text)) if !text.is_empty() => text,
                        _ => continue,
                    };
                    let session_ids: Vec<Value> = group
                        .get("sessionIds")
                        .and_then(Value::as_array)
                        .map(|ids| {
                            ids.iter()
                                .filter(|value| {
                                    matches!(value, Value::String(text) if !text.is_empty())
                                })
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    let title = match group.get("title") {
                        Some(Value::String(text)) if !text.is_empty() => text.clone(),
                        _ => group_id.clone(),
                    };
                    groups.push(json!({
                        "groupId": group_id,
                        "sessionIds": session_ids,
                        "title": title,
                    }));
                }
            }
            if !groups.is_empty() {
                projects.insert(project_id.clone(), json!({ "groups": groups }));
            }
        }
    }
    if project_order.is_empty() && projects.is_empty() {
        return None;
    }
    Some(json!({ "projectOrder": project_order, "projects": projects }))
}

pub(super) fn to_mobile_sidebar_project_collections(
    collections_state: Option<&Value>,
) -> Option<Value> {
    /*
     * CDXC:Projects 2026-07-18-00:00:
     * Mobile keeps the server-normalized {order, collections} contract but
     * re-sanitizes rows because fallback caches may carry stale shapes. Empty
     * overlays collapse to an absent key so phones can cheaply skip rendering.
     */
    let object = collections_state?.as_object()?;
    let mut collections = Map::new();
    if let Some(entries) = object.get("collections").and_then(Value::as_object) {
        for (collection_id, collection) in entries {
            if collection_id.is_empty() {
                continue;
            }
            let project_ids: Vec<Value> = collection
                .get("projectIds")
                .and_then(Value::as_array)
                .map(|ids| {
                    ids.iter()
                        .filter(|value| matches!(value, Value::String(text) if !text.is_empty()))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if project_ids.is_empty() {
                continue;
            }
            let title = match collection.get("title") {
                Some(Value::String(text)) if !text.is_empty() => text.clone(),
                _ => collection_id.clone(),
            };
            let color = match collection.get("color") {
                Some(Value::String(text)) if !text.is_empty() => text.clone(),
                _ => "transparent".to_string(),
            };
            collections.insert(
                collection_id.clone(),
                json!({
                    "collectionId": collection_id,
                    "color": color,
                    "projectIds": project_ids,
                    "title": title,
                }),
            );
        }
    }
    if collections.is_empty() {
        return None;
    }
    let mut order: Vec<Value> = Vec::new();
    let mut seen_order_ids = std::collections::HashSet::new();
    if let Some(entries) = object.get("order").and_then(Value::as_array) {
        for entry in entries {
            let Some(id) = entry.as_str() else { continue };
            if collections.contains_key(id) && seen_order_ids.insert(id.to_string()) {
                order.push(Value::String(id.to_string()));
            }
        }
    }
    for collection_id in collections.keys() {
        if seen_order_ids.insert(collection_id.clone()) {
            order.push(Value::String(collection_id.clone()));
        }
    }
    let next_collection_number = object
        .get("nextCollectionNumber")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 1)
        .unwrap_or((collections.len() as i64) + 1);
    Some(json!({
        "collections": collections,
        "nextCollectionNumber": next_collection_number,
        "order": order,
    }))
}

fn to_mobile_sidebar_spaces(spaces_state: Option<&Value>) -> Option<Value> {
    /*
     * CDXC:Spaces 2026-08-27:
     * Mobile keeps the server-normalized {order, spaces} contract but
     * re-sanitizes rows because fallback caches may carry stale shapes. A Space
     * with no members is kept — it is a real, selectable, still-empty filter —
     * so only a document with no Spaces at all collapses to an absent key.
     */
    let object = spaces_state?.as_object()?;
    let mut spaces = Map::new();
    if let Some(entries) = object.get("spaces").and_then(Value::as_object) {
        for (space_id, space) in entries {
            if space_id.is_empty() {
                continue;
            }
            let member_ids = |key: &str| -> Vec<Value> {
                space
                    .get(key)
                    .and_then(Value::as_array)
                    .map(|ids| {
                        ids.iter()
                            .filter(
                                |value| matches!(value, Value::String(text) if !text.is_empty()),
                            )
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let name = match space.get("name") {
                Some(Value::String(text)) if !text.is_empty() => text.clone(),
                _ => space_id.clone(),
            };
            let icon = match space.get("icon") {
                Some(Value::String(text)) if !text.is_empty() => text.clone(),
                _ => "stack".to_string(),
            };
            let color = match space.get("color") {
                Some(Value::String(text)) if !text.is_empty() => text.clone(),
                _ => "#4f5663".to_string(),
            };
            // The Space's icon choice (CDXC:Spaces 2026-12-22 in gx-protocol space_icon.rs) is
            // applied here, so a phone older than it draws the Space's own look. `iconSource`
            // goes along only for the phone to follow the first project in its own list's order.
            let choice = ghostex_gx_protocol::SpaceIconChoice::read(
                space.get("iconSource").and_then(Value::as_str),
                &icon,
                space.get("logo").and_then(Value::as_str),
            );
            let (icon, logo) = choice.own_look(&icon, space.get("logo").and_then(Value::as_str));
            let mut row = json!({
                "color": color,
                "icon": icon,
                "memberCollectionIds": member_ids("memberCollectionIds"),
                "memberProjectIds": member_ids("memberProjectIds"),
                "name": name,
                "spaceId": space_id,
            });
            // The workspace the Space belongs to; absent = the default workspace.
            if let Some(Value::String(workspace_id)) = space
                .get("workspaceId")
                .filter(|_| crate::workspaces::workspaces_feature_enabled())
            {
                if !workspace_id.is_empty() {
                    row["workspaceId"] = json!(workspace_id);
                }
            }
            // Hide Space (CDXC:Spaces 2026-11-21 in gx-core sidebar_view/spaces.rs); a phone older
            // than it ignores the field and keeps showing the Space.
            if space.get("hidden").and_then(Value::as_bool) == Some(true) {
                row["hidden"] = json!(true);
            }
            if space.get("muted").and_then(Value::as_bool) == Some(true) {
                row["muted"] = json!(true);
            }
            // The Space's uploaded logo (CDXC:Spaces 2026-12-07 in gx-protocol side_state.rs
            // `is_space_logo`); a phone older than it ignores the field and keeps the icon. With
            // `--icon-refs` it travels as `logoRef` (icon_refs.rs).
            if let Some(logo) = logo.filter(|logo| ghostex_gx_protocol::is_space_logo(logo)) {
                row["logo"] = json!(logo);
            }
            if choice.first_project {
                row["iconSource"] = json!("firstProject");
            }
            spaces.insert(space_id.clone(), row);
        }
    }
    if spaces.is_empty() {
        return None;
    }
    let mut order: Vec<Value> = Vec::new();
    let mut seen_order_ids = std::collections::HashSet::new();
    if let Some(entries) = object.get("order").and_then(Value::as_array) {
        for entry in entries {
            let Some(id) = entry.as_str() else { continue };
            if spaces.contains_key(id) && seen_order_ids.insert(id.to_string()) {
                order.push(Value::String(id.to_string()));
            }
        }
    }
    for space_id in spaces.keys() {
        if seen_order_ids.insert(space_id.clone()) {
            order.push(Value::String(space_id.clone()));
        }
    }
    Some(json!({
        "order": order,
        "spaces": spaces,
    }))
}

fn to_mobile_custom_session_tags(tags_state: Option<&Value>) -> Option<Value> {
    /*
     * CDXC:Sessions 2026-09-11 WHY:
     * Mobile keeps the server-normalized {order, tags} contract but re-sanitizes
     * rows because fallback caches may carry stale shapes, exactly like the
     * Spaces compactor above it. An empty catalog collapses to an absent key.
     */
    let object = tags_state?.as_object()?;
    let mut tags = Map::new();
    if let Some(entries) = object.get("tags").and_then(Value::as_object) {
        for (tag_id, tag) in entries {
            if !crate::custom_session_tags::is_custom_session_tag_id(tag_id) {
                continue;
            }
            let name = match tag.get("name") {
                Some(Value::String(text)) if !text.is_empty() => text.clone(),
                _ => "Tag".to_string(),
            };
            let icon = match tag.get("icon") {
                Some(Value::String(text)) if !text.is_empty() => text.clone(),
                _ => "sparkles".to_string(),
            };
            let color = match tag.get("color") {
                Some(Value::String(text)) if !text.is_empty() => text.clone(),
                _ => "#f3cc5f".to_string(),
            };
            tags.insert(
                tag_id.clone(),
                json!({
                    "color": color,
                    "icon": icon,
                    "name": name,
                    "tagId": tag_id,
                }),
            );
        }
    }
    if tags.is_empty() {
        return None;
    }
    let mut order: Vec<Value> = Vec::new();
    let mut seen_order_ids = std::collections::HashSet::new();
    if let Some(entries) = object.get("order").and_then(Value::as_array) {
        for entry in entries {
            let Some(id) = entry.as_str() else { continue };
            if tags.contains_key(id) && seen_order_ids.insert(id.to_string()) {
                order.push(Value::String(id.to_string()));
            }
        }
    }
    for tag_id in tags.keys() {
        if seen_order_ids.insert(tag_id.clone()) {
            order.push(Value::String(tag_id.clone()));
        }
    }
    Some(json!({
        "order": order,
        "tags": tags,
    }))
}

/// One session as the phone's summary carries it: both CLI whitelists over the same presentation row the
/// session inventory consumes. The tests use it, and the Live Activity sender builds the phone's banner
/// from it (server/src/live_activity/runtime.rs), so the banner reads exactly what the phone reads.
pub(crate) fn mobile_summary_for_session(
    session: &Value,
    project: &Value,
    presentation: &Value,
) -> Value {
    let cli = super::to_cli_session(session, Some(project), 0, Some(presentation), Some(0));
    to_mobile_session_list(&json!({ "sessions": [cli] }), &Map::new())["sessions"][0].clone()
}

/// The session as its dots read it: what is snoozed in the Inbox draws none, on every phone
/// (gx-protocol `PresentationSession::quieted`, the same rule).
fn quieted(session: &Value) -> Value {
    let mut quiet = session.clone();
    let Some(fields) = quiet.as_object_mut() else {
        return quiet;
    };
    for key in [
        "awaitingApproval",
        "awaitingAnswer",
        "blockedSince",
        "blockedReason",
    ] {
        fields.remove(key);
    }
    if fields.get("quotaWaitState").and_then(Value::as_str) == Some("blocked") {
        fields.insert("quotaWaitState".to_string(), json!("waiting"));
    }
    let finished = session.pointer("/attention/kind").and_then(Value::as_str) == Some("finished");
    if fields.get("activity").and_then(Value::as_str) == Some("attention") && !finished {
        fields.insert("activity".to_string(), json!("idle"));
        fields.remove("attention");
    }
    quiet
}

fn to_mobile_session_summary(session: &Value) -> Value {
    let quiet = (session.get("waitSnoozed") == Some(&Value::Bool(true))).then(|| quieted(session));
    let session = quiet.as_ref().unwrap_or(session);
    let s = |key: &str| session.get(key);
    let mut map = Map::new();
    // CDXC:Drafts 2026-11-02 SEE-ALSO: apps/mobile/app/src/contract/sessionDrafts.ts and draftArrivals.ts need the draft marker and creation clock to put every unsent session into Drafts and to open Drafts when a new one lands there (packages/gx-core/src/sidebar_view/draft_arrivals.rs); the composer-text flag draws the row's draft dot.
    insert_js(&mut map, "createdAt", &[s("createdAt")]);
    insert_js(&mut map, "forkedFromSessionId", &[s("forkedFromSessionId")]);
    // CDXC:SideChats 2027-01-01 WHY:
    // Use the live chat's sideChatOf shape. Older phones hide sideChatParentSessionId rows
    // without moving their approval and question dots to the parent in the Project list.
    if let Some(parent) = s(crate::side_chats::PARENT_KEY).and_then(Value::as_str) {
        map.insert(
            "sideChatOf".to_string(),
            json!({ "parentSessionId": parent }),
        );
    }
    insert_js(&mut map, "isDraft", &[s("isDraft")]);
    insert_js(&mut map, "hasComposerDraft", &[s("hasComposerDraft")]);
    insert_js(&mut map, "activity", &[s("activity")]);
    // CDXC:SessionStatus 2026-10-14 SEE-ALSO: the session's OSC 7501 records (server/src/program_status/presentation.rs), for a phone that wants the program's own message.
    insert_non_null(&mut map, "programStatus", s("programStatus"));
    insert_js(&mut map, "agent", &[s("agent"), s("agentId")]);
    insert_js(&mut map, "agentIcon", &[s("agentIcon")]);
    // CDXC:AgentBox 2026-10-01 SEE-ALSO: the box a session runs in (`PresentationAgentbox`); the phone keeps a started box session on its terminal like gx-core's `session_chat_view_unavailable`.
    insert_non_null(&mut map, "agentbox", s("agentbox"));
    insert_js(&mut map, "agentName", &[s("agentName")]);
    insert_js(&mut map, "alias", &[s("alias")]);
    insert_js(&mut map, "displayTitle", &[s("displayTitle"), s("title")]);
    insert_js(&mut map, "groupId", &[s("groupId")]);
    insert_js(&mut map, "isFavorite", &[s("isFavorite")]);
    // CDXC:Sessions 2026-09-11 WHY: the summary forwarded only isFavorite, so the phone could never show a non-Favorite tag; sessionTag is the marker every other surface renders.
    insert_js(&mut map, "sessionTag", &[s("sessionTag")]);
    insert_js(&mut map, "isFocused", &[s("isFocused")]);
    insert_js(&mut map, "isLive", &[s("isLive")]);
    insert_js(&mut map, "isParked", &[s("isParked")]);
    insert_js(&mut map, "isPinned", &[s("isPinned")]);
    insert_js(&mut map, "isSleeping", &[s("isSleeping")]);
    insert_js(&mut map, "kind", &[s("kind")]);
    insert_js(
        &mut map,
        "lastInteractionAt",
        &[s("lastInteractionAt"), s("lastActiveAt"), s("updatedAt")],
    );
    insert_js(&mut map, "nativePaneState", &[s("nativePaneState")]);
    insert_js(&mut map, "projectId", &[s("projectId")]);
    insert_js(&mut map, "projectName", &[s("projectName")]);
    insert_js(&mut map, "projectPath", &[s("projectPath")]);
    insert_js(&mut map, "provider", &[s("provider")]);
    insert_js(
        &mut map,
        "providerSessionName",
        &[s("providerSessionName"), s("sessionPersistenceName")],
    );
    insert_js(
        &mut map,
        "providerSessionState",
        &[s("providerSessionState")],
    );
    insert_js(&mut map, "sessionId", &[s("sessionId")]);
    insert_js(
        &mut map,
        "shouldSubmitStagedFirstPromptTitleCommand",
        &[s("shouldSubmitStagedFirstPromptTitleCommand")],
    );
    /*
     * CDXC:StateSync 2026-07-29-00:00:
     * The settle/snooze lifecycle rides the one poll mobile already makes, so
     * the phone can render the same settled/snoozed shelves as the desktop
     * inbox without a second round trip. Absent keys mean "no lifecycle state".
     */
    insert_js(&mut map, "settledAt", &[s("settledAt")]);
    insert_js(&mut map, "settledOverride", &[s("settledOverride")]);
    insert_js(&mut map, "snoozedAt", &[s("snoozedAt")]);
    insert_js(&mut map, "snoozedUntil", &[s("snoozedUntil")]);
    /*
     * CDXC:Git 2026-07-29-00:00:
     * The card row's git/PR state rides the same poll mobile already makes, so
     * the phone can render branch, +n −n, and the PR badge without a second
     * round trip or a git binary of its own.
     */
    insert_js(&mut map, "gitStatus", &[s("gitStatus")]);
    // CDXC:WorkMode 2026-10-09 WHY: the same second-whitelist trap as the keys around it: the phone's Copy submenu needs the session's PR, Linear and issue links, and `to_cli_session` forwarding `work` is not enough because this compactor drops everything it does not name.
    insert_non_null(&mut map, "work", s("work"));
    // CDXC:SessionLinks 2026-10-24 WHY: the same second-whitelist trap: the phone's chat strip and its links sheet read the session's links from here.
    insert_non_null(&mut map, "links", s("links"));
    // CDXC:ClaudeCloud 2026-10-23 WHY: the same second-whitelist trap: the phone's row needs the Claude cloud record (state, claude.ai link) to mark the row and open the session's page on a tap.
    insert_non_null(&mut map, "claudeCloud", s("claudeCloud"));
    // CDXC:CloudBoxes 2026-11-02 WHY: the same second-whitelist trap: the phone's row draws the ☁ badge of a session on a Cloud Box from it.
    insert_non_null(&mut map, "cloudBox", s("cloudBox"));
    /*
     * CDXC:SessionChat 2026-08-21-b:
     * The dot of waiting messages on the phone's session row reads the first. This compactor is a
     * SECOND whitelist after `to_cli_session`'s: forwarding them there only is
     * not enough, because everything not named here is dropped again before the
     * summary reaches the phone. `queuedPromptCount` includes `failed` rows; absent
     * means no dot. Phones before 2026-12-28 draw a badge with the number, which
     * `queuedPromptFailedCount` turns red.
     */
    insert_js(
        &mut map,
        "queuedPromptCount",
        &[s("queuedUserPromptCount"), s("queuedPromptCount")],
    );
    insert_js(
        &mut map,
        "queuedPromptFailedCount",
        &[s("queuedPromptFailedCount")],
    );
    insert_js(&mut map, "hasComposerDraft", &[s("hasComposerDraft")]);
    // CDXC:SessionTitles 2026-10-12 WHY: the same second-whitelist trap: the phone shakes the row title and prefills Rename from the rename the agent never confirmed.
    insert_js(&mut map, "renameFailedTitle", &[s("renameFailedTitle")]);
    insert_js(&mut map, "renameFailedAt", &[s("renameFailedAt")]);
    /*
     * CDXC:SessionNotes 2026-08-24:
     * Same SECOND-whitelist trap as the queue counts above: forwarding these in
     * `to_cli_session` only is not enough, because everything not named here is
     * dropped again before the summary reaches the phone. `sessionNote` draws
     * the row's note dot and its note text; `agentSessionId` gates the
     * "Session note" long-press item, because a session with no provider
     * conversation has nothing to attach a note to.
     */
    insert_js(&mut map, "sessionNote", &[s("sessionNote")]);
    insert_js(&mut map, "agentSessionId", &[s("agentSessionId")]);
    // CDXC:Coordinators 2026-10-01 WHY: the same second-whitelist trap: the phone draws the coordinator's crown in place of the agent logo from this field, and nests each open thread under its coordinator from the link and thread state below.
    insert_js(&mut map, "coordinatorRole", &[s("coordinatorRole")]);
    // Its project's main coordinator (coordinators/main_coordinator.rs): the phone's "Main" tag.
    insert_js(&mut map, "isMainCoordinator", &[s("isMainCoordinator")]);
    // When the user picked it: the phone's one crown per project goes by it (apps/mobile/app/src/contract/oneMainCoordinator.ts).
    insert_js(
        &mut map,
        "mainCoordinatorPickedAt",
        &[s("mainCoordinatorPickedAt")],
    );
    // The phone's session search leaves a coordinator's thread out, also one a coordinator on
    // another computer started here (CDXC:Coordinators 2026-12-05 DECISION in coordinators/user_lists.rs).
    insert_js(
        &mut map,
        "startedByCoordinator",
        &[s("startedByCoordinator")],
    );
    // The same second-whitelist trap for Chief's flag (cli_session.rs).
    insert_js(&mut map, "isChief", &[s("isChief")]);
    insert_js(&mut map, "chiefEarlier", &[s("chiefEarlier")]);
    // The same trap for the Native <-> Terminal-based switch flag (cli_session.rs).
    insert_js(&mut map, "switchingHostMode", &[s("switchingHostMode")]);
    // The same trap for the Native chat flag (cli_session.rs).
    insert_js(&mut map, "nonCliMode", &[s("nonCliMode")]);
    // The same trap for a GBot chat's bot and opener (server/src/gbots/presentation.rs).
    insert_js(&mut map, "gbotsChat", &[s("gbotsChat")]);
    insert_js(&mut map, "lastMessage", &[s("lastMessage")]);
    insert_js(&mut map, "lastUserMessageAt", &[s("lastUserMessageAt")]);
    insert_js(
        &mut map,
        "coordinatorProjectId",
        &[s("coordinatorProjectId")],
    );
    insert_js(
        &mut map,
        "coordinatorSessionId",
        &[s("coordinatorSessionId")],
    );
    // That coordinator only stands in for the worker's own, closed one (coordinators/left_workers.rs).
    insert_js(&mut map, "coordinatorStandsIn", &[s("coordinatorStandsIn")]);
    insert_js(
        &mut map,
        "coordinatorThreadState",
        &[s("coordinatorThreadState")],
    );
    // The same trap for lead links (server/src/agents/lead_links): the phone nests a linked
    // session under its lead and draws the lead's link count.
    insert_js(&mut map, "leadProjectId", &[s("leadProjectId")]);
    insert_js(&mut map, "leadSessionId", &[s("leadSessionId")]);
    insert_js(&mut map, "isLead", &[s("isLead")]);
    insert_js(&mut map, "leadLinkCount", &[s("leadLinkCount")]);
    // The same trap for subworkers (server/src/agents/subworker_links).
    insert_js(&mut map, "isSubworker", &[s("isSubworker")]);
    // CDXC:Sidebar 2026-11-09 SEE-ALSO: the same second-whitelist trap: the coordinator's threads
    // on other computers, which the phone's Unified list nests under it (cli_session.rs), each named
    // by the `globalRef` its own computer gives it, so that computer's summary carries it too.
    insert_js(&mut map, "globalRef", &[s("globalRef")]);
    // A moved session's old refs, which the CLI's selector still matches (no_project/moved_refs.rs).
    insert_js(&mut map, "previousGlobalRefs", &[s("previousGlobalRefs")]);
    insert_js(
        &mut map,
        "coordinatorRemoteThreads",
        &[s("coordinatorRemoteThreads")],
    );
    /*
     * CDXC:DelayedSend 2026-09-03:
     * Same SECOND-whitelist trap once more: `to_cli_session` forwarded the
     * Delayed Send and Close After Done projections for a long time, but this
     * compactor never named them, so a timer armed from the desktop sidebar
     * never reached the phone's session row or its Session Automations dialog.
     * `delayedSendRemainingLabel` paints the yellow clock and the trailing
     * countdown, `delayedSendDeadlineAt` lets the row tick that countdown
     * between polls, the two `sendWhen*Active` flags preselect the dialog's
     * trigger, and `closeAfterDone` paints the pastel-red clock. All absent
     * means "no timer", which is also what a daemon without the projections
     * publishes.
     */
    insert_js(
        &mut map,
        "delayedSendRemainingLabel",
        &[s("delayedSendRemainingLabel")],
    );
    insert_js(
        &mut map,
        "delayedSendDeadlineAt",
        &[s("delayedSendDeadlineAt")],
    );
    insert_js(
        &mut map,
        "sendWhenAgentStopsActive",
        &[s("sendWhenAgentStopsActive")],
    );
    insert_js(
        &mut map,
        "sendWhenAllProjectSessionsStopActive",
        &[s("sendWhenAllProjectSessionsStopActive")],
    );
    insert_js(&mut map, "closeAfterDone", &[s("closeAfterDone")]);
    /*
     * CDXC:SessionStatus 2026-09-25 WHY:
     * Same SECOND-whitelist trap: the phone row draws the desktop row's status, so it needs the question count, the background-work marker, the Close After Done deadline it counts down from, and, while the session is in attention, the attention event the completion flash is keyed by. Each is absent when it has nothing to say (a zero count, no attention), which keeps the summary as small as before for idle rows and is also what an older daemon sends.
     */
    if s("pendingQuestionCount")
        .and_then(Value::as_u64)
        .is_some_and(|count| count > 0)
    {
        insert_js(
            &mut map,
            "pendingQuestionCount",
            &[s("pendingQuestionCount")],
        );
    }
    insert_js(
        &mut map,
        "backgroundWorkDetectedAt",
        &[s("backgroundWorkDetectedAt")],
    );
    insert_js(&mut map, "unseenNewsAt", &[s("unseenNewsAt")]);
    insert_js(&mut map, "awaitingApproval", &[s("awaitingApproval")]);
    insert_js(&mut map, "awaitingAnswer", &[s("awaitingAnswer")]);
    // The red not-moving dot (server/src/coordinators/stall.rs), which the phone's Unified list
    // counts as needing you, as gx-core does (CDXC:Sidebar 2026-11-09 in unified_sidebar/tree.rs);
    // absent while it moves, which is also what an older gxserver sends.
    insert_js(&mut map, "stuckSince", &[s("stuckSince")]);
    // The Unified list's working start and failed model change (CDXC:Sidebar 2026-10-30 in cli_session.rs).
    insert_js(&mut map, "workingStartedAt", &[s("workingStartedAt")]);
    insert_js(
        &mut map,
        "modelSelectionFailure",
        &[s("modelSelectionFailure")],
    );
    insert_js(&mut map, "sendFailure", &[s("sendFailure")]);
    // CDXC:Notifications 2026-11-08 SEE-ALSO: the phone row draws the desktop row's blocked red
    // dot beside the send-failure dot; absent while not blocked, which is also what an older daemon sends.
    insert_js(&mut map, "blockedSince", &[s("blockedSince")]);
    insert_js(&mut map, "blockedReason", &[s("blockedReason")]);
    // Who handles a blocked or stuck red dot instead of the user (server/src/presentation/
    // attention_alerts.rs): the phone turns a coordinator red only for a worker's wait nobody else
    // handles (CDXC:Coordinators 2026-12-04 in packages/gx-core/src/sidebar_view/view.rs
    // `SessionRow::is_worker`). Absent while the user handles it, as from an older gxserver.
    insert_js(&mut map, "blockedAlertedBy", &[s("blockedAlertedBy")]);
    insert_js(&mut map, "stuckHandledBy", &[s("stuckHandledBy")]);
    insert_js(&mut map, "quotaResetsAt", &[s("quotaResetsAt")]);
    insert_js(&mut map, "quotaWaitState", &[s("quotaWaitState")]);
    insert_js(
        &mut map,
        "closeAfterDoneDeadlineAt",
        &[s("closeAfterDoneDeadlineAt")],
    );
    if s("activity").and_then(Value::as_str) == Some("attention") {
        insert_js(&mut map, "attention", &[s("attention")]);
    }
    insert_js(&mut map, "sortOrder", &[s("sortOrder")]);
    // CDXC:Sidebar 2026-11-07 SEE-ALSO: the place a pinned session was dragged to (gx-core
    // sidebar_drag/pinned_order.rs), one number across projects, which the phone's Pinned follows.
    insert_non_null(&mut map, "sidebarOrder", s("sidebarOrder"));
    // CDXC:Sidebar 2026-12-22 SEE-ALSO: server/src/domain/repository/session_manual_order.rs; when the session went to the top of the Manual order, which the phone's Manual order sorts rows at the same `sidebarOrder` by. An older phone ignores it and sorts them by creation time.
    insert_non_null(&mut map, "sidebarOrderAt", s("sidebarOrderAt"));
    insert_js(&mut map, "status", &[s("status")]);
    insert_js(&mut map, "surface", &[s("surface")]);
    insert_js(&mut map, "title", &[s("title")]);
    Value::Object(map)
}

#[cfg(test)]
mod space_icon_tests {
    use super::*;

    const LOGO: &str = "data:image/png;base64,iVBORw0KGgo";

    fn row(source: Value) -> Value {
        let state = json!({ "order": ["work"], "spaces": { "work": { "spaceId": "work",
            "name": "Work", "icon": "rocket", "color": "#3f8fc7", "logo": LOGO,
            "memberCollectionIds": [], "memberProjectIds": [], "iconSource": source } } });
        to_mobile_sidebar_spaces(Some(&state)).expect("spaces")["spaces"]["work"].clone()
    }

    /// A phone without the choice reads `icon` and `logo` alone, so they carry the Space's own look.
    #[test]
    fn a_phone_gets_the_spaces_own_look_and_whether_it_follows_its_first_project() {
        let plain = row(Value::Null);
        assert_eq!(
            (&plain["icon"], &plain["logo"]),
            (&json!("rocket"), &json!(LOGO))
        );
        assert_eq!(plain.get("iconSource"), None);
        let color = row(json!("firstProject:color"));
        assert_eq!(color["icon"], json!("colorTile"));
        assert_eq!(color.get("logo"), None);
        assert_eq!(color["iconSource"], json!("firstProject"));
        let icon = row(json!("icon"));
        assert_eq!((&icon["icon"], icon.get("logo")), (&json!("rocket"), None));
        assert_eq!(icon.get("iconSource"), None);
    }
}
