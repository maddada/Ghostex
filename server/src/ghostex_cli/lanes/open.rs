//! `ghostex lanes open`: the lane a coordinator got from New lane becomes a project's (gx-core
//! `flow_lanes/open_project.rs`).

use std::path::PathBuf;

use ghostex_gx_core::flow_lanes::{flow_offers, FlowOfferOf, FlowOpened, FlowScope, FlowSpaceRef};
use serde_json::{json, Value};

use crate::ghostex_cli::agents;
use crate::ghostex_cli::args::{Flags, ParsedArgs};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{
    local_gxserver_server_id, request_gxserver_rpc, resolve_local_gxserver_target, CliError,
    CliResult,
};

use super::change::{argument, change};
use super::load::{load, Loaded};

/// Chats without a lane that are offered for the project's.
const OFFERED: usize = 6;

pub(super) fn run(parsed: &ParsedArgs) -> CliResult<()> {
    let wanted = argument(parsed, 0, "a project or its folder")?;
    let own_id = local_gxserver_server_id().unwrap_or_default();
    let (chat, asks_for_itself) = match parsed.flags.string_value("chat") {
        Some(chat) => (Some(chat.to_string()), false),
        None => {
            let caller = agents::identity::agent_caller()?;
            let caller = caller.map(|caller| agents::text(&caller, "globalRef").to_string());
            (caller.filter(|chat| !chat.is_empty()), true)
        }
    };
    let chat = chat.ok_or_else(|| {
        CliError::Other(
            "Run it in the chat that is to work on the project, or name that chat with --chat."
                .to_string(),
        )
    })?;
    let added = folder_named(wanted).map(add_project).transpose()?;
    let loaded = load()?;
    let chat = match asks_for_itself {
        true => chat,
        false => loaded.chat(&chat)?,
    };
    let key = match &added {
        Some(added) => {
            let mut projects = loaded.list.lanes().flat_map(|lane| &lane.projects);
            let is_it = |copy: &ghostex_gx_core::flow_lanes::FlowCopy| {
                copy.server_id == own_id && copy.project_id == *added
            };
            let found = projects.find(|project| project.copies.iter().any(is_it));
            let found = found.map(|project| project.key.clone());
            found.ok_or_else(|| {
                CliError::Other(format!(
                    "{wanted} is in Ghostex now ({added}), but not in the lanes yet. Try again in a moment."
                ))
            })?
        }
        None => loaded.project(wanted)?,
    };
    let new_lane = match asks_for_itself {
        true => own_new_lane()?,
        false => None,
    };
    let new_lane = new_lane
        .as_ref()
        .map(|(lane, space)| (lane.as_str(), space));
    let opened = loaded.list.open_project(&chat, &key, new_lane);
    let opened = opened.map_err(CliError::Other)?;
    let undo = match opened.edits.is_empty() {
        true => None,
        false => {
            let names = loaded.list.names(&opened.edits);
            let answer = change(
                json!({ "edits": opened.edits, "names": names }),
                &parsed.flags,
            )?;
            let id = answer.get("edit").and_then(Value::as_str);
            id.map(|id| format!("ghostex lanes undo {id}"))
        }
    };
    print_opened(&loaded, &opened, &key, &chat, &own_id, undo, &parsed.flags);
    Ok(())
}

fn print_opened(
    loaded: &Loaded,
    opened: &FlowOpened,
    key: &str,
    chat: &str,
    own_id: &str,
    undo: Option<String>,
    flags: &Flags,
) {
    let lane = loaded.list.lane(&opened.lane);
    let project = lane.and_then(|lane| lane.projects.iter().find(|known| known.key == key));
    let name = project.map_or(key, |project| &project.label);
    let text = match (&opened.led_by, &opened.elsewhere) {
        (_, Some(space)) => format!(
            "{name} is in the Space {}, which has accounts and apps of its own, so your lane stays where it is, with Join for the user",
            space.name
        ),
        (Some(lead), None) => format!(
            "\"{lead}\" leads the lane of {name} already, so you keep a lane of your own under it, with Join for the user"
        ),
        (None, None) => format!("This lane is {name} now, and you lead it"),
    };
    let copies = project
        .map(|project| project.copies.as_slice())
        .unwrap_or_default();
    let here = copies.iter().find(|copy| copy.server_id == own_id);
    let threads = match here.or_else(|| copies.first()) {
        Some(copy) if copy.server_id == own_id => {
            format!(
                "ghostex coordinator start-thread --project-id {}",
                copy.project_id
            )
        }
        Some(copy) => format!(
            "ghostex coordinator start-thread --computer \"{}\" --project-id {}",
            loaded
                .computers
                .get(&copy.server_id)
                .unwrap_or(&copy.server_id),
            copy.project_id
        ),
        None => String::new(),
    };
    let offers = flow_offers(&loaded.list, &FlowScope::default(), name, OFFERED);
    let loose: Vec<(String, String)> = offers
        .into_iter()
        .filter_map(|offer| match offer.of {
            FlowOfferOf::Chat { id, lane: None } if id != chat => Some((id, offer.title)),
            _ => None,
        })
        .collect();
    if flags.truthy("json") {
        print_json(&json!({
            "ok": true,
            "text": text,
            "lane": lane.map(|lane| json!({ "id": lane.id, "name": lane.name })),
            "ledBy": opened.led_by,
            "startThread": threads,
            "looseChats": loose
                .iter()
                .map(|(id, title)| json!({ "ref": id, "title": title }))
                .collect::<Vec<_>>(),
            "undo": undo,
        }));
        return;
    }
    match undo {
        Some(undo) => println!("{text}. Undo: {undo}"),
        None => println!("{text}."),
    }
    if !threads.is_empty() {
        println!("Threads for it: {threads} …");
    }
    if let (false, Some(lane)) = (loose.is_empty(), lane) {
        println!("Chats without a lane that may belong here (ask the user, then `ghostex lanes add \"{}\" <ref>...`):", lane.name);
        for (id, title) in loose {
            println!("  {id}  {title}");
        }
    }
}

/// The lane this chat opened and its Space, which may not be among the saved lanes here yet.
fn own_new_lane() -> CliResult<Option<(String, FlowSpaceRef)>> {
    let local = resolve_local_gxserver_target()?;
    let answer = request_gxserver_rpc(&local, "/api/readFlowLanes", &json!({}), &Flags::default())?;
    Ok(answer.get("newLane").and_then(|lane| {
        let space = serde_json::from_value(lane.get("space")?.clone()).ok()?;
        Some((lane.get("id")?.as_str()?.to_string(), space))
    }))
}

/// The folder `wanted` names, when it is no project's name.
fn folder_named(wanted: &str) -> Option<PathBuf> {
    let is_path = wanted.starts_with(['~', '.']) || wanted.contains(['/', '\\']);
    if !is_path {
        return None;
    }
    let folder = crate::resume_lookup::expand_home(wanted);
    let folder = std::path::absolute(&folder).unwrap_or(folder);
    folder.is_dir().then_some(folder)
}

/// The project at a folder of this computer, added when Ghostex doesn't have it yet.
fn add_project(folder: PathBuf) -> CliResult<String> {
    let local = resolve_local_gxserver_target()?;
    let params = json!({ "path": folder.to_string_lossy() });
    let answer = request_gxserver_rpc(&local, "/api/addProjectPath", &params, &Flags::default())?;
    let id = answer.pointer("/project/projectId").and_then(Value::as_str);
    id.map(str::to_string)
        .ok_or_else(|| CliError::Other(format!("{} could not be added.", folder.display())))
}
