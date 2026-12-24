//! The verbs that change the lanes. Each sends one request, so it is listed and undone as one
//! change, and prints gxserver's sentence for it.

use ghostex_gx_core::flow_lanes::{is_project_lane_id, FlowEdit, FlowSpaceRef};
use serde_json::{json, Value};

use crate::ghostex_cli::args::{multi_value_flag, Flags, ParsedArgs};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{
    request_gxserver_rpc, resolve_local_gxserver_target, CliError, CliResult,
};

use super::load::{load, Loaded};
use super::pick::Item;

pub(super) fn new_lane(args: &[String], parsed: &ParsedArgs) -> CliResult<()> {
    let loaded = load()?;
    let token = uuid::Uuid::new_v4().simple().to_string();
    let lane = ghostex_gx_core::flow_lanes::made_lane_id(&token);
    let space: Option<FlowSpaceRef> = match parsed.flags.string_value("space") {
        Some(space) => Some(loaded.space(space)?),
        None => None,
    };
    let mut edits = vec![FlowEdit::New {
        lane: Some(lane.clone()),
        name: parsed.rest.first().cloned(),
        space,
    }];
    let projects = multi_value_flag(args, &["project"]);
    if !projects.is_empty() {
        edits.push(FlowEdit::PutProjects {
            lane: lane.clone(),
            projects: projects
                .iter()
                .map(|project| loaded.project(project))
                .collect::<CliResult<_>>()?,
        });
    }
    let chats = multi_value_flag(args, &["chat"]);
    if !chats.is_empty() {
        let chats: Vec<String> = chats
            .iter()
            .map(|chat| loaded.chat(chat))
            .collect::<CliResult<_>>()?;
        edits.push(loaded.list.put_chats(&chats, Some(&lane)));
    }
    send(&loaded, edits, &parsed.flags)
}

pub(super) fn rename(parsed: &ParsedArgs) -> CliResult<()> {
    let own = parsed.flags.truthy("own-name");
    // `rename Shop --own-name` or `rename --own-name Shop`.
    let swallowed = parsed.flags.string_value("own-name").map(str::to_string);
    let wanted = match swallowed {
        Some(lane) => lane,
        None => argument(parsed, 0, "a lane")?.to_string(),
    };
    let name = match own {
        true => None,
        false => Some(argument(parsed, 1, "the new name")?.to_string()),
    };
    let loaded = load()?;
    let lane = loaded.lane(&wanted)?.id.clone();
    send(
        &loaded,
        vec![FlowEdit::Rename { lane, name }],
        &parsed.flags,
    )
}

pub(super) fn delete(parsed: &ParsedArgs) -> CliResult<()> {
    let wanted = argument(parsed, 0, "a lane")?;
    let loaded = load()?;
    let lane = loaded.lane(wanted)?.id.clone();
    send(&loaded, vec![FlowEdit::Delete { lane }], &parsed.flags)
}

pub(super) fn hide(parsed: &ParsedArgs, hide: bool) -> CliResult<()> {
    argument(parsed, 0, "a lane")?;
    let loaded = load()?;
    let edits = parsed
        .rest
        .iter()
        .map(|lane| {
            let lane = loaded.lane(lane)?.id.clone();
            Ok(match hide {
                true => FlowEdit::Hide { lane },
                false => FlowEdit::Unhide { lane },
            })
        })
        .collect::<CliResult<_>>()?;
    send(&loaded, edits, &parsed.flags)
}

pub(super) fn split(parsed: &ParsedArgs) -> CliResult<()> {
    let wanted = argument(parsed, 0, "a lane")?;
    let loaded = load()?;
    let lane = loaded.lane(wanted)?.id.clone();
    send(&loaded, vec![FlowEdit::Split { lane }], &parsed.flags)
}

pub(super) fn merge(parsed: &ParsedArgs) -> CliResult<()> {
    argument(parsed, 0, "a lane")?;
    let into = parsed
        .flags
        .string_value("into")
        .ok_or_else(|| needs("--into <lane>, the lane that stays"))?;
    let loaded = load()?;
    let into = loaded.lane(into)?.id.clone();
    let edits = parsed
        .rest
        .iter()
        .map(|lane| {
            Ok(FlowEdit::Merge {
                lane: loaded.lane(lane)?.id.clone(),
                into: into.clone(),
            })
        })
        .collect::<CliResult<_>>()?;
    send(&loaded, edits, &parsed.flags)
}

pub(super) fn move_lane(parsed: &ParsedArgs) -> CliResult<()> {
    let wanted = argument(parsed, 0, "a lane")?;
    let flags = &parsed.flags;
    let loaded = load()?;
    let lane = loaded.lane(wanted)?.id.clone();
    if let Some(space) = flags.string_value("space") {
        let space = loaded.space(space)?;
        return send(&loaded, vec![FlowEdit::Space { lane, space }], flags);
    }
    let space_of = |lane: &str| {
        let holds = |space: &&ghostex_gx_core::flow_lanes::FlowSpace| {
            space.lanes.iter().any(|known| known.id == lane)
        };
        loaded.list.spaces.iter().find(holds)
    };
    let own_space = space_of(&lane);
    let mut others = own_space
        .into_iter()
        .flat_map(|space| &space.lanes)
        .filter(|known| known.id != lane);
    let (target, below) = if let Some(target) = flags.string_value("above") {
        (Some(loaded.lane(target)?), false)
    } else if let Some(target) = flags.string_value("below") {
        (Some(loaded.lane(target)?), true)
    } else if flags.truthy("top") {
        (others.next(), false)
    } else if flags.truthy("bottom") {
        (others.last(), true)
    } else {
        return Err(needs(
            "--above <lane>, --below <lane>, --top, --bottom or --space <name>",
        ));
    };
    let target = target.ok_or_else(|| {
        CliError::Other("It is the only lane of its Space, so it has no other place.".to_string())
    })?;
    let place = loaded
        .list
        .place_lane(&lane, &target.id, below)
        .ok_or_else(|| CliError::Other("A lane can't go above or below itself.".to_string()))?;
    let mut edits = Vec::new();
    if let Some(space) = space_of(&target.id).filter(|space| Some(*space) != own_space) {
        edits.push(FlowEdit::Space {
            lane,
            space: space.space.clone(),
        });
    }
    edits.push(place);
    send(&loaded, edits, flags)
}

pub(super) fn add(parsed: &ParsedArgs) -> CliResult<()> {
    let wanted = argument(parsed, 0, "a lane")?;
    argument(parsed, 1, "a project or a chat")?;
    let loaded = load()?;
    let found = loaded.lane(wanted).map(|lane| lane.id.clone());
    let (projects, chats) = items(&loaded, &parsed.rest[1..])?;
    // A project in a Group is in the Group's lane, but Ghostex Classic and the phone list a chat with
    // the very project it was put with, so for chats the project's own lane id is kept as it is.
    let is_project = is_project_lane_id(wanted) && projects.is_empty();
    let lane = found.or_else(|error| match is_project {
        true => Ok(wanted.to_string()),
        false => Err(error),
    })?;
    let mut edits = Vec::new();
    if !projects.is_empty() {
        edits.push(FlowEdit::PutProjects {
            lane: lane.clone(),
            projects,
        });
    }
    if !chats.is_empty() {
        edits.push(loaded.list.put_chats(&chats, Some(&lane)));
    }
    send(&loaded, edits, &parsed.flags)
}

/// Gives a chat a lane of its own, or moves the one it has.
pub(super) fn own(parsed: &ParsedArgs) -> CliResult<()> {
    let wanted = argument(parsed, 0, "a chat")?;
    let flags = &parsed.flags;
    let loaded = load()?;
    let chat = loaded.chat(wanted)?;
    let target = match (flags.string_value("above"), flags.string_value("below")) {
        (Some(lane), _) => Some((loaded.lane(lane)?.id.as_str(), false)),
        (_, Some(lane)) => Some((loaded.lane(lane)?.id.as_str(), true)),
        _ => None,
    };
    let to_space = flags.string_value("space");
    let to_space = to_space.map(|space| loaded.space(space)).transpose()?;
    let token = uuid::Uuid::new_v4().simple().to_string();
    let lane = ghostex_gx_core::flow_lanes::made_lane_id(&token);
    // The chat of a computer that is away is known by its full ref alone, as the app takes it from
    // the list it still shows; without `--above` or `--below` nothing else is needed.
    let is_away = chat
        .split_once(':')
        .is_some_and(|(server, _)| loaded.away.iter().any(|away| away == server));
    let unseen = (is_away && target.is_none()).then(|| {
        vec![FlowEdit::Own {
            chat: chat.clone(),
            lane: Some(lane.clone()),
            space: None,
        }]
    });
    let edits = loaded.list.own_lane(&chat, lane, target);
    let edits = edits.or(unseen).ok_or_else(|| {
        CliError::Other(
            "That chat is not in the lanes right now, so it can't get one of its own.".to_string(),
        )
    })?;
    let edits = edits.into_iter().map(|edit| match edit {
        FlowEdit::Own { chat, lane, space } => FlowEdit::Own {
            chat,
            lane,
            space: to_space.clone().or(space),
        },
        edit => edit,
    });
    send(&loaded, edits.collect(), flags)
}

pub(super) fn remove(parsed: &ParsedArgs) -> CliResult<()> {
    let swallowed = parsed.flags.string_value("to-project").map(str::to_string);
    let wanted: Vec<String> = swallowed.into_iter().chain(parsed.rest.clone()).collect();
    if wanted.is_empty() {
        return Err(needs("a project or a chat"));
    }
    let loaded = load()?;
    let (projects, chats) = items(&loaded, &wanted)?;
    let mut edits = Vec::new();
    if !projects.is_empty() {
        edits.push(FlowEdit::TakeProjects { projects });
    }
    if !chats.is_empty() {
        edits.push(match parsed.flags.contains("to-project") {
            true => FlowEdit::FollowProject { chats },
            false => loaded.list.put_chats(&chats, None),
        });
    }
    send(&loaded, edits, &parsed.flags)
}

pub(super) fn coordinator(parsed: &ParsedArgs) -> CliResult<()> {
    let swallowed = parsed.flags.string_value("auto").map(str::to_string);
    let wanted = match &swallowed {
        Some(lane) => lane,
        None => argument(parsed, 0, "a lane")?,
    };
    let auto = parsed.flags.contains("auto");
    if !auto {
        argument(parsed, 1, "the chat that leads it, or --auto")?;
    }
    let loaded = load()?;
    let lane = loaded.lane(wanted)?.id.clone();
    let chat = match auto {
        true => None,
        false => Some(loaded.chat(&parsed.rest[1])?),
    };
    send(
        &loaded,
        vec![FlowEdit::Coordinator { lane, chat }],
        &parsed.flags,
    )
}

pub(super) fn undo(parsed: &ParsedArgs) -> CliResult<()> {
    let undo = parsed
        .rest
        .first()
        .map_or(json!(true), |change| json!(change));
    request(json!({ "undo": undo }), &parsed.flags)
}

/// The `index`th word after the verb, or a refusal naming what is missing.
pub(super) fn argument<'a>(parsed: &'a ParsedArgs, index: usize, what: &str) -> CliResult<&'a str> {
    parsed
        .rest
        .get(index)
        .map(String::as_str)
        .ok_or_else(|| needs(what))
}

pub(super) fn needs(what: &str) -> CliError {
    CliError::Other(format!("Name {what}. Run `ghostex lanes --help`."))
}

fn items(loaded: &Loaded, wanted: &[String]) -> CliResult<(Vec<String>, Vec<String>)> {
    let (mut projects, mut chats) = (Vec::new(), Vec::new());
    for wanted in wanted {
        match loaded.item(wanted)? {
            Item::Project(key) => projects.push(key),
            Item::Chat(id) => chats.push(id),
        }
    }
    Ok((projects, chats))
}

pub(super) fn send(loaded: &Loaded, edits: Vec<FlowEdit>, flags: &Flags) -> CliResult<()> {
    let names = loaded.list.names(&edits);
    request(json!({ "edits": edits, "names": names }), flags)
}

pub(super) fn request(params: Value, flags: &Flags) -> CliResult<()> {
    let local = resolve_local_gxserver_target()?;
    let answer = request_gxserver_rpc(&local, "/api/updateFlowLanes", &params, flags)?;
    let text = answer.get("text").and_then(Value::as_str).unwrap_or("Done");
    let change = answer.get("edit").and_then(Value::as_str);
    let undo = change.map(|change| format!("ghostex lanes undo {change}"));
    if flags.truthy("json") {
        print_json(&json!({ "ok": true, "text": text, "change": change, "undo": undo }));
        return Ok(());
    }
    match undo {
        Some(undo) => println!("{text}. Undo: {undo}"),
        None => println!("{text}."),
    }
    Ok(())
}
