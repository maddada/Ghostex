//! `ghostex project-icon`: the icon a project shows in the sidebar, on every device
//! (server/src/project_icon/chosen.rs). The phone's Edit Project saves through it.

use base64::Engine as _;
use serde_json::{json, Map, Value};

use super::args::parse_args;
use super::output::print_json;
use super::rpc::{call_gxserver_rpc, CliError, CliResult};

const USAGE: &str = "Usage: ghostex project-icon (--project-id id|--path path|--name name) [automatic|letter|<icon>] [--color #rrggbb] [--picture file] [--computer name] [--json]

Changes the icon a project shows in Ghostex. Nothing in the project's folder changes.

  (nothing)         look for the project's logo again, and say which file it is
  automatic         the logo Ghostex finds in the project's folder, else the name's first letter
  letter            the name's first letter, also when the project has a logo
  <icon>            one of the icons of Edit Project, for example rocket, bug, database or world
  --color #rrggbb   the color of the letter or icon
  --picture file    a PNG, JPEG, WebP or GIF file of your own (or its data URL)";
const MAX_PICTURE_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) fn run(args: &[String]) -> CliResult<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "{USAGE}\n\nIcons: {}",
            ghostex_gx_protocol::PROJECT_ICON_IDS.join(", ")
        );
        return Ok(());
    }
    let parsed = parse_args(args);
    let flags = &parsed.flags;
    let mut params = Map::new();
    for key in ["projectId", "path", "name"] {
        if let Some(value) = flags.string_value(key) {
            params.insert(key.to_string(), json!(value));
        }
    }
    if params.is_empty() {
        return Err(CliError::Other(format!(
            "Name the project with --project-id (see \"ghostex projects\"), --path or --name.\n\n{USAGE}"
        )));
    }
    let mut icon = match (flags.string_value("picture"), parsed.rest.first()) {
        (Some(file), None) => json!({ "kind": "image", "dataUrl": picture(&file)? }),
        (Some(_), Some(_)) => {
            return Err(CliError::Other(
                "Give a picture or an icon, not both.".to_string(),
            ))
        }
        (None, Some(kind)) if kind == "automatic" || kind == "letter" => json!({ "kind": kind }),
        (None, Some(id)) => json!({ "kind": "tabler", "icon": id }),
        (None, None) => return look_again(params, flags),
    };
    if let Some(color) = flags.string_value("color") {
        icon["color"] = json!(color);
    }
    params.insert("icon".to_string(), icon);
    let response = call_gxserver_rpc("/api/setProjectIcon", &Value::Object(params), flags)?;
    if flags.truthy("json") {
        print_json(&response);
        return Ok(());
    }
    println!(
        "Changed the icon of {}.",
        project_line(&response["project"])
    );
    Ok(())
}

fn look_again(params: Map<String, Value>, flags: &super::args::Flags) -> CliResult<()> {
    let found = call_gxserver_rpc("/api/findProjectIcon", &Value::Object(params), flags)?;
    if flags.truthy("json") {
        print_json(&found);
        return Ok(());
    }
    println!("{}", project_line(&found));
    println!(
        "  found   {}",
        found["source"].as_str().unwrap_or("no logo in its folder")
    );
    let shown = match found["icon"]["kind"].as_str() {
        Some("tabler") => found["icon"]["icon"].as_str().unwrap_or("an icon"),
        Some("letter") => "the first letter of its name",
        Some(_) => "a picture chosen for it",
        None if found["source"].is_string() => "that logo",
        None => "the first letter of its name",
    };
    println!("  shows   {shown}");
    Ok(())
}

fn project_line(project: &Value) -> String {
    let text = |key: &str| project[key].as_str().unwrap_or("");
    format!("{} ({})", text("name"), text("projectId"))
}

fn picture(file: &str) -> CliResult<String> {
    // The phone has no file on this computer, so it sends the picture itself.
    if file.starts_with("data:image/") {
        return Ok(file.to_string());
    }
    let unreadable = |error: std::io::Error| CliError::Other(format!("Can't read {file}: {error}"));
    let size = std::fs::metadata(file).map_err(unreadable)?;
    if !size.is_file() || size.len() > MAX_PICTURE_BYTES {
        return Err(CliError::Other(format!(
            "{file} is not a picture file under 8 MB."
        )));
    }
    let bytes = std::fs::read(file).map_err(unreadable)?;
    // gxserver reads what the picture really is from its first bytes.
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}
