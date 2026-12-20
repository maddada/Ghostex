//! `ghostex project-folder add|remove|main <folder>`: a project's extra folders
//! (server/src/domain/project_folders.rs). `add` puts a folder in the project, `remove` takes one
//! out (nothing on disk changes) and `main` swaps an extra folder with the main folder.

use serde_json::{json, Map, Value};

use super::args::parse_args;
use super::output::print_json;
use super::rpc::{call_gxserver_rpc, CliError, CliResult};

const USAGE: &str = "Usage: ghostex project-folder <add|remove|main> <folder> (--project-id id|--path path|--name name) [--json]

A project has one main folder, where its chats start, and can have extra folders. Claude and Codex
get each extra folder as --add-dir and Gemini as --include-directories; other agents are told the
paths. Changes and Files cover every folder.

  add     put <folder> in the project as an extra folder (this computer only)
  remove  take an extra folder out of the project; nothing on disk changes
  main    make an extra folder the main folder; the old main folder becomes an extra folder

Running chats keep the folders they started with until they restart.";

pub(crate) fn run(args: &[String]) -> CliResult<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let parsed = parse_args(args);
    let flags = &parsed.flags;
    let (Some(action), Some(folder)) = (parsed.rest.first(), parsed.rest.get(1)) else {
        return Err(CliError::Other(USAGE.to_string()));
    };
    let endpoint = match action.as_str() {
        "add" => "/api/addProjectFolder",
        "remove" => "/api/removeProjectFolder",
        "main" => "/api/setProjectMainFolder",
        _ => return Err(CliError::Other(USAGE.to_string())),
    };
    let mut params = Map::new();
    params.insert("folder".to_string(), json!(absolute(folder)));
    for key in ["projectId", "path", "name"] {
        if let Some(value) = flags.string_value(key) {
            params.insert(key.to_string(), json!(value));
        }
    }
    if !["projectId", "path", "name"]
        .iter()
        .any(|key| params.contains_key(*key))
    {
        return Err(CliError::Other(format!(
            "Name the project with --project-id (see \"ghostex projects\"), --path or --name.\n\n{USAGE}"
        )));
    }
    let response = call_gxserver_rpc(endpoint, &Value::Object(params), flags)?;
    if flags.truthy("json") {
        print_json(&response);
        return Ok(());
    }
    let project = response.get("project").cloned().unwrap_or(Value::Null);
    let text = |key: &str| project.get(key).and_then(Value::as_str).unwrap_or("");
    println!("{} ({})", text("name"), text("projectId"));
    println!("  main  {}", text("path"));
    for extra in project
        .get("extraFolders")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        println!("  +     {extra}");
    }
    Ok(())
}

/// A folder given relative to where the command runs, made absolute; `~/` is left for gxserver.
fn absolute(folder: &str) -> String {
    let path = std::path::Path::new(folder);
    if path.is_absolute() || folder.starts_with('~') {
        return folder.to_string();
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(path).to_string_lossy().to_string())
        .unwrap_or_else(|_| folder.to_string())
}
