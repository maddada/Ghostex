//! Where the user put chats in the sidebar, for the phone's list (`chatPlaces` in the summary).
//! gx-core works it out (`flow_lanes/classic.rs`), so the phone only matches ids. An older phone
//! ignores the field, and a phone that gets none lists every chat with its project.

use ghostex_gx_core::flow_lanes::{FlowDocument, FlowProjectIdentity};
use serde_json::{json, Map, Value};

use crate::ghostex_cli::args::Flags;
use crate::ghostex_cli::rpc::call_gxserver_rpc;

/// Adds `chatPlaces` to `summary`, whose projects are the ones the phone lists. `result` is the
/// list it was made from. A gxserver that has no places leaves the summary as it was.
pub(super) fn insert_chat_places(summary: &mut Map<String, Value>, result: &Value, flags: &Flags) {
    let Ok(answer) = call_gxserver_rpc("/api/readFlowLanes", &json!({}), flags) else {
        return;
    };
    // An older one names no server.
    let (Some(lanes), Some(server_id)) = (
        answer.get("flowLanes"),
        answer.get("serverId").and_then(Value::as_str),
    ) else {
        return;
    };
    let projects: Vec<(String, FlowProjectIdentity)> = summary
        .get("projects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|project| identity(project, server_id))
        .collect();
    let groups: Vec<&str> = summary
        .get("sidebarProjectCollections")
        .and_then(|collections| collections.get("collections")?.as_object())
        .into_iter()
        .flat_map(Map::keys)
        .map(String::as_str)
        .collect();
    let mut places = FlowDocument::from_wire(lanes).classic_places_json(&projects, &groups);
    // Home is a Space, so it is there while Spaces are on.
    let has_home = result.get("sidebarSpacesEnabled") != Some(&Value::Bool(false));
    places.insert("home".to_string(), json!(has_home));
    // The chats of Ask Ghostex AI's folder are listed with Ghostex AI, and it is no project of its own.
    let listed = summary.get("projects").and_then(Value::as_array);
    let help_home = listed
        .into_iter()
        .flatten()
        .find(|project| crate::chief::is_help_home_project(project));
    if let Some(id) = help_home.and_then(|project| text(project, "projectId")) {
        places.insert("helpHome".to_string(), json!(id));
    }
    summary.insert("chatPlaces".to_string(), Value::Object(places));
}

/// What a listed project is called in the places. `None` for those that take no chats: Ghostex AI,
/// No project, bots and Autopilot's own.
fn identity(project: &Value, server_id: &str) -> Option<(String, FlowProjectIdentity)> {
    let has_own_list = ["isHome", "isNoProject", "autopilotSupervisorProject"]
        .iter()
        .any(|mark| project.get(mark) == Some(&Value::Bool(true)))
        || ["gbotsBot", "gbotsProject"]
            .iter()
            .any(|mark| project.get(mark).is_some_and(|mark| !mark.is_null()));
    if has_own_list || crate::chief::is_help_home_project(project) {
        return None;
    }
    let id = text(project, "projectId")?;
    // A worktree is called as its parent.
    let worktree = project.get("worktree");
    let parent = |key: &str| worktree.and_then(|worktree| text(worktree, key));
    let of = |own: &str, parents: &str| {
        parent("parentProjectId")
            .and_then(|_| parent(parents))
            .or_else(|| text(project, own))
            .unwrap_or_default()
            .to_string()
    };
    let identity = FlowProjectIdentity {
        server_id: server_id.to_string(),
        project_id: of("projectId", "parentProjectId"),
        path: of("path", "parentProjectPath"),
        title: of("name", "parentProjectName"),
        origin_url: text(project, "gitRemoteOriginUrl").map(str::to_string),
        repository_root_path: text(project, "gitRepositoryRootPath").map(str::to_string),
    };
    Some((id.to_string(), identity))
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    let text = value.get(key)?.as_str()?.trim();
    (!text.is_empty()).then_some(text)
}
