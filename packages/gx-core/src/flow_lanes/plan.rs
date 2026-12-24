//! Works out what an edit changes in the document, and says it in one sentence.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::document::{FlowDocument, FlowSpaceRef, MAX_NAME_CHARS};
use super::edits::{FlowChatMove, FlowEdit, FlowNames};
use super::keys::{
    founder_of, is_id, is_made_lane_id, key, label_of_project_key, made_lane_id, own_lane_ids,
    project_lane_id, BESIDE, CHAT, COORDINATOR, FLOW_UNGROUPED, HIDDEN, INTO, MADE, NAME, OWN,
    PLACE, PROJECT, SPACE, WORKS_ON,
};
use super::own_lanes::Beside;
use super::project_groups::is_group_lane_id;

/// The document with the edits made so far, and what they came to.
pub(super) struct Plan<'a> {
    pub(super) document: FlowDocument,
    /// The keys an edit wrote or removed.
    pub(super) touched: BTreeSet<String>,
    pub(super) said: Vec<String>,
    names: &'a FlowNames,
    /// The Spaces of this computer.
    pub(super) spaces: &'a [FlowSpaceRef],
    /// Makes the ids of new lanes.
    token: &'a str,
    made: usize,
    /// The lanes these edits make. What goes in them right away needs no words of its own.
    new: BTreeSet<String>,
}

pub(super) type Planned = Result<(), String>;

impl<'a> Plan<'a> {
    pub(super) fn new(
        document: &FlowDocument,
        names: &'a FlowNames,
        spaces: &'a [FlowSpaceRef],
        token: &'a str,
    ) -> Self {
        Self {
            document: document.clone(),
            touched: BTreeSet::new(),
            said: Vec::new(),
            names,
            spaces,
            token,
            made: 0,
            new: BTreeSet::new(),
        }
    }

    pub(super) fn apply(&mut self, edit: &FlowEdit) -> Planned {
        match edit {
            FlowEdit::New { lane, name, space } => {
                let lane = self.new_lane(lane.as_deref(), name.as_deref())?;
                if let Some(space) = space {
                    not_home(space)?;
                    self.put(SPACE, &lane, Some(json!(space)));
                }
                Ok(())
            }
            FlowEdit::Own {
                chat,
                lane,
                space,
                first,
            } => self.own(chat, lane.as_deref(), space.as_ref(), *first),
            FlowEdit::WorksOn { lane, project } => {
                known(project, "project")?;
                let lane = self.lane(lane)?;
                self.put(WORKS_ON, &lane, Some(json!(project)));
                let name = self.lane_name(&lane);
                let label = quoted(&label_of_project_key(project));
                let project = self.names.get(project).map(|name| quoted(name));
                self.say(format!("{name} works on {}", project.unwrap_or(label)));
                Ok(())
            }
            FlowEdit::Rename { lane, name } => self.rename(lane, name.as_deref()),
            FlowEdit::Delete { lane } => self.delete(lane),
            FlowEdit::Merge { lane, into } => self.merge(lane, into),
            FlowEdit::Split { lane } => self.split(lane),
            FlowEdit::Place { lane, order } => self.place(lane, order),
            FlowEdit::Space { lane, space } => {
                not_home(space)?;
                let lane = self.lane(lane)?;
                self.put(SPACE, &lane, Some(json!(space)));
                let name = self.lane_name(&lane);
                self.say(match space.id.is_empty() {
                    true => format!("Took {name} out of its Space"),
                    false => format!("Moved {name} to {}", quoted(&space.name)),
                });
                Ok(())
            }
            FlowEdit::Hide { lane } => {
                let lane = self.lane(lane)?;
                self.put(HIDDEN, &lane, Some(json!(true)));
                let name = self.lane_name(&lane);
                self.say(format!("Hid the lane {name}"));
                Ok(())
            }
            FlowEdit::Unhide { lane } => {
                let lane = self.lane(lane)?;
                self.put(HIDDEN, &lane, None);
                let name = self.lane_name(&lane);
                self.say(format!("Brought back the lane {name}"));
                Ok(())
            }
            FlowEdit::PutProjects { lane, projects } => self.put_projects(lane, projects),
            FlowEdit::TakeProjects { projects } => self.take_projects(projects),
            FlowEdit::PutChats { lane, chats } => self.put_chats(lane.as_deref(), chats),
            FlowEdit::FollowProject { chats } => {
                for chat in chats {
                    self.leave_own_lane(chat, None);
                    self.put(CHAT, chat, None);
                }
                let what = self.count(chats, "the chat", "chats");
                self.say(format!("Put {what} back with its project"));
                Ok(())
            }
            FlowEdit::Coordinator { lane, chat } => {
                let lane = self.lane(lane)?;
                let name = self.lane_name(&lane);
                match chat.as_deref().filter(|chat| !chat.is_empty()) {
                    Some(chat) => {
                        known(chat, "chat")?;
                        self.put(COORDINATOR, &lane, Some(json!(chat)));
                        let chat = self.name_of(chat, "the chat");
                        self.say(format!("Made {chat} the coordinator of {name}"));
                    }
                    None => {
                        self.put(COORDINATOR, &lane, None);
                        self.say(format!("{name} picks its coordinator by itself again"));
                    }
                }
                Ok(())
            }
            FlowEdit::SpaceAccount { space, account, on } => {
                self.space_account(space, account, *on)
            }
            FlowEdit::SpaceConnector {
                space,
                app,
                on,
                others,
            } => self.space_connector(space, app, *on, others),
            FlowEdit::SpaceEveryConnector { space } => self.space_every_connector(space),
            FlowEdit::ConnectedInSpace { space, app } => self.connected_in_space(space, app),
            FlowEdit::SpaceBrowser {
                space,
                own,
                profile,
            } => self.space_browser(space, *own, profile.as_ref()),
        }
    }

    fn new_lane(&mut self, lane: Option<&str>, name: Option<&str>) -> Result<String, String> {
        let lane = self.new_lane_id(lane)?;
        self.put(MADE, &lane, Some(json!(true)));
        if let Some(name) = clean_name(name) {
            self.put(NAME, &lane, Some(json!(name)));
        }
        // Lanes with a place come first, so the new one is where the user looks for it.
        let first = self
            .document
            .of_kind(PLACE)
            .filter_map(|(_, place)| place.as_f64())
            .fold(1.0_f64, f64::min);
        self.put(PLACE, &lane, Some(json!(first - 1.0)));
        let name = self.lane_name(&lane);
        self.say(format!("Made the lane {name}"));
        self.new.insert(lane.clone());
        Ok(lane)
    }

    fn own(
        &mut self,
        chat: &str,
        lane: Option<&str>,
        space: Option<&FlowSpaceRef>,
        first: bool,
    ) -> Planned {
        known(chat, "chat")?;
        if let Some(space) = space {
            not_home(space)?;
        }
        let name = self.name_of(chat, "the chat");
        if let Some(own) = self.document.own_lane_of(chat).map(str::to_string) {
            if let Some(space) = space {
                self.put(SPACE, &own, Some(json!(space)));
                self.say(format!("Moved {name} to {}", quoted(&space.name)));
                self.new.insert(own);
            }
            return Ok(());
        }
        let lane = self.new_lane_id(lane)?;
        self.put(MADE, &lane, Some(json!(true)));
        self.put(OWN, &lane, Some(json!(chat)));
        // What an older version goes by.
        self.put(COORDINATOR, &lane, Some(json!(chat)));
        self.put(CHAT, chat, Some(json!(lane)));
        if let Some(space) = space {
            self.put(SPACE, &lane, Some(json!(space)));
        }
        if first {
            let key = self
                .document
                .set_beside(&lane, Some(&self.document.on_top()));
            self.touched.insert(key);
        }
        self.say(match first {
            true => format!("Made a lane for {name}"),
            false => format!("Gave {name} its own lane"),
        });
        self.new.insert(lane);
        Ok(())
    }

    /// The lane of its own goes when a chat leaves it, and what was put in it goes back where it
    /// came from.
    fn leave_own_lane(&mut self, chat: &str, to: Option<&str>) {
        let own = self.document.own_lane_of(chat).map(str::to_string);
        if let Some(own) = own.filter(|own| Some(own.as_str()) != to) {
            let keys = self.document.forget_own_lane(&own);
            self.touched.extend(keys);
        }
    }

    fn new_lane_id(&mut self, lane: Option<&str>) -> Result<String, String> {
        Ok(match lane {
            Some(lane)
                if is_made_lane_id(lane)
                    && !is_group_lane_id(lane)
                    && self.document.get(MADE, lane).is_none() =>
            {
                lane.to_string()
            }
            Some(_) => return Err("A new lane needs an id of its own.".to_string()),
            None => {
                self.made += 1;
                made_lane_id(&format!("{}{}", self.token, self.made))
            }
        })
    }

    fn rename(&mut self, lane: &str, name: Option<&str>) -> Planned {
        let lane = self.lane(lane)?;
        let before = self.lane_name(&lane);
        match clean_name(name) {
            Some(name) => {
                self.put(NAME, &lane, Some(json!(name)));
                self.say(format!("Renamed {before} to {}", quoted(&name)));
            }
            None => {
                self.put(NAME, &lane, None);
                self.say(format!("{before} has its own name again"));
            }
        }
        Ok(())
    }

    fn delete(&mut self, lane: &str) -> Planned {
        let lane = self.lane(lane)?;
        let name = self.lane_name(&lane);
        if founder_of(&lane).is_some() {
            if !self.holds_others(&lane) {
                return Err(format!(
                    "{name} is a project's own lane, so it can't be deleted. Hide it instead to take it off the list."
                ));
            }
            self.split_members(&lane);
            self.put(NAME, &lane, None);
        } else {
            for kind in [INTO, PROJECT, CHAT] {
                self.unset_where(kind, |value| value == lane);
            }
            self.forget_lane(&lane);
        }
        self.say(format!("Deleted the lane {name}"));
        Ok(())
    }

    fn merge(&mut self, lane: &str, into: &str) -> Planned {
        let (lane, into) = (self.lane(lane)?, self.lane(into)?);
        let (name, target) = (self.lane_name(&lane), self.lane_name(&into));
        if lane == into {
            return Err(format!("{name} is already part of {target}."));
        }
        self.join(&lane, &into);
        self.say(format!("Merged {name} into {target}"));
        Ok(())
    }

    fn join(&mut self, lane: &str, into: &str) {
        // A ring left by two computers merging apart ends here.
        self.put(INTO, into, None);
        self.put(INTO, lane, Some(json!(into)));
    }

    fn split(&mut self, lane: &str) -> Planned {
        let lane = self.lane(lane)?;
        let name = self.lane_name(&lane);
        if !self.holds_others(&lane) {
            return Err(match founder_of(&lane) {
                Some(_) => format!("{name} is one project, so there is nothing to split."),
                None => format!("{name} holds no project, so there is nothing to split."),
            });
        }
        self.split_members(&lane);
        self.say(format!("Split {name} back into its projects"));
        Ok(())
    }

    /// Whether a lane holds more than the project it is named after.
    fn holds_others(&self, lane: &str) -> bool {
        let (lanes, projects) = self.document.members_of(lane);
        let founder = founder_of(lane);
        !lanes.is_empty()
            || projects
                .iter()
                .any(|project| Some(project.as_str()) != founder)
    }

    fn split_members(&mut self, lane: &str) {
        let (lanes, projects) = self.document.members_of(lane);
        // The lane's own merge is there only in a ring, and would lead it back into a member.
        self.put(INTO, lane, None);
        for member in &lanes {
            self.put(INTO, member, None);
        }
        for project in &projects {
            self.stand_alone(project);
        }
        let holds_chats = self
            .document
            .of_kind(CHAT)
            .any(|(_, value)| value.as_str() == Some(lane));
        if is_made_lane_id(lane) && !holds_chats {
            self.forget_lane(lane);
        }
    }

    /// Gives a project its own lane, leaving the rest of the lane it was in together.
    fn stand_alone(&mut self, project: &str) {
        self.put(PROJECT, project, None);
        let own = project_lane_id(project);
        let lane = self.document.resolve(&own).to_string();
        if lane != own {
            // What was merged into this project's lane stays where that lane went.
            for kind in [INTO, PROJECT] {
                let followers: Vec<String> = self
                    .document
                    .of_kind(kind)
                    .filter(|(_, value)| value.as_str() == Some(own.as_str()))
                    .map(|(id, _)| id.to_string())
                    .collect();
                for id in followers {
                    // The lane itself follows in a ring (`FlowDocument::resolve`).
                    self.put(kind, &id, (id != lane).then(|| json!(lane)));
                }
            }
            self.put(INTO, &own, None);
            return;
        }
        let free = own_lane_ids(project).find(|id| {
            let (lanes, projects) = self.document.members_of(id);
            self.document.resolve(id) == id && lanes.is_empty() && projects.is_empty()
        });
        if let Some(free) = free.filter(|free| *free != own) {
            self.put(PROJECT, project, Some(json!(free)));
        }
    }

    fn place(&mut self, lane: &str, order: &[String]) -> Planned {
        let lane = self.lane(lane)?;
        if !order.contains(&lane) {
            return Err("The lane's new place is missing.".to_string());
        }
        for id in order {
            // Classic's order names its Groups too.
            if !is_group_lane_id(id) {
                self.lane(id)?;
            }
        }
        self.place_own_lanes(&lane, order);
        let name = self.lane_name(&lane);
        let above = order
            .iter()
            .position(|id| *id == lane)
            .and_then(|index| index.checked_sub(1))
            .map(|index| self.lane_name(&order[index]));
        if !self.new.contains(&lane) {
            self.say(match above {
                Some(above) => format!("Moved {name} below {above}"),
                None => format!("Moved {name} to the top"),
            });
        }
        if self.is_own(&lane) {
            return Ok(());
        }
        let order: Vec<String> = order
            .iter()
            .filter(|id| !self.is_own(id))
            .cloned()
            .collect();
        let place_of = |id: &str| {
            self.document
                .get(PLACE, id)
                .and_then(Value::as_f64)
                .filter(|_| id != lane)
        };
        let mut edits = crate::settings_sync::order_edits(&order, place_of);
        // Halving the gap between two lanes runs out after some fifty drops into it.
        let mut places = order.iter().map(|id| {
            edits
                .iter()
                .find(|(edited, _)| edited == id)
                .map(|(_, place)| *place)
                .or_else(|| place_of(id))
                .unwrap_or_default()
        });
        let mut last = places.next().unwrap_or_default();
        let rising = places.all(|place| {
            let rises = place > last;
            last = place;
            rises
        });
        if !rising {
            edits = order
                .iter()
                .enumerate()
                .map(|(index, id)| (id.clone(), index as f64))
                .collect();
        }
        for (id, place) in edits {
            self.put(PLACE, &id, Some(json!(place)));
        }
        Ok(())
    }

    fn is_own(&self, lane: &str) -> bool {
        self.document.chat_of_lane(lane).is_some()
    }

    /// Says where the chats' own lanes of `order` stand now that `lane` is where it is there.
    fn place_own_lanes(&mut self, lane: &str, order: &[String]) {
        let mut under = String::new();
        let mut last = f64::NEG_INFINITY;
        for (index, id) in order.iter().enumerate() {
            if !self.is_own(id) {
                (under, last) = (id.clone(), f64::NEG_INFINITY);
                continue;
            }
            let stays = |known: &Beside| {
                self.document.resolve(&known.under) == under && known.at > last && id != lane
            };
            if let Some(known) = self.document.beside(id).filter(stays) {
                last = known.at;
                continue;
            }
            let next = order[index + 1..]
                .iter()
                .take_while(|next| self.is_own(next))
                .filter_map(|next| self.document.beside(next))
                .find(|next| next.under == under && next.at > last);
            let at = match (last.is_finite(), next) {
                (true, Some(next)) => (last + next.at) / 2.0,
                (true, None) => last + 1.0,
                (false, Some(next)) => next.at - 1.0,
                (false, None) => 0.0,
            };
            last = at;
            let beside = Beside {
                under: under.clone(),
                at,
            };
            let key = self.document.set_beside(id, Some(&beside));
            self.touched.insert(key);
        }
    }

    fn put_projects(&mut self, lane: &str, projects: &[String]) -> Planned {
        let lane = self.lane(lane)?;
        let mut moved = Vec::new();
        for project in projects {
            known(project, "project")?;
            let from = self.document.lane_of_project(project);
            if from == lane {
                continue;
            }
            moved.push(project.clone());
            // A lane that is this project alone goes as a whole, with the chats put in it by hand.
            if founder_of(&from) == Some(project.as_str()) && !self.holds_others(&from) {
                self.join(&from, &lane);
                continue;
            }
            self.put(PROJECT, project, None);
            if self.document.lane_of_project(project) != lane {
                self.put(PROJECT, project, Some(json!(lane)));
            }
        }
        if self.new.contains(&lane) {
            return Ok(());
        }
        let name = self.lane_name(&lane);
        self.say(match moved.is_empty() {
            true => format!("{name} has that already"),
            false => {
                let what = self.count(&moved, "the project", "projects");
                format!("Put {what} in {name}")
            }
        });
        Ok(())
    }

    fn take_projects(&mut self, projects: &[String]) -> Planned {
        for project in projects {
            known(project, "project")?;
            let lane = self.document.lane_of_project(project);
            if founder_of(&lane) != Some(project.as_str()) || self.holds_others(&lane) {
                self.stand_alone(project);
            }
        }
        let what = self.count(projects, "the project", "projects");
        self.say(match projects.len() {
            1 => format!("Gave {what} its own lane"),
            _ => format!("Gave {what} their own lanes"),
        });
        Ok(())
    }

    fn put_chats(&mut self, lane: Option<&str>, chats: &[FlowChatMove]) -> Planned {
        let target = match lane.filter(|lane| !lane.is_empty() && *lane != FLOW_UNGROUPED) {
            Some(lane) => self.lane(lane)?,
            None => FLOW_UNGROUPED.to_string(),
        };
        for moved in chats {
            known(&moved.chat, "chat")?;
            self.leave_own_lane(&moved.chat, Some(&target));
            let home = moved
                .home
                .as_deref()
                .map(|home| self.document.resolve(home).to_string());
            let is_own = self.document.chat_of_lane(&target) == Some(moved.chat.as_str());
            // Ghostex Classic names a project, which can be merged into the lane of another here:
            // there the two still stand apart, so the project is what is saved.
            let named = lane.filter(|lane| founder_of(lane).is_some() && *lane != target);
            let is_home = home.as_deref() == Some(target.as_str())
                && (named.is_none() || moved.home.as_deref() == named);
            let follows = is_home && !is_own;
            let placed = (!follows).then(|| json!(named.unwrap_or(&target)));
            self.put(CHAT, &moved.chat, placed);
        }
        if self.new.contains(&target) {
            return Ok(());
        }
        let ids: Vec<String> = chats.iter().map(|moved| moved.chat.clone()).collect();
        let to = match target == FLOW_UNGROUPED {
            true => "No project".to_string(),
            false => self.lane_name(&target),
        };
        // Where to comes before a title, which can be long and is cut off in a toast.
        self.say(match ids.as_slice() {
            [chat] => format!("Moved to {to}: {}", self.name_of(chat, "the chat")),
            chats => format!("Moved {} chats to {to}", chats.len()),
        });
        Ok(())
    }

    /// The lane an id means now, or why the edit can't be made.
    fn lane(&self, lane: &str) -> Result<String, String> {
        let lane = self.document.resolve(lane);
        if is_id(lane) && self.document.can_hold(lane) {
            return Ok(lane.to_string());
        }
        Err("That lane is not there any more.".to_string())
    }

    pub(super) fn put(&mut self, kind: &str, id: &str, value: Option<Value>) {
        let key = key(kind, id);
        self.document.set(&key, value);
        self.touched.insert(key);
    }

    fn unset_where(&mut self, kind: &'static str, matches: impl Fn(&str) -> bool) {
        let ids: Vec<String> = self
            .document
            .of_kind(kind)
            .filter(|(_, value)| value.as_str().is_some_and(&matches))
            .map(|(id, _)| id.to_string())
            .collect();
        for id in ids {
            self.put(kind, &id, None);
        }
    }

    fn forget_lane(&mut self, lane: &str) {
        for kind in [
            MADE,
            NAME,
            SPACE,
            PLACE,
            INTO,
            COORDINATOR,
            HIDDEN,
            OWN,
            BESIDE,
            WORKS_ON,
        ] {
            self.put(kind, lane, None);
        }
    }

    pub(super) fn say(&mut self, sentence: String) {
        self.said.push(sentence);
    }

    /// `"Fix login"`, or `the chat` when nobody said its name.
    fn name_of(&self, id: &str, unnamed: &str) -> String {
        self.names
            .get(id)
            .map(|name| name.trim())
            .filter(|name| !name.is_empty())
            .map_or_else(|| unnamed.to_string(), quoted)
    }

    fn lane_name(&self, lane: &str) -> String {
        if let Some(name) = self.document.text(NAME, lane) {
            return quoted(name);
        }
        if let Some(chat) = self.document.chat_of_lane(lane) {
            return self.name_of(lane, &self.name_of(chat, "the chat's own lane"));
        }
        let unnamed = founder_of(lane)
            .map(|project| quoted(&label_of_project_key(project)))
            .unwrap_or_else(|| "\"New lane\"".to_string());
        self.name_of(lane, &unnamed)
    }

    fn count(&self, ids: &[String], one: &str, many: &str) -> String {
        match ids {
            [id] => self.name_of(id, one),
            ids => format!("{} {many}", ids.len()),
        }
    }
}

fn known(id: &str, what: &str) -> Planned {
    match is_id(id) {
        true => Ok(()),
        false => Err(format!("That {what} is not there any more.")),
    }
}

fn clean_name(name: Option<&str>) -> Option<String> {
    let name: String = name?.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name.chars().take(MAX_NAME_CHARS).collect();
    (!name.trim().is_empty()).then(|| name.trim().to_string())
}

pub(super) fn quoted(name: &str) -> String {
    let name: String = name.chars().take(MAX_NAME_CHARS).collect();
    format!("\"{name}\"")
}

/// Home has what is in no lane, so none goes there.
fn not_home(space: &FlowSpaceRef) -> Planned {
    match space.is_home() {
        true => Err("Home takes no lanes.".to_string()),
        false => Ok(()),
    }
}
