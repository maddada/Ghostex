//! A new lane becomes a project's: the edits for the coordinator that found out which project its
//! lane is for (`ghostex lanes open`), and for Join, which puts such a lane in the project's later.
//!
//! CDXC:Islands 2026-12-24 DECISION:
//! User (Q104 to Q109), for "New lane gives you a chat that opens its own project": a click on New lane opens a coordinator's chat at once, on the main computer (on this one, and says so, while that is off). The coordinator finds the project and "one lane, unless the project's lane is already led": the project's lane then stands where the new one stood, with this coordinator. When another coordinator leads the project's lane already, this one keeps a lane of its own under it, with Join to put the two together.
//! SEE-ALSO: `new_lane.rs` in native_sidebar/flow and gx_store/flow_new_chats.rs in the desktop app; server/src/flow_lanes/new_lane.rs, which gives the coordinator its folder and its instructions.

use super::document::FlowSpaceRef;
use super::edits::FlowEdit;
use super::list::{place_edit, FlowLane, FlowList, FlowSpace};
use super::space_of::space_index;

/// What opening a project came to.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowOpened {
    pub edits: Vec<FlowEdit>,
    /// The project's lane.
    pub lane: String,
    /// The chat that leads it already, so the coordinator has a lane of its own.
    pub led_by: Option<String>,
    /// The Space the project's lane is in, when that is not the one the new lane is in.
    pub elsewhere: Option<FlowSpaceRef>,
}

impl FlowList {
    /// The edits for `chat` working on `project` (its key) from now on. `new_lane` is the lane it
    /// opened and its Space, for a list that has not heard of that lane yet.
    pub fn open_project(
        &self,
        chat: &str,
        project: &str,
        new_lane: Option<(&str, &FlowSpaceRef)>,
    ) -> Result<FlowOpened, String> {
        let of_project = |lane: &&FlowLane| lane.projects.iter().any(|known| known.key == project);
        let lane = self.lanes().find(of_project);
        let lane = lane.ok_or("No lane has that project yet. Try again in a moment.")?;
        let now = self.chats().into_iter().find(|(_, known)| known.id == chat);
        let now = now.and_then(|(lane, _)| lane);
        if now.is_some_and(|now| now.id == lane.id) {
            let leads = lane.coordinator.as_ref();
            let leads = leads.is_some_and(|lead| lead.id == chat);
            let picks = (!leads).then(|| FlowEdit::Coordinator {
                lane: lane.id.clone(),
                chat: Some(chat.to_string()),
            });
            return Ok(FlowOpened {
                edits: picks.into_iter().collect(),
                lane: lane.id.clone(),
                led_by: None,
                elsewhere: None,
            });
        }
        let own = now.filter(|now| now.is_own_of(chat));
        if let Some(now) = now.filter(|_| own.is_none()) {
            return Err(format!(
                "This chat is in the lane \"{}\", so it can't open another project. Start a new lane for that one.",
                now.name
            ));
        }
        let space_of = |id: &str| {
            let has = |space: &&FlowSpace| space.lanes.iter().any(|known| known.id == id);
            self.spaces.iter().find(has).map(|space| &space.space)
        };
        // Another computer's id for a Space can differ, its name can't.
        let known_here = |space: &FlowSpaceRef| {
            let spaces: Vec<FlowSpaceRef> = self.spaces.iter().map(|at| at.space.clone()).collect();
            let at = space_index(&spaces, space);
            at.map_or_else(|| space.clone(), |at| spaces[at].clone())
        };
        let from = own.and_then(|own| space_of(&own.id)).cloned();
        let from = from.or_else(|| new_lane.map(|(_, space)| known_here(space)));
        let of_lane = space_of(&lane.id).cloned().unwrap_or_default();
        // A lane in no Space goes where the new one is; one in another stays there, since that has
        // accounts and apps of its own.
        let elsewhere = from.as_ref().is_some_and(|from| {
            !of_lane.id.is_empty() && !of_lane.id.eq(&from.id) && !from.id.is_empty()
        });
        let lead = lane.coordinator.as_ref();
        let mut edits = Vec::new();
        if lead.is_some() || elsewhere {
            let own_id = match (own, new_lane) {
                (Some(own), _) => own.id.clone(),
                (None, Some((id, space))) => {
                    edits.push(FlowEdit::Own {
                        chat: chat.to_string(),
                        lane: Some(id.to_string()),
                        space: Some(space.clone()),
                        first: true,
                    });
                    id.to_string()
                }
                (None, None) => {
                    return Err("This chat has no lane of its own to open a project in.".into())
                }
            };
            if !elsewhere {
                let under = self.order_with(&lane.id, &own_id, &lane.id, true);
                edits.extend(under);
            }
            edits.push(FlowEdit::WorksOn {
                lane: own_id,
                project: project.to_string(),
            });
        } else {
            if lane.hidden {
                edits.push(FlowEdit::Unhide {
                    lane: lane.id.clone(),
                });
            }
            let to_space = from.as_ref().map(|from| from.id.clone());
            let to = from.filter(|from| from.id != of_lane.id && !from.id.is_empty());
            edits.extend(to.map(|space| FlowEdit::Space {
                lane: lane.id.clone(),
                space,
            }));
            if let Some(own) = own {
                edits.extend(self.order_with(&own.id, &lane.id, &own.id, false));
                edits.extend(self.contents_to(own, lane));
            } else {
                let space = to_space.filter(|_| new_lane.is_some());
                edits.extend(space.and_then(|space| {
                    let space = self.spaces.iter().find(|at| at.space.id == space)?;
                    let first = space.lanes.iter().find(|at| at.id != lane.id)?;
                    self.order_with(&first.id, &lane.id, &first.id, false)
                }));
                edits.push(self.put_chats(&[chat.to_string()], Some(&lane.id)));
            }
            edits.push(FlowEdit::Coordinator {
                lane: lane.id.clone(),
                chat: Some(chat.to_string()),
            });
        }
        Ok(FlowOpened {
            edits,
            lane: lane.id.clone(),
            led_by: lead.map(|lead| lead.title.clone()),
            elsewhere: elsewhere.then_some(of_lane),
        })
    }

    /// The lanes in `now` that chats lead which had a lane of their own in this list.
    pub fn lanes_opened_in<'a>(&'a self, now: &'a FlowList) -> impl Iterator<Item = &'a str> {
        let own = self.lanes().filter(|lane| lane.own);
        let leads = own.filter_map(|lane| lane.coordinator.as_ref());
        let leads: Vec<&str> = leads.map(|lead| lead.id.as_str()).collect();
        let opened = move |lane: &&FlowLane| {
            let lead = lane.coordinator.as_ref().map(|lead| lead.id.as_str());
            !lane.own && lane.coordinator_picked && lead.is_some_and(|lead| leads.contains(&lead))
        };
        now.lanes().filter(opened).map(|lane| lane.id.as_str())
    }

    /// The edits that put a chat's own lane in the one of the project it works on. The chat that
    /// leads there goes on leading.
    pub fn join_lane(&self, lane: &str) -> Option<Vec<FlowEdit>> {
        let own = self.lane(lane)?;
        let into = self.lane(own.joins.as_deref()?)?;
        let mut edits = self.contents_to(own, into);
        if !into.coordinator_picked {
            // A second coordinator in the lane would take over when it is used last.
            let lead = into.coordinator.as_ref().or(own.coordinator.as_ref());
            edits.push(FlowEdit::Coordinator {
                lane: into.id.clone(),
                chat: Some(lead?.id.clone()),
            });
        }
        Some(edits)
    }

    /// What was put in a chat's own lane, and last the chat, which takes the lane away.
    fn contents_to(&self, own: &FlowLane, into: &FlowLane) -> Vec<FlowEdit> {
        let projects: Vec<String> = own.projects.iter().map(|put| put.key.clone()).collect();
        let put = (!projects.is_empty()).then(|| FlowEdit::PutProjects {
            lane: into.id.clone(),
            projects,
        });
        let chats = own.chats.iter().filter(|chat| chat.by_hand);
        let chats: Vec<String> = chats
            .chain(&own.coordinator)
            .map(|chat| chat.id.clone())
            .collect();
        put.into_iter()
            .chain([self.put_chats(&chats, Some(&into.id))])
            .collect()
    }

    /// The edit for `lane`, which may not be in the list or in that Space yet, above (or `below`)
    /// `target` in the Space of `of`.
    fn order_with(&self, of: &str, lane: &str, target: &str, below: bool) -> Option<FlowEdit> {
        let has = |space: &&FlowSpace| space.lanes.iter().any(|known| known.id == of);
        let space = self.spaces.iter().find(has)?;
        let placed = FlowLane {
            id: lane.to_string(),
            ..FlowLane::default()
        };
        let mut order: Vec<&FlowLane> = space.lanes.iter().filter(|at| at.id != lane).collect();
        let at = order.iter().position(|known| known.id == target)? + usize::from(below);
        order.insert(at, &placed);
        Some(place_edit(lane, &order, at))
    }
}
