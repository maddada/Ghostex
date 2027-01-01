//! Finding the lane, project, chat or Space a command names.

use ghostex_gx_core::flow_lanes::{FlowLane, FlowSpaceRef};

use crate::ghostex_cli::rpc::{CliError, CliResult};

use super::load::Loaded;

/// What `lanes add` and `lanes remove` take.
pub(super) enum Item {
    Project(String),
    Chat(String),
}

impl Loaded {
    pub(super) fn lane(&self, wanted: &str) -> CliResult<&FlowLane> {
        let lanes: Vec<&FlowLane> = self.list.lanes().collect();
        let (found, _) = pick(&lanes, wanted, |lane| {
            vec![lane.id.as_str(), lane.name.as_str()]
        });
        if found.is_empty() {
            let (projects, _) = self.projects_named(wanted);
            let holding = projects.first().and_then(|(key, _)| {
                lanes
                    .iter()
                    .find(|lane| lane.projects.iter().any(|project| project.key == *key))
            });
            if let Some(lane) = holding {
                return Err(CliError::Other(format!(
                    "There is no lane called \"{wanted}\": that project is in the lane \"{}\".",
                    lane.name
                )));
            }
        }
        one(found, "lane", wanted, |lane| {
            format!("{} ({})", lane.name, lane.id)
        })
        .copied()
    }

    /// A project or a chat named `wanted`; one called exactly that comes before one whose name only
    /// starts with it.
    pub(super) fn item(&self, wanted: &str) -> CliResult<Item> {
        let (projects, exact_project) = self.projects_named(wanted);
        let (chats, exact_chat) = self.chats_named(wanted);
        let is_project = match (projects.is_empty(), chats.is_empty()) {
            (false, false) if exact_project == exact_chat => {
                return Err(CliError::Other(format!(
                    "\"{wanted}\" is a project and a chat. Name the project {} or the chat {}.",
                    projects[0].0, chats[0].0
                )));
            }
            (false, false) => exact_project,
            (no_project, _) => !no_project,
        };
        match is_project {
            true => self.project(wanted).map(Item::Project),
            false => self.chat(wanted).map(Item::Chat),
        }
    }

    pub(super) fn project(&self, wanted: &str) -> CliResult<String> {
        one(self.projects_named(wanted).0, "project", wanted, named).map(|(key, _)| key.clone())
    }

    pub(super) fn chat(&self, wanted: &str) -> CliResult<String> {
        // A chat the list does not hold (hidden, or its computer is away) can be named by its ref.
        let is_ref = crate::ghostex_cli::rpc::is_gxserver_global_session_ref(wanted);
        let (found, _) = self.chats_named(wanted);
        if found.is_empty() && is_ref {
            return Ok(wanted.to_string());
        }
        one(found, "project or chat", wanted, named).map(|(id, _)| id.clone())
    }

    /// A Space by its name or id; `none` for no Space.
    pub(super) fn space(&self, wanted: &str) -> CliResult<FlowSpaceRef> {
        if wanted.eq_ignore_ascii_case("none") {
            return Ok(FlowSpaceRef::default());
        }
        let home = FlowSpaceRef::home();
        if [&home.id, &home.name]
            .iter()
            .any(|name| wanted.eq_ignore_ascii_case(name))
        {
            return Ok(home);
        }
        let spaces: Vec<&FlowSpaceRef> = self
            .list
            .spaces
            .iter()
            .map(|space| &space.space)
            .filter(|space| !space.id.is_empty())
            .collect();
        let (found, _) = pick(&spaces, wanted, |space| {
            vec![space.id.as_str(), space.name.as_str()]
        });
        one(found, "Space", wanted, |space| space.name.clone()).map(|space| (*space).clone())
    }

    /// Projects as their key and their name, and whether that is exactly what they are called.
    fn projects_named(&self, wanted: &str) -> (Vec<(String, String)>, bool) {
        let all: Vec<_> = self.list.lanes().flat_map(|lane| &lane.projects).collect();
        let (found, exact) = pick(&all, wanted, |project| {
            let ids = project.copies.iter().map(|copy| copy.project_id.as_str());
            [project.key.as_str(), project.label.as_str()]
                .into_iter()
                .chain(ids)
                .collect()
        });
        let named = found
            .into_iter()
            .map(|project| (project.key.clone(), project.label.clone()));
        (named.collect(), exact)
    }

    /// Chats as their ref and their title, and whether that is exactly what they are called.
    fn chats_named(&self, wanted: &str) -> (Vec<(String, String)>, bool) {
        let all = self.list.chats();
        let (found, exact) = pick(&all, wanted, |(_, chat)| {
            let session = chat.id.rsplit(':').next().unwrap_or_default();
            vec![chat.id.as_str(), session, chat.title.as_str()]
        });
        let named = found
            .into_iter()
            .map(|(_, chat)| (chat.id.clone(), chat.title.clone()));
        (named.collect(), exact)
    }
}

fn named((id, name): &(String, String)) -> String {
    format!("{name} ({id})")
}

/// Everything called exactly `wanted` (then `true`), else everything whose name starts with it.
pub(super) fn pick<'a, T>(
    all: &'a [T],
    wanted: &str,
    names: impl Fn(&'a T) -> Vec<&'a str>,
) -> (Vec<&'a T>, bool) {
    let wanted = wanted.trim().to_lowercase();
    if wanted.is_empty() {
        return (Vec::new(), false);
    }
    let matching = |matches: fn(&str, &str) -> bool| -> Vec<&'a T> {
        all.iter()
            .filter(|item| {
                names(item)
                    .iter()
                    .any(|name| matches(&name.trim().to_lowercase(), &wanted))
            })
            .collect()
    };
    let exact = matching(|name, wanted| name == wanted);
    match exact.is_empty() {
        true => (matching(|name, wanted| name.starts_with(wanted)), false),
        false => (exact, true),
    }
}

pub(super) fn one<T>(
    found: Vec<T>,
    kind: &str,
    wanted: &str,
    describe: impl Fn(&T) -> String,
) -> CliResult<T> {
    if found.len() > 1 {
        let several: Vec<String> = found.iter().take(8).map(describe).collect();
        return Err(CliError::Other(format!(
            "\"{wanted}\" is the name of more than one {kind}: {}. Use the id.",
            several.join(", ")
        )));
    }
    found.into_iter().next().ok_or_else(|| {
        CliError::Other(format!(
            "There is no {kind} called \"{wanted}\". `ghostex lanes` lists them."
        ))
    })
}
