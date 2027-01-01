//! What `ghostex lanes` and `ghostex lanes history` print.

use std::collections::HashMap;

use chrono::{Local, TimeZone};
use ghostex_gx_core::flow_lanes::{
    FlowChat, FlowDocument, FlowEditRecord, FlowEditor, FlowLane, FlowList, FlowSpaceRef,
};
use ghostex_gx_core::unified_sidebar::UnifiedStatus;
use serde_json::{json, Value};

use crate::ghostex_cli::args::ParsedArgs;
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{caller_session_from_env, CliResult};

use super::load::{load, read_document};

/// Chats a lane lists before `--all`.
const CHATS_SHOWN: usize = 8;

pub(super) fn list(parsed: &ParsedArgs, only: Option<&str>) -> CliResult<()> {
    let loaded = load()?;
    let json = parsed.flags.truthy("json");
    let printed = Printed {
        all: parsed.flags.truthy("all") || only.is_some(),
        put_by: loaded.document.chats_put_by(),
    };
    let with_hidden = parsed.flags.truthy("hidden");
    if let Some(wanted) = only {
        let lane = loaded.lane(wanted)?;
        match json {
            true => print_json(&json!({ "ok": true, "lane": printed.lane_json(lane) })),
            false => printed.lane(lane),
        }
        return Ok(());
    }
    let space = match parsed.flags.string_value("space") {
        Some(space) => Some(loaded.space(space)?),
        None => None,
    };
    let spaces = || {
        let wanted = |known: &&ghostex_gx_core::flow_lanes::FlowSpace| {
            space
                .as_ref()
                .is_none_or(|space| known.space.id == space.id)
        };
        loaded.list.spaces.iter().filter(wanted)
    };
    let at_home = space.as_ref().is_none_or(FlowSpaceRef::is_home);
    if json {
        let spaces: Vec<Value> = spaces()
            .map(|space| {
                json!({
                    "id": space.space.id,
                    "name": space.space.name,
                    "lanes": space.lanes.iter().map(|lane| printed.lane_json(lane)).collect::<Vec<_>>(),
                })
            })
            .collect();
        print_json(&json!({
            "ok": true,
            "computers": loaded.computers,
            "missingComputers": loaded.missing,
            "spaces": spaces,
            "ghostexAi": printed.chats_json(&loaded.list.ghostex_ai),
            "ungrouped": {
                "recent": printed.chats_json(&loaded.list.recent),
                "more": printed.chats_json(&loaded.list.more),
            },
        }));
        return Ok(());
    }
    if at_home {
        printed.home(&loaded.list);
    }
    for space in spaces() {
        let name = match space.space.id.is_empty() {
            true => "No Space",
            false => &space.space.name,
        };
        println!("# {name}");
        let (hidden, listed): (Vec<_>, Vec<_>) = space
            .lanes
            .iter()
            .partition(|lane| lane.hidden && !with_hidden);
        if listed.is_empty() {
            println!("(no lanes)");
        }
        for lane in listed {
            printed.lane(lane);
        }
        if !hidden.is_empty() {
            let names: Vec<&str> = hidden.iter().map(|lane| lane.name.as_str()).collect();
            println!("Hidden: {} (--hidden lists them)", names.join(", "));
        }
        println!();
    }
    for computer in &loaded.missing {
        println!("Not listed: the chats of {computer}.");
    }
    Ok(())
}

/// The lanes and chats with what the lists of changes say of them.
struct Printed {
    /// Every chat of a lane instead of the first few.
    all: bool,
    put_by: HashMap<String, FlowEditRecord>,
}

impl Printed {
    fn home(&self, list: &FlowList) {
        println!("# {}", FlowSpaceRef::home().name);
        for (title, chats) in [
            ("Ghostex AI", &list.ghostex_ai),
            ("No project, recent", &list.recent),
            ("No project, more chats", &list.more),
        ] {
            println!("{title} ({})", chats.len());
            self.chats(chats, 1);
            println!();
        }
    }

    fn lane(&self, lane: &FlowLane) {
        let mut facts = Vec::new();
        let called_as_its_project =
            matches!(&lane.projects[..], [project] if project.label == lane.name);
        if !called_as_its_project {
            let projects: Vec<&str> = lane
                .projects
                .iter()
                .map(|project| project.label.as_str())
                .collect();
            facts.push(match projects.is_empty() {
                true => "no projects here".to_string(),
                false => projects.join(", "),
            });
        }
        if let Some(status) = lane.counts.status() {
            facts.push(status_word(Some(status)).to_string());
        }
        if lane.hidden {
            facts.push("hidden".to_string());
        }
        let facts = match facts.is_empty() {
            true => String::new(),
            false => format!("  ({})", facts.join("; ")),
        };
        println!("{}{facts}  {}", lane.name, lane.id);
        if let Some(coordinator) = &lane.coordinator {
            self.chat(coordinator, "Coordinator: ", 1);
            self.chats(&coordinator.threads, 2);
        }
        self.chats(&lane.chats, 1);
    }

    fn chats(&self, chats: &[FlowChat], depth: usize) {
        let hidden = match self.all {
            true => 0,
            false => chats.len().saturating_sub(CHATS_SHOWN),
        };
        let shown = chats.len() - hidden;
        for chat in &chats[..shown] {
            self.chat(chat, "", depth);
            self.chats(&chat.threads, depth + 1);
        }
        if hidden > 0 {
            println!("{}and {hidden} more (--all)", "  ".repeat(depth));
        }
    }

    fn chat(&self, chat: &FlowChat, prefix: &str, depth: usize) {
        let mut facts = Vec::new();
        if chat.status.is_some() {
            facts.push(status_word(chat.status).to_string());
        }
        if chat.by_hand {
            facts.push(match self.put_by.get(&chat.id) {
                Some(change) => format!("put here by {}", who(&change.by)),
                None => "put here earlier".to_string(),
            });
        }
        let facts = match facts.is_empty() {
            true => String::new(),
            false => format!("  ({})", facts.join("; ")),
        };
        let title = chat.title.split_whitespace().collect::<Vec<_>>().join(" ");
        println!("{}{prefix}{}  {title}{facts}", "  ".repeat(depth), chat.id);
    }

    fn lane_json(&self, lane: &FlowLane) -> Value {
        let projects: Vec<Value> = lane
            .projects
            .iter()
            .map(|project| {
                let copies: Vec<Value> = project
                    .copies
                    .iter()
                    .map(|copy| json!({ "serverId": copy.server_id, "projectId": copy.project_id }))
                    .collect();
                json!({ "id": project.key, "name": project.label, "copies": copies })
            })
            .collect();
        json!({
            "id": lane.id,
            "name": lane.name,
            "named": lane.named,
            "made": lane.made,
            "hidden": lane.hidden,
            "status": status_id(lane.counts.status()),
            "lastUsedMs": lane.last_used_ms,
            "projects": projects,
            "coordinator": lane.coordinator.as_ref().map(|chat| self.chat_json(chat)),
            "coordinatorPicked": lane.coordinator_picked,
            "chats": self.chats_json(&lane.chats),
        })
    }

    fn chats_json(&self, chats: &[FlowChat]) -> Vec<Value> {
        chats.iter().map(|chat| self.chat_json(chat)).collect()
    }

    fn chat_json(&self, chat: &FlowChat) -> Value {
        let put = chat.by_hand.then(|| match self.put_by.get(&chat.id) {
            Some(change) => json!({
                "by": who_id(&change.by),
                "chat": change.by.chat,
                "chatTitle": change.by.title,
                "change": change.id,
                "atMs": change.at_ms,
            }),
            None => json!({ "by": "unknown" }),
        });
        json!({
            "ref": chat.id,
            "title": chat.title,
            "status": status_id(chat.status),
            "isCoordinator": chat.is_coordinator,
            "putHere": put,
            "parkedOrSnoozed": chat.resting,
            "lastUsedMs": chat.last_used_ms,
            "threads": self.chats_json(&chat.threads),
        })
    }
}

/// Who made a change, for the one who reads it: to an agent, "you" would be itself.
fn who(by: &FlowEditor) -> String {
    match (&by.title, &by.chat) {
        (_, None) if by.flow => "Flow".to_string(),
        (_, Some(_)) if by.flow => "Flow, asked in its chat".to_string(),
        (Some(title), _) => format!("agent \"{title}\""),
        (None, Some(chat)) => format!("agent {chat}"),
        (None, None) if caller_session_from_env().is_some() => "the user".to_string(),
        (None, None) => "you".to_string(),
    }
}

fn who_id(by: &FlowEditor) -> &'static str {
    match (by.flow, by.is_agent()) {
        (true, _) => "flow",
        (false, true) => "agent",
        (false, false) => "user",
    }
}

/// The word for what a chat's row shows.
fn status_word(status: Option<UnifiedStatus>) -> &'static str {
    match status {
        Some(UnifiedStatus::Approval) => "needs approval",
        Some(UnifiedStatus::Question) => "has a question",
        Some(UnifiedStatus::Failed) => "failed",
        Some(UnifiedStatus::Working) => "working",
        Some(UnifiedStatus::Waiting) => "waiting on its background work",
        Some(UnifiedStatus::Done) => "done",
        None => "idle",
    }
}

fn status_id(status: Option<UnifiedStatus>) -> &'static str {
    match status {
        Some(UnifiedStatus::Approval) => "approval",
        Some(UnifiedStatus::Question) => "question",
        Some(UnifiedStatus::Failed) => "failed",
        Some(UnifiedStatus::Working) => "working",
        Some(UnifiedStatus::Waiting) => "waiting",
        Some(UnifiedStatus::Done) => "done",
        None => "idle",
    }
}

pub(super) fn history(parsed: &ParsedArgs) -> CliResult<()> {
    let document: FlowDocument = read_document()?;
    let changes = document.history();
    if parsed.flags.truthy("json") {
        let changes: Vec<Value> = changes
            .iter()
            .map(|(change, undone)| {
                json!({
                    "id": change.id,
                    "text": change.text,
                    "atMs": change.at_ms,
                    "by": who_id(&change.by),
                    "chat": change.by.chat,
                    "chatTitle": change.by.title,
                    "computer": change.by.computer,
                    "undoes": change.undoes,
                    "undone": undone,
                })
            })
            .collect();
        print_json(&json!({ "ok": true, "changes": changes }));
        return Ok(());
    }
    if changes.is_empty() {
        println!("Nothing was changed yet.");
    }
    for (change, undone) in &changes {
        let when = Local
            .timestamp_millis_opt(change.at_ms as i64)
            .single()
            .map(|at| crate::clock_text::moment(&at, "%Y-%m-%d {time}"))
            .unwrap_or_default();
        let undone = match undone {
            true => " (undone)",
            false => "",
        };
        println!(
            "{}  {when}  {}, on {}: {}{undone}",
            change.id,
            who(&change.by),
            change.by.computer,
            change.text
        );
    }
    Ok(())
}
