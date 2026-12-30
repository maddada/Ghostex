//! Which Space a chat of this computer is in and what that Space holds for it: the accounts it may
//! use, the apps it gets, whose browser sign-ins its pages open with. Everything that starts a
//! chat, moves it to another account or lists its tools asks here first.
//!
//! The answer is nothing (so nothing changes) while Flow or Spaces is off, while no Space has a
//! choice, and for a chat outside every Space.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ghostex_gx_core::flow_lanes::{
    flow_chat_ref, flow_project_keys, FlowChatLine, FlowCopies, FlowDocument, FlowHolds,
    FlowKeptSpace, FlowPlaces, FlowProjectIdentity, FlowSpaceRef,
};
use ghostex_gx_core::settings_sync::is_gbot_key;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;

use super::kept_spaces::{kept_projects, KEPT_KEY};

/// The lane a new chat was made in (its `runtimeSettings`), until its place is saved: the window
/// that made it saves it with the chat's first message.
pub(crate) const MADE_IN_KEY: &str = "flowLane";

/// The chat a create rebuilds the launch of (a create's param, its session id): its place counts,
/// not the one a new chat in its project would get.
pub(crate) const REBUILDS_PARAM: &str = "rebuildsSession";

/// How long one reading answers. A change of the lanes made here is read at once ([`forget`]).
const FRESH_FOR: Duration = Duration::from_secs(2);

/// How far up a chat's coordinators are followed.
const MAX_DEPTH: usize = 64;

/// The Space of a chat and what it holds.
#[derive(Clone, Debug)]
pub(crate) struct ChatSpace {
    pub(crate) space: FlowSpaceRef,
    pub(crate) holds: FlowHolds,
}

/// What a chat's Space is worked out from, as this computer has it now.
pub(super) struct Here {
    server_id: String,
    /// Everything saved, for what the Spaces hold.
    document: FlowDocument,
    /// Where the chats are, as the windows have it (`FlowDocument::for_strips`).
    strips: FlowDocument,
    places: FlowPlaces,
    /// Each project's key in the lanes; a project whose chats are outside every lane has none.
    keys: HashMap<String, String>,
    /// The projects whose chats are at Home, by id: Ghostex AI's and No project's.
    at_home: HashSet<String>,
    /// The GBots' projects, by id.
    bots: HashSet<String>,
    /// The projects whose pages kept the sign-ins of another Space, by id.
    kept: HashMap<String, FlowKeptSpace>,
}

struct Reading {
    of: Option<PathBuf>,
    at: Instant,
    here: Option<Arc<Here>>,
}

static LAST: Mutex<Option<Reading>> = Mutex::new(None);

/// The Space of a chat that exists.
pub(crate) fn space_of_session(db: &Connection, session: &Value) -> Option<ChatSpace> {
    here(db)?.space_of(db, session, None)
}

/// The Space of a chat about to be made in `project`: `runtime` is its settings so far, `params`
/// its create, which names the coordinator that makes it if one does.
pub(crate) fn space_of_new_session(
    db: &Connection,
    project: &Value,
    runtime: &Map<String, Value>,
    params: &Map<String, Value>,
) -> Option<ChatSpace> {
    let text = |key: &str| params.get(key).and_then(Value::as_str);
    let session = json!({
        "projectId": project["projectId"],
        "sessionId": text(REBUILDS_PARAM),
        "runtimeSettings": runtime,
    });
    let made_by = text(crate::coordinators::COORDINATOR_THREAD_OF_PARAM)
        .or_else(|| text(crate::coordinators::REMOTE_COORDINATOR_THREAD_OF_PARAM));
    here(db)?.space_of(db, &session, made_by)
}

/// Whose browser sign-ins the pages of this computer's projects open with, by project, for the ones
/// whose Space has a choice (`FlowBrowser`): `{"own": <id>}` or `{"profile": …}`.
pub(super) fn browser_sign_ins(db: &Connection) -> Map<String, Value> {
    let Some(here) = here(db) else {
        return Map::new();
    };
    let sign_ins = here.projects().filter_map(|project| {
        let holds = here.space_of_project(project)?.holds;
        Some((
            project.clone(),
            super::holds::sign_ins_value(&holds.browser)?,
        ))
    });
    sign_ins.collect()
}

/// The Spaces of this computer, in their order.
pub(super) fn local_spaces(db: &Connection) -> Result<Vec<FlowSpaceRef>, DomainStateError> {
    Ok(spaces_in(&crate::sidebar_spaces::read_sidebar_spaces(db)?))
}

/// The next question reads the lanes again.
pub(super) fn forget() {
    if let Ok(mut last) = LAST.lock() {
        *last = None;
    }
}

/// A place saved for a chat, or taken from it, says where it is from now on.
pub(crate) fn forget_made_in<'a>(
    repository: &DomainRepository<'_>,
    server_id: &str,
    changed: impl IntoIterator<Item = &'a str>,
) -> Result<(), DomainStateError> {
    for key in changed {
        if let Some(chat) = key.strip_prefix("chat/") {
            note_made_in(repository, server_id, chat, None)?;
        }
    }
    Ok(())
}

/// Notes the lane `chat` of this computer was made in, or taken to before its place is saved.
pub(super) fn note_made_in(
    repository: &DomainRepository<'_>,
    server_id: &str,
    chat: &str,
    lane: Option<&str>,
) -> Result<(), DomainStateError> {
    let here = chat
        .strip_prefix(server_id)
        .and_then(|chat| chat.strip_prefix(':')?.split_once(':'));
    let Some((project, session)) = here else {
        return Ok(());
    };
    let Some(row) = repository.get_session(project, session)? else {
        return Ok(());
    };
    let runtime = row["runtimeSettings"].as_object().cloned();
    let mut runtime = runtime.unwrap_or_default();
    if runtime.get(MADE_IN_KEY).and_then(Value::as_str) == lane {
        return Ok(());
    }
    match lane {
        Some(lane) => runtime.insert(MADE_IN_KEY.into(), json!(lane)),
        None => runtime.remove(MADE_IN_KEY),
    };
    let mut update = Map::new();
    update.insert("projectId".into(), json!(project));
    update.insert("sessionId".into(), json!(session));
    update.insert("runtimeSettings".into(), Value::Object(runtime));
    repository.update_session(&update)?;
    Ok(())
}

fn here(db: &Connection) -> Option<Arc<Here>> {
    let of = db.path().map(PathBuf::from);
    if let Ok(last) = LAST.lock() {
        if let Some(last) = last.as_ref() {
            if last.of == of && last.at.elapsed() < FRESH_FOR {
                return last.here.clone();
            }
        }
    }
    let paths = crate::paths::get_gxserver_paths(None);
    let here = Here::read(db, &paths, FlowDocument::for_strips).map(Arc::new);
    if let Ok(mut last) = LAST.lock() {
        *last = Some(Reading {
            of,
            at: Instant::now(),
            here: here.clone(),
        });
    }
    here
}

/// How the sidebar lists the copies of one repository, from the settings of this computer.
fn copies_listed(paths: &GxserverPaths) -> FlowCopies {
    let settings = crate::shared_settings_file::read_shared_settings(paths);
    let is_on = |key: &str, default: bool| {
        let value = settings.as_ref().and_then(|settings| settings.get(key));
        value.and_then(Value::as_bool).unwrap_or(default)
    };
    FlowCopies::of(
        is_on("sidebarSeparateByMachine", false),
        is_on("sidebarMergeRepositoryCopies", true),
    )
}

/// `strips` is where the chats are, from what is saved.
fn read_here(
    db: &Connection,
    paths: &GxserverPaths,
    strips: FlowDocument,
    document: FlowDocument,
    copies: FlowCopies,
) -> Option<Here> {
    let server_id = crate::identity::read_gxserver_identity(paths)
        .ok()??
        .server_id;
    let state = crate::sidebar_spaces::read_sidebar_spaces(db).ok()?;
    let collections = crate::sidebar_project_collections::read_sidebar_project_collections(db);
    let collections = collections.ok()?;
    let spaces = spaces_in(&state);
    let group_of = |project: &str| {
        let groups = collections["collections"].as_object().into_iter().flatten();
        let mut groups = groups.filter(|(_, group)| lists(&group["projectIds"], project));
        groups.next().map(|(id, _)| id.as_str())
    };
    let space_of = |project: &str| {
        let grouped = group_of(project);
        let (members, member) = match grouped {
            Some(group) => ("memberCollectionIds", group),
            None => ("memberProjectIds", project),
        };
        let holds = |space: &&FlowSpaceRef| lists(&state["spaces"][&space.id][members], member);
        spaces.iter().find(holds).cloned()
    };
    let Known {
        keys,
        at_home,
        bots,
        mut projects,
    } = DomainRepository::new(db, &server_id)
        .with_project_metadata(|projects| {
            project_places(projects, &server_id, &strips, copies, space_of)
        })
        .ok()?;
    // A project only the other computers have still says which Space its lane is in. A GBot's Space
    // is only where the sidebar lists it.
    let synced = crate::settings_sync::synced_project_spaces(db).into_iter();
    for (key, space) in synced.filter(|(key, _)| !is_gbot_key(key)) {
        if projects.iter().all(|(known, _)| *known != key) {
            if let Some(space) = spaces.iter().find(|known| known.id == space) {
                projects.push((key, space.clone()));
            }
        }
    }
    let mut here = Here {
        server_id,
        document,
        strips,
        places: FlowPlaces {
            spaces,
            projects,
            own: HashMap::new(),
        },
        keys,
        at_home,
        bots,
        kept: HashMap::new(),
    };
    here.places.own = here.own_lanes(db);
    Some(here)
}

/// This computer's projects as the lanes know them.
struct Known {
    /// Each one's key, by its id.
    keys: HashMap<String, String>,
    at_home: HashSet<String>,
    bots: HashSet<String>,
    projects: Vec<(String, FlowSpaceRef)>,
}

fn lists(list: &Value, id: &str) -> bool {
    list.as_array()
        .is_some_and(|list| list.iter().any(|known| known.as_str() == Some(id)))
}

fn spaces_in(state: &Value) -> Vec<FlowSpaceRef> {
    state["order"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|id| {
            Some(FlowSpaceRef {
                id: id.to_string(),
                name: state["spaces"][id]["name"].as_str()?.to_string(),
            })
        })
        .collect()
}

/// Each project's key by its id, and the Space each key is in, as `flow_lanes/machines.rs` in
/// gx-core works them out from what the sidebar gets. A worktree counts as its parent.
fn project_places(
    projects: &[Value],
    server_id: &str,
    document: &FlowDocument,
    copies: FlowCopies,
    space_of: impl Fn(&str) -> Option<FlowSpaceRef>,
) -> Known {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let by_id: HashMap<&str, &Value> = projects
        .iter()
        .filter_map(|project| Some((project["projectId"].as_str()?, project)))
        .collect();
    let identity = |project: &Value| -> Option<FlowProjectIdentity> {
        if is_homeless(project) {
            return None;
        }
        let worktree = &project["worktree"];
        let parent = worktree["parentProjectId"].as_str().unwrap_or_default();
        let (id, path, title) = match by_id.get(parent) {
            _ if parent.is_empty() => (&project["projectId"], &project["path"], &project["name"]),
            Some(parent) => (&parent["projectId"], &parent["path"], &parent["name"]),
            None => (
                &worktree["parentProjectId"],
                &worktree["parentProjectPath"],
                &worktree["parentProjectName"],
            ),
        };
        let path = text(path);
        let git = crate::project_git_remote::cached_project_git_remote(&path);
        let (origin_url, repository_root_path) = git.map_or((None, None), |git| {
            (git.origin_url, git.repository_root_path)
        });
        Some(FlowProjectIdentity {
            server_id: server_id.to_string(),
            project_id: text(id),
            path,
            title: text(title),
            origin_url,
            repository_root_path,
        })
    };
    let mut known: Vec<(&Value, FlowProjectIdentity)> = projects
        .iter()
        .filter_map(|project| Some((project, identity(project)?)))
        .collect();
    known.sort_by_cached_key(|(project, _)| crate::presentation::project_sort_key(project));
    let known_keys =
        flow_project_keys(known.iter().map(|(_, identity)| identity), document, copies);
    let mut keys = HashMap::new();
    let mut places: Vec<(String, FlowSpaceRef)> = Vec::new();
    for (project, identity) in &known {
        let of = (identity.server_id.as_str(), identity.project_id.as_str());
        let Some(key) = known_keys.get(&of).cloned() else {
            continue;
        };
        let is_listed = crate::presentation::should_include_presentation_project(project);
        if is_listed && places.iter().all(|(known, _)| *known != key) {
            places.extend(space_of(&identity.project_id).map(|space| (key.clone(), space)));
        }
        keys.insert(text(&project["projectId"]), key);
    }
    let at_home = projects.iter().filter(|project| is_at_home(project));
    let at_home = at_home.map(|project| text(&project["projectId"])).collect();
    let is_bot = |project: &&Value| crate::gbots::gbots_project_bot_id(project).is_some();
    let bots = projects.iter().filter(is_bot);
    Known {
        keys,
        at_home,
        bots: bots.map(|project| text(&project["projectId"])).collect(),
        projects: places,
    }
}

/// A project whose chats are outside every lane: Main Hub's, No project's and the bots'.
pub(crate) fn is_homeless(project: &Value) -> bool {
    is_at_home(project)
        || crate::bot_projects::bot_profile(project).is_some()
        || crate::gbots::gbots_project_bot_id(project).is_some()
}

/// Whether the chats of a project are at Home, the Space before the user's own.
fn is_at_home(project: &Value) -> bool {
    crate::chief::lists_under_main_hub(project) || crate::no_project::is_no_project_project(project)
}

impl Here {
    /// As this computer has it, with the chats where `strips` puts them by what is saved. `None`
    /// while Flow or Spaces is off and while no Space has a choice.
    pub(super) fn read(
        db: &Connection,
        paths: &GxserverPaths,
        strips: impl FnOnce(&FlowDocument) -> FlowDocument,
    ) -> Option<Self> {
        Self::read_with(db, paths, strips, copies_listed(paths))
    }

    /// As 14.2.0 and older had it: the chats in the lanes made then, which held every copy of a
    /// repository.
    pub(super) fn read_lanes(db: &Connection, paths: &GxserverPaths) -> Option<Self> {
        Self::read_with(db, paths, FlowDocument::clone, FlowCopies::Together)
    }

    fn read_with(
        db: &Connection,
        paths: &GxserverPaths,
        strips: impl FnOnce(&FlowDocument) -> FlowDocument,
        copies: FlowCopies,
    ) -> Option<Self> {
        if !super::flow_on(paths) || !crate::sidebar_spaces::read_sidebar_spaces_enabled(paths) {
            return None;
        }
        let document = super::read_flow_document(db).ok()?;
        if !document.any_space_holds() {
            return None;
        }
        let mut here = read_here(db, paths, strips(&document), document, copies)?;
        here.kept = kept_projects(db);
        Some(here)
    }

    /// Every project whose pages may open with a Space's sign-ins, by id.
    pub(super) fn projects(&self) -> impl Iterator<Item = &String> {
        self.keys.keys().chain(&self.at_home)
    }

    /// The Space the pages of a project are in.
    pub(super) fn space_of_project(&self, project: &str) -> Option<ChatSpace> {
        // Nor do a GBot's pages, whichever lane its project was put in.
        if self.bots.contains(project) {
            return None;
        }
        let line = FlowChatLine {
            project: self.keys.get(project).cloned(),
            at_home: self.at_home.contains(project),
            ..FlowChatLine::default()
        };
        self.with_holds(self.strips.space_of_chat(&line, &self.places), {
            self.kept.get(project)
        })
    }

    fn with_holds(
        &self,
        space: Option<FlowSpaceRef>,
        kept: Option<&FlowKeptSpace>,
    ) -> Option<ChatSpace> {
        let spaces = &self.places.spaces;
        let space = match kept {
            Some(kept) => kept.space(space, spaces),
            None => space,
        }?;
        let holds = self.document.space_holds(&space, spaces);
        Some(ChatSpace { space, holds })
    }

    /// The chats' own lanes that are there, each with the Space of the lane it came from. A chat of
    /// another computer counts as open, and only its own computer knows that Space.
    fn own_lanes(&self, db: &Connection) -> HashMap<String, Option<FlowSpaceRef>> {
        let repository = DomainRepository::new(db, &self.server_id);
        let mut found = HashMap::new();
        for (lane, chat) in self.strips.own_lanes() {
            let here = chat
                .strip_prefix(&self.server_id)
                .and_then(|chat| chat.strip_prefix(':')?.split_once(':'));
            let Some((project, id)) = here else {
                found.insert(lane.to_string(), None);
                continue;
            };
            let session = repository.get_session(project, id).ok().flatten();
            let is_open = crate::presentation::session_attributes::is_active;
            let Some(session) = session.filter(is_open) else {
                continue;
            };
            let (mut line, _) = self.line(db, &session, None);
            // Without its own place it is where it came from.
            line.chats.remove(0);
            let space = self.strips.space_of_chat(&line, &self.places);
            found.insert(lane.to_string(), space);
        }
        found
    }

    pub(super) fn space_of(
        &self,
        db: &Connection,
        session: &Value,
        made_by: Option<&str>,
    ) -> Option<ChatSpace> {
        // A GBot's chat takes no accounts, apps or sign-ins from a Space, wherever someone put it.
        let project = session["projectId"].as_str();
        if project.is_some_and(|project| self.bots.contains(project)) {
            return None;
        }
        let (line, kept) = self.line(db, session, made_by);
        let space = self.strips.space_of_chat(&line, &self.places);
        self.with_holds(space, kept.as_ref())
    }

    /// The chat, then its coordinators as the sidebar nests them, and the last one's project; and
    /// the Space the first of them kept, unless one before it was put somewhere.
    fn line(
        &self,
        db: &Connection,
        session: &Value,
        made_by: Option<&str>,
    ) -> (FlowChatLine, Option<FlowKeptSpace>) {
        let repository = DomainRepository::new(db, &self.server_id);
        let mut line = FlowChatLine::default();
        let (mut kept, mut is_placed) = (None, false);
        let mut at = Some(session.clone());
        let mut above = made_by.map(str::to_string);
        while let Some(session) = at.take().filter(|_| line.chats.len() < MAX_DEPTH) {
            let project = session["projectId"].as_str().unwrap_or_default();
            let id = session["sessionId"].as_str().unwrap_or_default();
            let made_in = session["runtimeSettings"][MADE_IN_KEY].as_str();
            let chat = flow_chat_ref(&self.server_id, project, id);
            if kept.is_none() && !is_placed {
                let note = session["runtimeSettings"].get(KEPT_KEY).cloned();
                kept = note.and_then(|note| serde_json::from_value(note).ok());
                is_placed = made_in.is_some() || self.strips.has_place(&chat);
            }
            line.chats.push((chat, made_in.map(str::to_string)));
            line.project = self.keys.get(project).cloned();
            line.at_home = self.at_home.contains(project);
            let Some(chat) = above
                .take()
                .or_else(|| self.above(db, project, id, &session))
            else {
                break;
            };
            let parts: Vec<&str> = chat.splitn(3, ':').collect();
            match parts.as_slice() {
                [server, project, id] if *server == self.server_id => {
                    at = repository.get_session(project, id).ok().flatten();
                }
                // Its own computer knows its project; what someone did with it by hand is saved.
                _ => line.chats.push((chat, None)),
            }
        }
        (line, kept)
    }

    fn above(&self, db: &Connection, project: &str, id: &str, session: &Value) -> Option<String> {
        let here = |(project, id): (String, String)| flow_chat_ref(&self.server_id, &project, &id);
        let thread = || {
            let thread = crate::coordinators::read_thread(db, project, id).ok()??;
            Some((thread.coordinator_project_id, thread.coordinator_session_id))
        };
        let lead = || {
            let link = crate::agents::lead_links::read_lead_link(db, project, id).ok()??;
            Some(link.lead_key())
        };
        let side = || Some((project.to_string(), crate::side_chats::parent_of(session)?));
        thread()
            .or_else(lead)
            .or_else(side)
            .map(here)
            .or_else(|| crate::coordinators::remote_coordinator_of_session(session))
    }
}
