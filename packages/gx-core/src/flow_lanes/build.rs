//! Works out the list a sidebar draws from what is saved and today's projects and chats.
//!
//! It runs from scratch on every sidebar update, so it does one pass over the projects and one over
//! the chats, with no work per pair.

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::Value;

use super::document::{FlowDocument, FlowSpaceRef};
use super::keys::{
    founder_of, label_of_project_key, CHAT, COORDINATOR, FLOW_UNGROUPED, HIDDEN, MADE, NAME, PLACE,
};
use super::list::{
    FlowChat, FlowCopy, FlowInput, FlowLane, FlowLaneCounts, FlowLaneProject, FlowList, FlowSpace,
};
use super::own_lanes::{place_own_lanes, Beside};
use super::space_of::space_of_lane;

/// How far up a chat's coordinators are followed.
const MAX_DEPTH: usize = 64;

/// Where a chat goes: a lane's index, or `None` for Ungrouped.
type Spot = Option<usize>;

struct LaneBuild {
    id: String,
    /// Its first project's place in the sidebar.
    order: usize,
    projects: Vec<FlowLaneProject>,
    space: Option<FlowSpaceRef>,
    coordinator: Option<FlowChat>,
    chats: Vec<FlowChat>,
    /// It is this chat's own.
    own: Option<String>,
    /// The sidebar lists a project of it.
    listed: bool,
}

/// Works out the list.
pub fn build_flow_list(document: &FlowDocument, input: &FlowInput) -> FlowList {
    let mut lanes: Vec<LaneBuild> = Vec::new();
    let mut lane_at: HashMap<String, usize> = HashMap::new();
    let mut lane_of_key: HashMap<&str, (usize, usize)> = HashMap::new();
    // Each project's lane, by its index.
    let mut project_lanes: Vec<Spot> = Vec::with_capacity(input.projects.len());
    for project in &input.projects {
        let Some(key) = project.key.as_deref() else {
            project_lanes.push(None);
            continue;
        };
        let copy = FlowCopy {
            server_id: project.server_id.clone(),
            project_id: project.project_id.clone(),
        };
        if let Some((lane, at)) = lane_of_key.get(key) {
            let known = &mut lanes[*lane];
            known.listed |= !project.hidden;
            if founder_of(&known.id) == Some(key) {
                known.order = known.order.min(project.order);
            }
            known.projects[*at].copies.push(copy);
            if known.space.is_none() {
                known.space.clone_from(&project.space);
            }
            project_lanes.push(Some(*lane));
            continue;
        }
        let id = document.lane_of_project(key);
        let lane = *lane_at.entry(id).or_insert_with_key(|id| {
            lanes.push(LaneBuild::new(id, project.order));
            lanes.len() - 1
        });
        let build = &mut lanes[lane];
        // The project the lane is named after decides its Space and its place, and stands first, so
        // a lane stays where it is when another is dragged onto it.
        let founder = founder_of(&build.id) == Some(key);
        let at = match founder {
            true => 0,
            false => build.projects.len(),
        };
        if founder {
            build.order = project.order;
        }
        build.listed |= !project.hidden;
        if founder && project.space.is_some() || build.space.is_none() {
            build.space.clone_from(&project.space);
        }
        build.projects.insert(
            at,
            FlowLaneProject {
                key: key.to_string(),
                label: project.label.clone(),
                copies: vec![copy],
            },
        );
        if at == 0 {
            for project in &build.projects[1..] {
                if let Some((_, moved)) = lane_of_key.get_mut(project.key.as_str()) {
                    *moved += 1;
                }
            }
        }
        lane_of_key.insert(key, (lane, at));
        project_lanes.push(Some(lane));
    }
    let own: HashMap<&str, &str> = document.own_lanes().collect();
    // A closed chat is no longer listed, and its own lane goes with it.
    let is_listed = |chat: &str| input.chats.iter().any(|known| known.id == chat);
    for (id, _) in document.of_kind(MADE) {
        let chat = document.chat_of_lane(id);
        let is_there = chat.is_none_or(|chat| own.contains_key(id) && is_listed(chat));
        if is_there && document.resolve(id) == id && !lane_at.contains_key(id) {
            lane_at.insert(id.to_string(), lanes.len());
            lanes.push(LaneBuild {
                own: chat.map(str::to_string),
                ..LaneBuild::new(id, usize::MAX)
            });
        }
    }

    // Home is a Space here only for the GBots no other one has: no lane can be moved to it.
    let mut known = input.spaces.clone();
    let is_home = |space: &Option<FlowSpaceRef>| space.as_ref().is_some_and(FlowSpaceRef::is_home);
    let has_home = lanes.iter().any(|lane| is_home(&lane.space));
    known.extend(has_home.then(FlowSpaceRef::home));

    let picked: Vec<Option<&str>> = lanes
        .iter()
        .map(|lane| picked_for(document, lane))
        .collect();
    let loose = place_chats(
        document,
        input,
        &project_lanes,
        &lane_at,
        &picked,
        &mut lanes,
    );
    // The lane each own one came from: another chat's own, perhaps.
    let came_from = |mut at: usize| -> Option<usize> {
        for _ in 0..MAX_DEPTH {
            at = (*loose.own_homes.get(&at)?)?;
            if lanes[at].own.is_none() {
                return Some(at);
            }
        }
        None
    };
    let homes: Vec<Option<(String, Option<FlowSpaceRef>)>> = (0..lanes.len())
        .map(|at| {
            let home = &lanes[lanes[at].own.as_ref().and_then(|_| came_from(at))?];
            let space = space_of_lane(document, &home.id, home.space.as_ref(), &known);
            Some((home.id.clone(), space.map(|space| known[space].clone())))
        })
        .collect();

    let mut spaces: Vec<FlowSpace> = known
        .iter()
        .map(|space| FlowSpace {
            space: space.clone(),
            lanes: Vec::new(),
        })
        .collect();
    let mut outside: Vec<(LaneOrder, FlowLane)> = Vec::new();
    let mut inside: Vec<Vec<(LaneOrder, FlowLane)>> = spaces.iter().map(|_| Vec::new()).collect();
    let mut own_inside: Vec<Vec<OwnLane>> = spaces.iter().map(|_| Vec::new()).collect();
    let mut own_outside: Vec<OwnLane> = Vec::new();
    for ((build, picked), home) in lanes.into_iter().zip(picked).zip(homes) {
        if build.own.is_some() {
            let (home, home_space) = home.unzip();
            let own = build
                .space
                .as_ref()
                .or(home_space.as_ref().and_then(Option::as_ref));
            let space = space_of_lane(document, &build.id, own, &known);
            let beside = document.beside(&build.id);
            let lane = build.finish(document, picked, false);
            match space {
                Some(space) => own_inside[space].push((lane, beside, home)),
                None => own_outside.push((lane, beside, home)),
            }
            continue;
        }
        let space = space_of_lane(document, &build.id, build.space.as_ref(), &known);
        let place = document.get(PLACE, &build.id).and_then(Value::as_f64);
        let order = LaneOrder {
            place,
            order: build.order,
        };
        let lane = build.finish(document, picked, place.is_some());
        match space {
            Some(space) => inside[space].push((order, lane)),
            None => outside.push((order, lane)),
        }
    }
    let mut group_of: HashMap<&str, &str> = HashMap::new();
    for project in &input.projects {
        if let (Some(key), Some(group)) = (&project.key, &project.group) {
            group_of.entry(key).or_insert(group);
        }
    }
    let ordered = |mut lanes: Vec<(LaneOrder, FlowLane)>, own: Vec<OwnLane>| -> Vec<FlowLane> {
        lanes.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.id.cmp(&right.1.id))
        });
        let lanes: Vec<FlowLane> = lanes.into_iter().map(|(_, lane)| lane).collect();
        let ids: Vec<(String, Vec<String>)> = lanes
            .iter()
            .map(|lane| {
                let projects = lane.projects.iter().map(|project| project.key.clone());
                (lane.id.clone(), projects.collect())
            })
            .collect();
        let resolve = |lane: &str| {
            // Under a Group is under the last lane with a project of it.
            let mut last = ids.iter().rev();
            let of_group = last.find(|(_, projects)| {
                projects.iter().any(|key| {
                    group_of
                        .get(key.as_str())
                        .is_some_and(|group| *group == lane)
                })
            });
            of_group.map_or_else(|| document.resolve(lane).to_string(), |(id, _)| id.clone())
        };
        place_own_lanes(lanes, own, |lane: &FlowLane| &lane.id, resolve)
    };
    for ((space, lanes), own) in spaces.iter_mut().zip(inside).zip(own_inside) {
        space.lanes = ordered(lanes, own);
    }
    if has_home {
        spaces.rotate_right(1);
    }
    if !outside.is_empty() || !own_outside.is_empty() {
        spaces.push(FlowSpace {
            space: FlowSpaceRef::default(),
            lanes: ordered(outside, own_outside),
        });
    }
    FlowList {
        spaces,
        recent: loose.recent,
        more: loose.more,
        ghostex_ai: loose.ghostex_ai,
        flow: None,
        flow_earlier: Vec::new(),
        deadline_ms: input.deadline_ms,
    }
}

/// A chat's own lane, where it was put, and the lane it came from.
type OwnLane = (FlowLane, Option<Beside>, Option<String>);

/// The chat the user picked as the coordinator of a lane.
fn picked_for<'a>(document: &'a FlowDocument, lane: &LaneBuild) -> Option<&'a str> {
    let own = lane.own.is_some().then(|| document.chat_of_lane(&lane.id));
    own.flatten()
        .or_else(|| document.text(COORDINATOR, &lane.id))
}

impl LaneBuild {
    fn new(id: &str, order: usize) -> Self {
        Self {
            id: id.to_string(),
            order,
            projects: Vec::new(),
            space: None,
            coordinator: None,
            chats: Vec::new(),
            own: None,
            listed: false,
        }
    }

    fn finish(self, document: &FlowDocument, picked: Option<&str>, placed: bool) -> FlowLane {
        let named = document.text(NAME, &self.id);
        let founder = founder_of(&self.id);
        let is_listed = self.listed || self.projects.is_empty();
        // The lane keeps its project's name while that project is away (its computer offline).
        let name = named
            .map(str::to_string)
            .or_else(|| {
                let lead = self.coordinator.as_ref().filter(|_| self.own.is_some())?;
                Some(lead.title.clone())
            })
            .or_else(|| {
                let first = self.projects.first()?;
                (founder.is_none() || founder == Some(first.key.as_str()))
                    .then(|| first.label.clone())
            })
            .or_else(|| founder.map(label_of_project_key))
            .unwrap_or_else(|| "New lane".to_string());
        let mut counts = FlowLaneCounts::default();
        let mut last_used_ms = 0;
        for chat in self.coordinator.iter().chain(&self.chats) {
            counts.add(chat);
            last_used_ms = last_used_ms.max(chat.last_used_ms);
        }
        FlowLane {
            name,
            named: named.is_some(),
            made: founder.is_none(),
            own: self.own.is_some(),
            projects: self.projects,
            coordinator_picked: self
                .coordinator
                .as_ref()
                .is_some_and(|chat| picked == Some(chat.id.as_str())),
            coordinator: self.coordinator,
            chats: self.chats,
            counts,
            last_used_ms,
            placed,
            hidden: document.get(HIDDEN, &self.id).is_some() || !is_listed,
            id: self.id,
        }
    }
}

/// Lanes someone placed first, in their places, then the rest in Classic's order, so a new project
/// never pushes an arranged lane down (the Unified sidebar's rule, `ordered_repo_keys`).
struct LaneOrder {
    place: Option<f64>,
    order: usize,
}

impl LaneOrder {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.place, other.place) {
            (Some(left), Some(right)) => left.total_cmp(&right),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => self.order.cmp(&other.order),
        }
    }
}

/// The chats without a lane, as [`FlowList`] has them.
#[derive(Default)]
struct Loose {
    recent: Vec<FlowChat>,
    more: Vec<FlowChat>,
    ghostex_ai: Vec<FlowChat>,
    /// Where the chat of each lane that is a chat's own would be without it.
    own_homes: HashMap<usize, Spot>,
}

/// Puts every chat in its lane and returns the ones without.
fn place_chats(
    document: &FlowDocument,
    input: &FlowInput,
    project_lanes: &[Spot],
    lane_at: &HashMap<String, usize>,
    picked: &[Option<&str>],
    lanes: &mut [LaneBuild],
) -> Loose {
    let chats = &input.chats;
    let index_of: HashMap<&str, usize> = chats
        .iter()
        .enumerate()
        .map(|(index, chat)| (chat.id.as_str(), index))
        .collect();
    let parents: Vec<Option<usize>> = chats
        .iter()
        .enumerate()
        .map(|(index, chat)| {
            let parent = *index_of.get(chat.parent.as_deref()?)?;
            // Leads can be linked in a ring; then none of it nests.
            let mut above = Some(parent);
            for _ in 0..MAX_DEPTH {
                match above {
                    Some(at) if at == index => return None,
                    Some(at) => {
                        above = chats[at]
                            .parent
                            .as_deref()
                            .and_then(|id| index_of.get(id).copied());
                    }
                    None => return Some(parent),
                }
            }
            None
        })
        .collect();
    let by_hand: Vec<Option<Spot>> = chats
        .iter()
        .map(|chat| {
            let placed = document.text(CHAT, &chat.id).or(chat.made_in.as_deref())?;
            if placed == FLOW_UNGROUPED {
                return Some(None);
            }
            // A lane that is gone (deleted, or its projects hidden in Classic) no longer holds it.
            lane_at
                .get(document.resolve(placed))
                .map(|lane| Some(*lane))
        })
        .collect();
    let home = |index: usize| -> Spot {
        let mut at = index;
        while let Some(parent) = parents[at].filter(|_| !chats[at].linked) {
            if let Some(spot) = by_hand[parent] {
                return spot;
            }
            at = parent;
        }
        project_lanes.get(chats[at].project).copied().flatten()
    };
    let homes: Vec<Spot> = (0..chats.len()).map(home).collect();
    let spots: Vec<Spot> = by_hand
        .iter()
        .zip(&homes)
        .map(|(placed, home)| placed.unwrap_or(*home))
        .collect();

    let is_ghostex_ai = |index: usize| chats[index].ghostex_ai && spots[index].is_none();
    let mut threads: Vec<Vec<usize>> = vec![Vec::new(); chats.len()];
    let mut top: Vec<usize> = Vec::new();
    for index in 0..chats.len() {
        let is_picked = spots[index].is_some_and(|lane| picked[lane] == Some(&chats[index].id));
        let nests = |parent: &usize| spots[*parent] == spots[index] && !is_picked;
        match parents[index].filter(nests) {
            Some(parent) => threads[parent].push(index),
            None => top.push(index),
        }
    }
    let latest_first = |left: &usize, right: &usize| {
        let (left, right) = (&chats[*left], &chats[*right]);
        right
            .last_used_ms
            .cmp(&left.last_used_ms)
            .then_with(|| left.id.cmp(&right.id))
    };
    top.sort_by(latest_first);
    for list in &mut threads {
        list.sort_by(latest_first);
    }
    struct Drawn<'a> {
        input: &'a FlowInput,
        threads: &'a [Vec<usize>],
        by_hand: &'a [Option<Spot>],
        homes: &'a [Spot],
        lane_ids: Vec<String>,
    }
    impl Drawn<'_> {
        fn chat(&self, index: usize) -> FlowChat {
            let chat = &self.input.chats[index];
            FlowChat {
                id: chat.id.clone(),
                title: chat.title.clone(),
                project_key: self
                    .input
                    .projects
                    .get(chat.project)
                    .and_then(|project| project.key.clone()),
                by_hand: self.by_hand[index].is_some(),
                home: match self.homes[index] {
                    Some(lane) => self.lane_ids[lane].clone(),
                    None => FLOW_UNGROUPED.to_string(),
                },
                status: chat.status,
                is_coordinator: chat.coordinator,
                last_used_ms: chat.last_used_ms,
                place: index,
                resting: chat.resting,
                focused: chat.focused,
                row: chat.row.clone(),
                threads: self.threads[index]
                    .iter()
                    .map(|thread| self.chat(*thread))
                    .collect(),
            }
        }
    }
    let drawn = Drawn {
        input,
        threads: &threads,
        by_hand: &by_hand,
        homes: &homes,
        lane_ids: lanes.iter().map(|lane| lane.id.clone()).collect(),
    };
    let mut loose = Loose::default();
    for index in top {
        let chat = drawn.chat(index);
        let waits = chat.status.is_some() || chats[index].empty;
        match spots[index] {
            Some(lane) => lanes[lane].chats.push(chat),
            None if is_ghostex_ai(index) => loose.ghostex_ai.push(chat),
            None if waits && !chat.resting => loose.recent.push(chat),
            None => loose.more.push(chat),
        }
    }
    loose.recent.sort_by_key(FlowChat::order);
    loose.more.sort_by_key(FlowChat::order);
    for (index, lane) in lanes.iter_mut().enumerate() {
        lane.coordinator =
            coordinator_at(input, &index_of, lane, picked[index]).map(|at| lane.chats.remove(at));
        if let Some(chat) = &lane.own {
            let home = index_of.get(chat.as_str()).and_then(|at| homes[*at]);
            loose.own_homes.insert(index, home);
        }
    }
    loose
}

/// The chat a lane's row is: the one picked while it is in the lane, else the best coordinator of
/// the lane: of the project it is named after before those merged in, its project's main one
/// before others, then the last one used.
fn coordinator_at(
    input: &FlowInput,
    index_of: &HashMap<&str, usize>,
    lane: &LaneBuild,
    picked: Option<&str>,
) -> Option<usize> {
    let at = |picked: &str| lane.chats.iter().position(|chat| chat.id == picked);
    if let Some(at) = picked.and_then(at) {
        return Some(at);
    }
    let founder = founder_of(&lane.id);
    lane.chats
        .iter()
        .enumerate()
        .filter(|(_, chat)| chat.is_coordinator && !chat.resting)
        .max_by_key(|(at, chat)| {
            let main = index_of
                .get(chat.id.as_str())
                .is_some_and(|index| input.chats[*index].main_coordinator);
            (
                founder.is_some() && chat.project_key.as_deref() == founder,
                main,
                std::cmp::Reverse(*at),
            )
        })
        .map(|(at, _)| at)
}
