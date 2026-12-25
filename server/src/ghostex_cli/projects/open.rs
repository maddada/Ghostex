//! `ghostex projects open <project id, name or folder> [--then <text>]`: adds the project to the
//! sidebar and brings the chat that asks into it when its turn ends
//! (server/src/no_project/after_turn.rs). A chat stays on its computer.

use serde_json::{json, Value};

use super::text;
use crate::ghostex_cli::agents;
use crate::ghostex_cli::args::{Flags, ParsedArgs};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{
    request_gxserver_rpc, resolve_local_gxserver_target, CliError, CliResult, Target,
};

pub(super) fn run(parsed: &ParsedArgs) -> CliResult<()> {
    let flags = &parsed.flags;
    let wanted = parsed.rest.join(" ");
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return Err(CliError::Other(
            "Name the project: ghostex projects open <project id, name or folder>.".to_string(),
        ));
    }
    let caller = agents::identity::agent_caller()?.ok_or_else(|| {
        CliError::Other(
            "Ghostex can't tell which chat this comes from, so nothing moved. Run it in the chat that is to go to the project. In a terminal, `ghostex add-project <folder>` adds one."
                .to_string(),
        )
    })?;
    let local = resolve_local_gxserver_target()?;
    if flags.string_value("computer").is_some() {
        return Err(CliError::Other(
            "A chat stays on its own computer. For a project on another one, give the user its link from `ghostex projects find`."
                .to_string(),
        ));
    }
    let project = match folder_named(wanted) {
        Some(folder) => add(&local, &folder)?,
        None => known_project(&local, wanted)?,
    };
    let (id, name) = (text(&project, "projectId"), text(&project, "name"));
    if super::parked(&project) {
        let params = json!({ "projectId": id });
        request_gxserver_rpc(
            &local,
            "/api/restoreRecentProject",
            &params,
            &Flags::default(),
        )?;
    }
    if text(&caller, "projectId") == id {
        return done(flags, &project, &format!("This chat is in {name} already."));
    }
    let mut params = json!({
        "projectId": text(&caller, "projectId"),
        "sessionId": text(&caller, "sessionId"),
        "targetProjectId": id,
        "afterTurn": true,
    });
    if let Some(then) = flags.string_value("then") {
        params["then"] = json!(then);
    }
    request_gxserver_rpc(
        &local,
        "/api/moveSessionToProject",
        &params,
        &Flags::default(),
    )?;
    let path = text(&project, "path");
    let says = format!(
        "This chat goes to {name} ({path}) when your reply is finished. Start no work before that."
    );
    done(flags, &project, &says)
}

fn done(flags: &Flags, project: &Value, says: &str) -> CliResult<()> {
    match flags.truthy("json") {
        true => print_json(&json!({
            "ok": true,
            "text": says,
            "projectId": text(project, "projectId"),
            "name": text(project, "name"),
            "path": text(project, "path"),
        })),
        false => println!("{says}"),
    }
    Ok(())
}

/// The folder `wanted` names, when it is no project's name.
fn folder_named(wanted: &str) -> Option<String> {
    let is_path = wanted.starts_with(['~', '.']) || wanted.contains(['/', '\\']);
    if !is_path {
        return None;
    }
    let folder = crate::resume_lookup::expand_home(wanted);
    let folder = std::path::absolute(&folder).unwrap_or(folder);
    folder
        .is_dir()
        .then(|| folder.to_string_lossy().to_string())
}

fn add(local: &Target, folder: &str) -> CliResult<Value> {
    let params = json!({ "path": folder });
    let mut answer =
        request_gxserver_rpc(local, "/api/addProjectPath", &params, &Flags::default())?;
    answer
        .get_mut("project")
        .map(Value::take)
        .filter(|project| !project.is_null())
        .ok_or_else(|| CliError::Other(format!("{folder} could not be added.")))
}

/// A project by its id, or by its name when only one is called that.
fn known_project(target: &Target, wanted: &str) -> CliResult<Value> {
    let projects = super::find::projects_on(target)?;
    if let Some(project) = projects
        .iter()
        .find(|project| text(project, "projectId") == wanted)
    {
        return Ok(project.clone());
    }
    let mut named = projects
        .iter()
        .filter(|project| crate::project_chat::is_users(project))
        .filter(|project| text(project, "name").eq_ignore_ascii_case(wanted));
    match (named.next(), named.next()) {
        (Some(project), None) => Ok(project.clone()),
        (Some(_), Some(_)) => Err(CliError::Other(format!(
            "Several projects are called {wanted}. Use the id from `ghostex projects find`."
        ))),
        (None, _) => Err(CliError::Other(format!(
            "No project and no folder is called {wanted}. `ghostex projects find` looks for one."
        ))),
    }
}
