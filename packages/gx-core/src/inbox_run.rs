//! Catch up through the Inbox of every project: which item comes next, what is skipped, put off or
//! done, what an Undo brings back, and the counts at the end. The list stays beside the item, so
//! this also says how each of its rows stands. The apps draw it and send the answers.
//!
//! CDXC:Inbox 2026-12-24 DECISION:
//! User, of Catch up on the Inbox page: "when i click catch up at the top of the whole page it takes
//! me to the first one directly i dont like this man. please let's do somethign better". On the page
//! with four ways to start they picked "Beside the list": the list moves aside and stays, a start
//! next to it says how much there is, and each item opens there. "Stopped agents first", under the
//! name Urgent, then project by project. Supersedes the 2026-12-23 tour that opened one chat after
//! the other.
//!
//! CDXC:Inbox 2026-12-26 DECISION:
//! User (W1067), after Seen on an item opened from the middle of the list: "it took me up to review
//! the first item review. This is wrong. It should just keep me where I am and show me the next one
//! after, please." The run only ever goes down the list from where the reader is. What it passed
//! over stays there, and the end says so; Go on and Catch up start from the top.
//!
//! CDXC:Inbox 2026-12-26 DECISION:
//! User (W1063): "blockers and suggestions can be at first", then on the page with the choices
//! "Suggestions after review: only blocked ones come first", and "the same everywhere" for the
//! computer. There are two Catch ups (`InboxRunKind`). The main one goes through what an agent has
//! stopped for, then project by project the pings and what is for review, then every project's
//! suggestions. What finished has a quieter one of its own, one item at a time, over all of it or one
//! project, which the end of the main one offers. Supersedes one run over everything, where a
//! project's finished work was one step.
//! SEE-ALSO: apps/desktop/src/app/native_inbox/run/ (the computer's and Ghostex web's page),
//! apps/mobile/app/src/inbox/run.ts (the phone's copy of these rules).

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::Value;

use crate::inbox_list::{InboxList, InboxProject};
use crate::keys::{MachineId, SessionKey};

/// What an item asks for, and the parts the start offers alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxPart {
    /// Answered with a press or a few words.
    Quick,
    /// A Live page or a form that asks something.
    Page,
    Review,
    Suggestion,
    Finished,
}

/// Which Catch up it is: the main one, or the one over what is finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxRunKind {
    Main,
    Finished,
}

impl InboxPart {
    pub const ALL: [InboxPart; 5] = [
        InboxPart::Quick,
        InboxPart::Page,
        InboxPart::Review,
        InboxPart::Suggestion,
        InboxPart::Finished,
    ];

    pub fn of(row: &Value) -> Self {
        if row["kind"] == "suggestion" {
            Self::Suggestion
        } else if row["review"].is_object() {
            Self::Review
        } else if row["finished"] == true {
            Self::Finished
        } else if row["page"].is_object() {
            Self::Page
        } else {
            Self::Quick
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Quick => "Quick answers",
            Self::Page => "Pages that ask you",
            Self::Review => "Review",
            Self::Suggestion => "Suggestions",
            Self::Finished => "Finished",
        }
    }

    /// The line under its label.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Quick => "One press each, no page to read",
            _ => "",
        }
    }

    /// The place in its project.
    fn rank(self) -> u8 {
        match self {
            Self::Quick | Self::Page => 0,
            Self::Review => 1,
            Self::Suggestion => 2,
            Self::Finished => 3,
        }
    }
}

/// What became of an item in this run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxMark {
    Answered,
    Approved,
    Read,
    Snoozed,
    NotNeeded,
    /// Kept in the Inbox.
    Later,
}

impl InboxMark {
    /// Whether the item leaves the Inbox with it.
    pub fn settles(self) -> bool {
        self != Self::Later
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxRunPhase {
    Start,
    Item,
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InboxRunProject {
    pub key: String,
    pub machine: MachineId,
    pub project_id: String,
    pub name: String,
    /// The computer's name, for a project of another computer.
    pub computer: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InboxRunEntry {
    pub key: String,
    /// Its project's key.
    pub project: String,
    /// The row as the list last had it: an answered one is gone from there.
    pub row: Value,
    pub part: InboxPart,
    /// An agent has stopped until it is answered (gx-chat-core `inbox_catch_up/items.rs`).
    pub urgent: bool,
    pub mark: Option<InboxMark>,
    /// It left the Inbox without an answer from here.
    pub gone: bool,
    /// It came in while the run was on and was not beside the list yet.
    pub fresh: bool,
    /// Its page was sent, which the list can show a moment longer.
    leaving: bool,
    /// Its answer was taken back, which the list can miss a moment longer.
    returning: bool,
}

impl InboxRunEntry {
    /// Whether this item's Live page was sent and is still leaving the list.
    pub fn is_leaving(&self) -> bool {
        self.leaving
    }
}

/// What is shown beside the list: the key of its entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboxStepId(pub String);

/// What a section of the list holds: every project's urgent items or suggestions, or a project.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InboxRunGroup<'a> {
    Urgent,
    Project(&'a InboxRunProject),
    Suggestions,
}

impl<'a> InboxRunGroup<'a> {
    pub fn project(self) -> Option<&'a InboxRunProject> {
        match self {
            Self::Project(project) => Some(project),
            _ => None,
        }
    }

    /// Its name among the sections; a project's own key names its computer too.
    pub fn key(self) -> &'a str {
        match self {
            Self::Urgent => "urgent",
            Self::Project(project) => &project.key,
            Self::Suggestions => "suggestions",
        }
    }
}

pub struct InboxRunSection<'a> {
    pub group: InboxRunGroup<'a>,
    pub entries: Vec<&'a InboxRunEntry>,
}

#[derive(Clone, Copy)]
enum Head {
    Urgent,
    Project(usize),
    Suggestions,
}

/// Where the entries of each section are in the run ([`InboxRun::places`]).
pub struct InboxRunPlaces(Vec<(Head, Vec<usize>)>);

impl InboxRunPlaces {
    /// Each section's, for `InboxRun::entry_at`.
    pub fn entries(&self) -> impl Iterator<Item = &[usize]> {
        self.0.iter().map(|(_, entries)| entries.as_slice())
    }
}

/// How a section's head reads while the run is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboxSectionState {
    Open,
    Skipped,
    /// Every item has its mark; the words say so ("Done", "Skipped", "2 skipped").
    Done(String),
}

pub struct InboxRunStep<'a> {
    pub id: InboxStepId,
    pub entry: &'a InboxRunEntry,
    pub urgent: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Before {
    marks: Vec<(String, Option<InboxMark>)>,
    phase: InboxRunPhase,
    current: Option<InboxStepId>,
    off: BTreeSet<String>,
    only: Option<InboxPart>,
    back: bool,
    /// What was not beside the list yet.
    fresh: Vec<String>,
}

/// Starts what [`InboxRun::undo`] gives for answers taken back; the page's id follows.
const PUT_BACK: &str = "put-answer-back:";
/// What a page sent from the run is called while it can be taken back, before the page's id.
const PAGE_WAITS: &str = "page-waits:";

/// Something done in the run. The newest stays named beside the item as long as the run is open
/// (CDXC:Coordinators 2026-12-26 in gx-chat-core `inbox_catch_up/steps.rs`).
#[derive(Clone, Debug, PartialEq)]
pub struct InboxRunUndo {
    /// "Allow".
    pub what: String,
    /// "Send the test order".
    pub title: String,
    /// The host's name for what it sent, if it sent something.
    pub sent: Option<String>,
    mark: Option<InboxMark>,
    /// It went out and cannot be taken back.
    over: bool,
    before: Before,
}

/// How many of each the run went through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InboxTally {
    pub answered: usize,
    pub approved: usize,
    pub read: usize,
    pub snoozed: usize,
    pub not_needed: usize,
    pub later: usize,
    pub skipped: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InboxRun {
    pub phase: InboxRunPhase,
    pub kind: InboxRunKind,
    /// The one project it goes through, by key; `None` for all of them.
    within: Option<String>,
    projects: Vec<InboxRunProject>,
    entries: Vec<InboxRunEntry>,
    /// The projects unticked at the start or skipped since.
    off: BTreeSet<String>,
    only: Option<InboxPart>,
    /// The sections folded away in the list, by [`InboxRunGroup::key`], and those that were open
    /// when all were folded. The run goes past what is in them; their heads keep the number.
    folded: BTreeSet<String>,
    open_before: Vec<String>,
    current: Option<InboxStepId>,
    /// The end of the list went back up for what came in meanwhile: only that comes from here on,
    /// so what was passed over above does not come along. A row opened, or a start from the top,
    /// ends it.
    back: bool,
    /// Every item it ever had, by key, in the list's order: one that left and is back is not new and
    /// stands where it was.
    known: Vec<String>,
    /// Those that came in meanwhile and left before they were on screen: new again when they are back.
    left_unseen: BTreeSet<String>,
    /// What was done, newest last.
    done: Vec<InboxRunUndo>,
    /// Where the reader was before they opened a done item to look at it; `None` while none is.
    looked_from: Option<LookedFrom>,
}

#[derive(Clone, Debug, PartialEq)]
struct LookedFrom {
    phase: InboxRunPhase,
    current: Option<InboxStepId>,
    back: bool,
}

impl LookedFrom {
    fn is_at(&self, key: &str) -> bool {
        self.current.as_ref().is_some_and(|on| on.0 == key)
    }
}

fn entry_key(project: &InboxProject, row: &Value) -> String {
    let text = |name: &str| row[name].as_str().unwrap_or_default().to_string();
    format!("{}:{}:{}", project.key(), text("sessionId"), text("id"))
}

fn things(count: usize) -> String {
    format!("{count} {}", if count == 1 { "thing" } else { "things" })
}

impl InboxRun {
    /// The main Catch up over what `list` shows.
    pub fn new(list: &InboxList) -> Self {
        Self::over(list, InboxRunKind::Main, None)
    }

    /// A run over what `list` shows, of one project (its key) with `within`. One thing to go
    /// through opens right away, and so does what is finished.
    pub fn over(list: &InboxList, kind: InboxRunKind, within: Option<String>) -> Self {
        let mut run = Self {
            phase: InboxRunPhase::Start,
            kind,
            within,
            projects: Vec::new(),
            entries: Vec::new(),
            off: BTreeSet::new(),
            only: None,
            folded: BTreeSet::new(),
            open_before: Vec::new(),
            current: None,
            back: false,
            known: Vec::new(),
            left_unseen: BTreeSet::new(),
            done: Vec::new(),
            looked_from: None,
        };
        run.sync(list);
        let finished = kind == InboxRunKind::Finished && !run.entries.is_empty();
        if run.entries.len() == 1 || finished {
            run.begin(None);
        }
        run
    }

    /// Whether this Catch up goes through the row at all.
    fn goes_through(&self, row: &Value) -> bool {
        let finished = InboxPart::of(row) == InboxPart::Finished;
        row["kind"] != "savedAnswer" && finished == (self.kind == InboxRunKind::Finished)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Takes in the list as it is now. What is read stays in place: a new item stands first among
    /// its kind in its project, one answered somewhere else leaves, and one whose answer did not go
    /// through is open again. A finished run goes on with what came in (CDXC:Coordinators
    /// 2026-12-26, W1083, in gx-chat-core `inbox_catch_up/arrivals.rs`).
    pub fn sync(&mut self, list: &InboxList) {
        let going = self.phase != InboxRunPhase::Start;
        let mut listed: BTreeSet<String> = BTreeSet::new();
        let mut last = None;
        let mut came: Vec<InboxRunEntry> = Vec::new();
        let known: HashSet<String> = self.known.iter().cloned().collect();
        for project in list.shown() {
            let key = project.key();
            let left_out = (self.within.as_ref()).is_some_and(|within| *within != key);
            let rows: Vec<&Value> = (project.rows())
                .filter(|row| self.goes_through(row))
                .collect();
            if left_out || rows.is_empty() {
                continue;
            }
            let at = match self.projects.iter().position(|own| own.key == key) {
                Some(at) => at,
                None => {
                    let at = last.map_or(0, |last: usize| last + 1);
                    self.projects.insert(
                        at,
                        InboxRunProject {
                            key: key.clone(),
                            machine: project.machine.clone(),
                            project_id: project.project_id.clone(),
                            name: String::new(),
                            computer: None,
                        },
                    );
                    at
                }
            };
            self.projects[at].name = project.name.clone();
            self.projects[at].computer = project.computer.clone();
            last = Some(at);
            for row in rows {
                let id = entry_key(project, row);
                listed.insert(id.clone());
                match self.entries.iter_mut().find(|entry| entry.key == id) {
                    Some(entry) => {
                        entry.row = row.clone();
                        entry.part = InboxPart::of(row);
                        entry.gone = false;
                        entry.returning = false;
                        if entry.mark.is_some_and(InboxMark::settles) && !entry.leaving {
                            entry.mark = None;
                        }
                    }
                    None => came.push(InboxRunEntry {
                        fresh: going && (self.left_unseen.remove(&id) || !known.contains(&id)),
                        key: id,
                        project: key.clone(),
                        part: InboxPart::of(row),
                        urgent: row["urgent"] == true,
                        row: row.clone(),
                        mark: None,
                        gone: false,
                        leaving: false,
                        returning: false,
                    }),
                }
            }
        }
        if !came.is_empty() {
            let new = (came.iter())
                .filter(|entry| !known.contains(&entry.key))
                .map(|entry| entry.key.clone());
            let new: Vec<String> = new.collect();
            let at = if going { 0 } else { self.known.len() };
            self.known.splice(at..at, new);
            self.entries.extend(came);
            // One that was gone for a moment is back where it was: on top it would be above the
            // reader, who never saw it.
            let places: HashMap<&str, usize> = (self.known.iter().enumerate())
                .map(|(place, key)| (key.as_str(), place))
                .collect();
            (self.entries).sort_by_key(|entry| places.get(entry.key.as_str()).copied());
        }
        self.entries.retain_mut(|entry| {
            // A computer that dropped off for a moment has answered nothing: its items wait here.
            let away = (self.projects.iter()).any(|project| {
                project.key == entry.project && list.away.contains(&project.machine)
            });
            if listed.contains(&entry.key) || entry.returning || away {
                return true;
            }
            entry.leaving = false;
            if entry.mark.is_some_and(InboxMark::settles) {
                return true;
            }
            entry.mark = None;
            entry.gone = true;
            if entry.fresh {
                self.left_unseen.insert(entry.key.clone());
            }
            self.current.as_ref().is_some_and(|on| on.0 == entry.key)
                || (self.looked_from.as_ref()).is_some_and(|from| from.is_at(&entry.key))
        });
        // The done one being looked at is open again: Restore, or an answer that did not go through.
        if self.looked_from.is_some() && self.step().is_some_and(|step| Self::can_open(step.entry))
        {
            self.looked_from = None;
        }
        let projects = std::mem::take(&mut self.projects);
        self.projects = projects
            .into_iter()
            .filter(|project| {
                self.entries
                    .iter()
                    .any(|entry| entry.project == project.key)
            })
            .collect();
        // Everything was answered elsewhere before Start was pressed.
        if self.phase == InboxRunPhase::Start && self.entries.is_empty() {
            self.phase = InboxRunPhase::End;
        }
        self.leave_end();
    }

    /// A finished run goes on with what came in.
    fn leave_end(&mut self) {
        if self.phase != InboxRunPhase::End {
            return;
        }
        let new = self.came_in().into_iter().next();
        if new.is_some() {
            self.back = true;
            self.go_to(new);
        }
    }

    /// What came in while the run was on and was not beside the list yet, from the top.
    fn came_in(&self) -> Vec<InboxStepId> {
        (self.steps().into_iter())
            .filter(|step| step.entry.fresh && self.is_left(step.entry))
            .filter(|step| !self.is_folded_away(step.entry))
            .map(|step| step.id)
            .collect()
    }

    /// The key of the section the entry stands in ([`Self::places`]).
    pub fn section_of(&self, entry: &InboxRunEntry) -> &str {
        let left_out = self.is_off(&entry.project);
        if entry.urgent && self.entries.len() > 1 && !left_out {
            InboxRunGroup::Urgent.key()
        } else if entry.part == InboxPart::Suggestion && !left_out {
            InboxRunGroup::Suggestions.key()
        } else {
            self.project(&entry.project)
                .map_or("", |project| InboxRunGroup::Project(project).key())
        }
    }

    pub fn is_folded(&self, section: &str) -> bool {
        self.folded.contains(section)
    }

    fn is_folded_away(&self, entry: &InboxRunEntry) -> bool {
        !self.folded.is_empty() && self.is_folded(self.section_of(entry))
    }

    /// How many of those still to go through are in folded sections.
    fn left_folded(&self) -> usize {
        (self.entries.iter())
            .filter(|entry| self.is_left(entry) && self.is_folded_away(entry))
            .count()
    }

    /// Whether all that is left is in folded sections, which the end offers to open.
    pub fn waits_folded(&self) -> bool {
        let left = self.left();
        left > 0 && self.left_folded() == left
    }

    /// A section's chevron. The item on screen stays, also when its own section folds.
    pub fn toggle_fold(&mut self, section: &str) {
        if !self.folded.remove(section) {
            self.folded.insert(section.to_string());
        }
    }

    /// The button for all of them, which works as the sidebar's (`fold_all.rs`).
    pub fn toggle_fold_all(&mut self) {
        let sections = self.fold_names();
        crate::toggle_fold_all(&mut self.folded, sections, &mut self.open_before);
    }

    pub fn any_section_open(&self) -> bool {
        self.fold_names()
            .iter()
            .any(|section| !self.is_folded(section))
    }

    /// The sections that have a chevron: one that is done or left out is a line of its own.
    fn fold_names(&self) -> Vec<String> {
        (self.sections().iter())
            .filter(|section| self.section_state(section) == InboxSectionState::Open)
            .map(|section| section.group.key().to_string())
            .collect()
    }

    pub fn projects(&self) -> &[InboxRunProject] {
        &self.projects
    }

    pub fn project(&self, key: &str) -> Option<&InboxRunProject> {
        self.projects.iter().find(|project| project.key == key)
    }

    pub fn entry(&self, key: &str) -> Option<&InboxRunEntry> {
        self.entries.iter().find(|entry| entry.key == key)
    }

    /// The chat an entry came from.
    pub fn session(&self, entry: &InboxRunEntry) -> Option<SessionKey> {
        let project = self.project(&entry.project)?;
        Some(SessionKey {
            machine: project.machine.clone(),
            project_id: project.project_id.clone(),
            session_id: entry.row["sessionId"].as_str()?.to_string(),
        })
    }

    /// The list as it stands beside the item: Urgent, the projects in the sidebar's order, then the
    /// suggestions.
    pub fn sections(&self) -> Vec<InboxRunSection<'_>> {
        self.sections_at(&self.places())
    }

    /// The sections by the places of what is in them, good for as long as nothing in the run
    /// changes.
    pub fn places(&self) -> InboxRunPlaces {
        // A project left out takes its urgent items and suggestions with it, under its own row.
        let several = self.entries.len() > 1;
        let of: HashMap<&str, usize> = (self.projects.iter().enumerate())
            .map(|(at, project)| (project.key.as_str(), at))
            .collect();
        let mut stopped = Vec::new();
        let mut own = vec![Vec::new(); self.projects.len()];
        let mut suggested = vec![Vec::new(); self.projects.len()];
        for (at, entry) in self.entries.iter().enumerate() {
            let off = self.is_off(&entry.project);
            if entry.urgent && several && !off {
                stopped.push(at);
            } else if let Some(project) = of.get(entry.project.as_str()) {
                let suggestion = entry.part == InboxPart::Suggestion && !off;
                let list = if suggestion { &mut suggested } else { &mut own };
                list[*project].push(at);
            }
        }
        stopped.sort_by_key(|at| crate::inbox_list::secrets_first(&self.entries[*at].row));
        for entries in &mut own {
            entries.sort_by_key(|at| self.entries[*at].part.rank());
        }
        let mut suggested = suggested.concat();
        suggested.sort_by_key(|at| crate::inbox_list::suggestion_order(&self.entries[*at].row));
        let own = own.into_iter().enumerate();
        let sections = std::iter::once((Head::Urgent, stopped))
            .chain(own.map(|(at, entries)| (Head::Project(at), entries)))
            .chain([(Head::Suggestions, suggested)])
            .filter(|(_, entries)| !entries.is_empty());
        InboxRunPlaces(sections.collect())
    }

    /// The sections of `places`, which are this run's as it is now.
    pub fn sections_at(&self, places: &InboxRunPlaces) -> Vec<InboxRunSection<'_>> {
        (places.0.iter())
            .map(|(head, entries)| InboxRunSection {
                group: match head {
                    Head::Urgent => InboxRunGroup::Urgent,
                    Head::Project(at) => InboxRunGroup::Project(&self.projects[*at]),
                    Head::Suggestions => InboxRunGroup::Suggestions,
                },
                entries: entries.iter().map(|at| &self.entries[*at]).collect(),
            })
            .collect()
    }

    pub fn entry_at(&self, place: usize) -> Option<&InboxRunEntry> {
        self.entries.get(place)
    }

    pub fn section_state(&self, section: &InboxRunSection<'_>) -> InboxSectionState {
        if (section.group.project()).is_some_and(|project| self.off.contains(&project.key)) {
            return InboxSectionState::Skipped;
        }
        if section.entries.iter().any(|entry| entry.mark.is_none()) {
            return InboxSectionState::Open;
        }
        let later = (section.entries.iter())
            .filter(|entry| entry.mark == Some(InboxMark::Later))
            .count();
        InboxSectionState::Done(if later == 0 {
            "Done".to_string()
        } else if later == section.entries.len() {
            "Skipped".to_string()
        } else {
            format!("{later} skipped")
        })
    }

    pub fn is_off(&self, project: &str) -> bool {
        self.off.contains(project)
    }

    /// Whether the run goes through this entry at all.
    pub fn in_scope(&self, entry: &InboxRunEntry) -> bool {
        !self.off.contains(&entry.project) && self.only.is_none_or(|only| only == entry.part)
    }

    fn is_left(&self, entry: &InboxRunEntry) -> bool {
        entry.mark.is_none() && !entry.gone && self.in_scope(entry)
    }

    /// How many are still to go through.
    pub fn left(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| self.is_left(entry))
            .count()
    }

    fn projects_left(&self) -> Vec<&InboxRunProject> {
        self.projects
            .iter()
            .filter(|project| {
                self.entries
                    .iter()
                    .any(|entry| entry.project == project.key && self.is_left(entry))
            })
            .collect()
    }

    fn steps(&self) -> Vec<InboxRunStep<'_>> {
        (self.sections().into_iter())
            .flat_map(|section| {
                let urgent = section.group == InboxRunGroup::Urgent;
                (section.entries.into_iter()).map(move |entry| InboxRunStep {
                    id: InboxStepId(entry.key.clone()),
                    entry,
                    urgent,
                })
            })
            .collect()
    }

    /// How many cards are still to come after the one on screen.
    pub fn to_come(&self) -> usize {
        match self.phase {
            // What waits above does not come by itself.
            InboxRunPhase::End => 0,
            _ => {
                let mut next = self.below();
                // What came in above follows at the end of the list.
                for new in self.came_in() {
                    if !next.contains(&new) {
                        next.push(new);
                    }
                }
                next.len()
            }
        }
    }

    /// The steps still left below the one on screen.
    fn below(&self) -> Vec<InboxStepId> {
        (self.after().into_iter())
            .filter(|step| self.comes(step.entry))
            .map(|step| step.id)
            .collect()
    }

    /// Whether the run goes on to `entry` by itself once it is there.
    fn comes(&self, entry: &InboxRunEntry) -> bool {
        self.is_left(entry) && !self.is_folded_away(entry) && (!self.back || entry.fresh)
    }

    /// Every step below the one on screen, all of them without one. Where the reader is is no part
    /// of it, also when it was only put off.
    fn after(&self) -> Vec<InboxRunStep<'_>> {
        let mut steps = self.steps();
        let on = match &self.looked_from {
            Some(from) => &from.current,
            None => &self.current,
        };
        let here = (steps.iter()).position(|step| on.as_ref() == Some(&step.id));
        steps.split_off(here.map_or(0, |at| at + 1))
    }

    /// What is beside the list.
    pub fn step(&self) -> Option<InboxRunStep<'_>> {
        let id = self.current.clone()?;
        let entry = self.entry(&id.0)?;
        Some(InboxRunStep {
            urgent: entry.urgent && self.entries.len() > 1,
            id,
            entry,
        })
    }

    /// The one project this run is filtered to, if any.
    pub fn within(&self) -> Option<&str> {
        self.within.as_deref()
    }

    pub fn current(&self) -> Option<&InboxStepId> {
        self.current.as_ref()
    }

    fn is_current(&self, key: &str) -> bool {
        self.current.as_ref().is_some_and(|on| on.0 == key)
    }

    /// The item beside the list was answered, or taken back, somewhere else.
    pub fn answered_elsewhere(&self) -> bool {
        self.step().is_some_and(|step| step.entry.gone)
    }

    /// Whether what is shown can be answered: an item is only opened again after Later.
    fn can_open(entry: &InboxRunEntry) -> bool {
        !entry.gone && !entry.mark.is_some_and(InboxMark::settles)
    }

    /// Whether pressing the entry's row, or its section's, opens something.
    pub fn opens(&self, id: &InboxStepId) -> bool {
        self.entry(&id.0).is_some_and(Self::can_open)
    }

    /// Whether the entry is done, so pressing its row shows it as it was.
    pub fn is_done(&self, id: &InboxStepId) -> bool {
        (self.entry(&id.0)).is_some_and(|entry| entry.mark.is_some_and(InboxMark::settles))
    }

    /// Whether the item beside the list is a done one that is only looked at.
    pub fn looking(&self) -> bool {
        self.looked_from.is_some()
    }

    /// Shows a done item again (CDXC:Coordinators 2026-12-26, W1073, in gx-chat-core
    /// `inbox_catch_up/looking.rs`): it stays done, and the reader keeps their place.
    pub fn look(&mut self, id: InboxStepId) {
        if !self.is_done(&id) {
            return;
        }
        if self.looked_from.is_none() {
            self.looked_from = Some(LookedFrom {
                phase: self.phase,
                current: self.current.clone(),
                back: self.back,
            });
        }
        self.phase = InboxRunPhase::Item;
        self.current = Some(id);
    }

    /// Back from a done item to where the reader was.
    pub fn look_back(&mut self) {
        let Some(from) = self.looked_from.take() else {
            return;
        };
        self.phase = from.phase;
        self.current = from.current;
        self.back = from.back;
        self.leave_end();
        self.forget_gone();
    }

    /// Makes a done item open again, or one kept for later one that is still to come. Whether the
    /// computer has to be told. The reader stays where they are, or on the item when they were
    /// looking at it.
    pub fn restore(&mut self, key: &str) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.key == key) else {
            return false;
        };
        let Some(mark) = entry.mark.take() else {
            return false;
        };
        entry.returning = mark.settles();
        if self.is_current(key) {
            self.looked_from = None;
            self.back = false;
        }
        // Undo has nothing left to take back of it.
        self.done.retain_mut(|done| {
            let several = done.before.marks.len() != 1;
            done.before.marks.retain(|(own, _)| own != key);
            several || !done.before.marks.is_empty()
        });
        mark.settles()
    }

    /// What was pressed for a done item, while the run remembers it ("Sent: One page").
    pub fn done_as(&self, key: &str) -> Option<&str> {
        (self.done.iter().rev())
            .find(|done| done.before.marks.iter().any(|(own, _)| own == key))
            .map(|done| done.what.as_str())
    }

    /// The computer did not make it open again.
    pub fn restore_failed(&mut self, key: &str, mark: InboxMark) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.key == key) {
            entry.returning = false;
            if entry.mark.is_none() {
                entry.mark = Some(mark);
            }
        }
        if self.is_current(key) {
            self.advance();
        }
    }

    /// A project ticked or unticked at the start.
    pub fn toggle_project(&mut self, key: &str) {
        if !self.off.remove(key) {
            self.off.insert(key.to_string());
        }
    }

    /// Start, or one part of it alone.
    pub fn begin(&mut self, only: Option<InboxPart>) {
        self.only = only;
        self.current = None;
        self.looked_from = None;
        self.back = false;
        self.advance();
    }

    /// The end's Go on: whatever is left, in every part.
    pub fn go_on(&mut self) {
        self.only = None;
        self.looked_from = None;
        self.back = false;
        if self.waits_folded() {
            self.folded.clear();
        }
        self.advance();
    }

    /// Opens the item of a row, wherever it is.
    pub fn open(&mut self, id: InboxStepId) {
        if !self.opens(&id) {
            return;
        }
        for entry in &mut self.entries {
            if entry.key != id.0 {
                continue;
            }
            if entry.mark == Some(InboxMark::Later) {
                entry.mark = None;
            }
            entry.fresh = false;
            self.off.remove(&entry.project);
            if self.only.is_some_and(|only| only != entry.part) {
                self.only = None;
            }
        }
        self.phase = InboxRunPhase::Item;
        self.back = false;
        self.looked_from = None;
        self.current = Some(id);
        self.forget_gone();
    }

    /// Goes on to the next thing that is left below where the reader is, then to what came in
    /// above meanwhile; from the top at the start and from the end.
    pub fn advance(&mut self) {
        let after = self.after_ids();
        self.advance_along(after);
    }

    fn after_ids(&self) -> Vec<InboxStepId> {
        self.after().into_iter().map(|step| step.id).collect()
    }

    /// The same with what was below the reader on screen, for a press that moves rows in the list:
    /// the next one is always the one they saw there.
    fn advance_along(&mut self, after: Vec<InboxStepId>) {
        let here = (self.step())
            .filter(|step| self.is_left(step.entry))
            .map(|step| step.id);
        let mut next = here.or_else(|| {
            (after.into_iter()).find(|id| self.entry(&id.0).is_some_and(|entry| self.comes(entry)))
        });
        if next.is_none() {
            next = self.came_in().into_iter().next();
            self.back |= next.is_some();
        }
        self.go_to(next);
    }

    fn go_to(&mut self, next: Option<InboxStepId>) {
        self.phase = if next.is_some() {
            InboxRunPhase::Item
        } else {
            InboxRunPhase::End
        };
        for entry in &mut self.entries {
            entry.fresh &= next.as_ref().is_none_or(|next| next.0 != entry.key);
        }
        self.current = next;
        self.looked_from = None;
        self.forget_gone();
    }

    /// An item answered elsewhere leaves the list once the reader has moved on.
    fn forget_gone(&mut self) {
        let (on, from) = (self.current.clone(), self.looked_from.clone());
        self.entries.retain(|entry| {
            !entry.gone
                || on.as_ref().is_some_and(|on| on.0 == entry.key)
                || from.as_ref().is_some_and(|from| from.is_at(&entry.key))
        });
    }

    fn before(&self, keys: &[String]) -> Before {
        Before {
            marks: self
                .entries
                .iter()
                .filter(|entry| keys.contains(&entry.key))
                .map(|entry| (entry.key.clone(), entry.mark))
                .collect(),
            phase: self.phase,
            current: self.current.clone(),
            off: self.off.clone(),
            only: self.only,
            back: self.back,
            fresh: (self.entries.iter().filter(|entry| entry.fresh))
                .map(|entry| entry.key.clone())
                .collect(),
        }
    }

    /// The items with a Live page that come after the one on screen, in the order [`Self::take`]
    /// goes on to them; before the start, from the first on.
    pub fn pages_to_come(&self, most: usize) -> Vec<InboxRunEntry> {
        /// So many items are looked through for them.
        const FAR: usize = 8;
        let mut run = self.clone();
        // A done item that is only looked at is not where the run goes on from.
        let mut on_screen = !run.looking();
        run.look_back();
        if run.phase == InboxRunPhase::Start {
            on_screen = false;
            run.begin(None);
        }
        let mut pages = Vec::new();
        for _ in 0..FAR {
            if pages.len() >= most || run.phase != InboxRunPhase::Item {
                break;
            }
            let Some(on) = run.current.clone() else { break };
            let Some(entry) = run.entries.iter_mut().find(|entry| entry.key == on.0) else {
                break;
            };
            if !std::mem::take(&mut on_screen) && entry.row["page"].is_object() {
                pages.push(entry.clone());
            }
            entry.mark = entry.mark.or(Some(InboxMark::Later));
            run.advance();
        }
        pages
    }

    /// The pages a run over `list` starts with.
    pub fn first_pages(list: &InboxList, most: usize) -> (Self, Vec<InboxRunEntry>) {
        let mut run = Self::new(list);
        run.phase = InboxRunPhase::Start;
        let pages = run.pages_to_come(most);
        (run, pages)
    }

    /// What is shown, while a press on it is for something.
    pub fn taken(&self) -> Option<&InboxRunEntry> {
        self.step()
            .map(|step| step.entry)
            .filter(|entry| Self::can_open(entry))
    }

    /// Marks what is shown and goes on. `label` is what was pressed ("Allow", "Later"); `sent`
    /// names what the host sends for it.
    pub fn take(&mut self, mark: InboxMark, label: &str, sent: Option<String>) {
        let taken = self.taken().map(|entry| entry.key.clone());
        self.take_each(taken.into_iter().collect(), mark, label, sent);
    }

    /// What Clear all takes: everything finished that is still to go through, the one on screen with
    /// it.
    pub fn clearable(&self) -> Vec<&InboxRunEntry> {
        if self.kind != InboxRunKind::Finished {
            return Vec::new();
        }
        (self.entries.iter())
            .filter(|entry| Self::can_open(entry) && entry.row["read"].is_object())
            .filter(|entry| self.in_scope(entry))
            .filter(|entry| entry.mark.is_none() || self.is_current(&entry.key))
            .collect()
    }

    /// Clear all: everything left is seen at once, behind one Undo.
    pub fn clear(&mut self, label: &str, sent: Option<String>) {
        self.look_back();
        let keys = (self.clearable().iter())
            .map(|entry| entry.key.clone())
            .collect();
        self.take_each(keys, InboxMark::Read, label, sent);
    }

    fn take_each(&mut self, keys: Vec<String>, mark: InboxMark, label: &str, sent: Option<String>) {
        let title = match keys.as_slice() {
            [] => return,
            [only] => {
                let title = self
                    .entry(only)
                    .and_then(|entry| entry.row["title"].as_str());
                title.unwrap_or_default().to_string()
            }
            several => format!("{} finished", several.len()),
        };
        let before = self.before(&keys);
        for entry in &mut self.entries {
            if keys.contains(&entry.key) {
                entry.mark = Some(mark);
            }
        }
        self.done.push(InboxRunUndo {
            what: label.to_string(),
            title,
            sent,
            mark: Some(mark),
            over: false,
            before,
        });
        self.advance();
    }

    /// Leaves a project out of the rest of the run.
    pub fn skip(&mut self, project: &str) {
        let Some(name) = self.project(project).map(|project| project.name.clone()) else {
            return;
        };
        let before = self.before(&[]);
        // Its suggestions move up under its own row now, and the reader would move up with the one
        // on screen.
        let after = self.after_ids();
        self.off.insert(project.to_string());
        self.done.push(InboxRunUndo {
            what: "Skipped".to_string(),
            title: name,
            sent: None,
            mark: None,
            over: false,
            before,
        });
        let here = self
            .step()
            .is_some_and(|step| step.entry.project == project);
        if here {
            self.advance_along(after);
        }
    }

    /// A skipped project's row pressed: it is back in the run, which goes on with it from the end.
    pub fn unskip(&mut self, project: &str) {
        self.off.remove(project);
        self.folded.remove(project);
        if self.phase != InboxRunPhase::End {
            return;
        }
        let first = (self.steps().into_iter())
            .find(|step| step.entry.project == project && self.is_left(step.entry))
            .map(|step| step.id);
        if first.is_some() {
            self.go_to(first);
        }
    }

    /// The project Skip leaves out from here, when another one is left to go on with.
    pub fn can_skip(&self) -> Option<&InboxRunProject> {
        let step = self.step()?;
        if step.urgent || self.looking() || self.answered_elsewhere() {
            return None;
        }
        let project = self.project(&step.entry.project)?;
        (self.projects_left().len() > 1).then_some(project)
    }

    /// The answers to a page of the run were taken back to change them: a step like the others, whose
    /// Undo puts them back ([`Self::puts_back`]). `false` when the run does not have the page.
    pub fn page_taken_back(&mut self, page_id: &str, what: &str, title: &str) -> bool {
        if self.page_entry(page_id).is_none() {
            return false;
        }
        let before = self.before(&[]);
        self.done.push(InboxRunUndo {
            what: what.to_string(),
            title: title.to_string(),
            sent: Some(format!("{PUT_BACK}{page_id}")),
            mark: None,
            over: false,
            before,
        });
        true
    }

    /// The page whose answers an Undo has to put back, from what [`Self::undo`] gave.
    pub fn puts_back(sent: &str) -> Option<&str> {
        sent.strip_prefix(PUT_BACK)
    }

    /// The run's item that is the page `page_id`.
    pub fn page_entry(&self, page_id: &str) -> Option<&InboxRunEntry> {
        (self.entries.iter()).find(|entry| entry.row["page"]["pageId"] == page_id)
    }

    /// The page an Undo has to take back before it goes out, from what [`Self::undo`] gave.
    pub fn page_waits(sent: &str) -> Option<&str> {
        sent.strip_prefix(PAGE_WAITS)
    }

    /// A Live page was sent, or a change to it was asked for. It `waits` behind its Undo when it
    /// was sent from here; said again without, it is on its way.
    pub fn page_sent(&mut self, page_id: &str, waits: bool) {
        let sent = format!("{PAGE_WAITS}{page_id}");
        if !waits {
            self.undo_over(&sent, false);
        }
        self.done.retain(|done| {
            (done.sent.as_deref()).is_none_or(|sent| Self::puts_back(sent) != Some(page_id))
        });
        let on = self.current.clone();
        // With the item itself, so its notice goes when the answer is taken back ([`Self::restore`]).
        let keys: Vec<String> = on.iter().map(|on| on.0.clone()).collect();
        let before = self.before(&keys);
        let mut here = None;
        for entry in &mut self.entries {
            if entry.row["page"]["pageId"] != page_id || !Self::can_open(entry) {
                continue;
            }
            if on.as_ref().is_some_and(|on| on.0 == entry.key) {
                here = entry.row["title"].as_str().map(str::to_string);
            }
            entry.mark = Some(if entry.part == InboxPart::Finished {
                InboxMark::Read
            } else {
                InboxMark::Answered
            });
            entry.leaving = true;
        }
        if let Some(title) = here {
            self.done.push(InboxRunUndo {
                what: "Sent".to_string(),
                title,
                sent: waits.then_some(sent),
                mark: None,
                over: !waits,
                before,
            });
            self.advance();
        }
    }

    /// The page was sent, but as it was before, so nothing went out: its "Sent" goes.
    pub fn page_unchanged(&mut self, page_id: &str) {
        let of_page = |key: &String| {
            (self.entry(key)).is_some_and(|entry| entry.row["page"]["pageId"] == page_id)
        };
        let keep: Vec<bool> = (self.done.iter())
            .map(|done| !(done.over && done.before.marks.iter().any(|(key, _)| of_page(key))))
            .collect();
        let mut keep = keep.into_iter();
        self.done.retain(|_| keep.next().unwrap_or(true));
    }

    /// A secret request was saved or declined from here: for good, so it has no Undo. The list can
    /// have dropped it before this was known, and the reader can have gone on with Later.
    pub fn secret_settled(&mut self, key: &str) {
        let here = self.is_current(key);
        let before = self.before(&[]);
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.key == key && !entry.mark.is_some_and(InboxMark::settles))
        else {
            return;
        };
        entry.mark = Some(InboxMark::Answered);
        entry.gone = false;
        entry.leaving = true;
        let title = entry.row["title"].as_str().unwrap_or_default().to_string();
        if here {
            self.note_sent("Answered", title, before);
            self.advance();
        }
    }

    /// It did not go through after all, or was taken back.
    pub fn page_not_sent(&mut self, page_id: &str) {
        self.undo_failed(&format!("{PAGE_WAITS}{page_id}"));
        for entry in &mut self.entries {
            if entry.row["page"]["pageId"] == page_id && entry.leaving {
                entry.mark = None;
                entry.leaving = false;
            }
        }
    }

    /// Something that went at once, for good.
    fn note_sent(&mut self, what: &str, title: String, before: Before) {
        self.done.push(InboxRunUndo {
            what: what.to_string(),
            title,
            sent: None,
            mark: None,
            over: true,
            before,
        });
    }

    /// The newest thing done.
    pub fn last_done(&self) -> Option<&InboxRunUndo> {
        self.done.last()
    }

    /// The newest thing done, when it can be taken back.
    pub fn undoable(&self) -> Option<&InboxRunUndo> {
        self.done.last().filter(|done| !done.over)
    }

    /// What was sent as `sent` is past its Undo. Seen, Snooze and Dismiss can still be taken back
    /// where the computer can bring the item back (`restores`).
    pub fn undo_over(&mut self, sent: &str, restores: bool) {
        for done in &mut self.done {
            if done.sent.as_deref() == Some(sent)
                && !(restores
                    && matches!(
                        done.mark,
                        Some(InboxMark::Read | InboxMark::Snoozed | InboxMark::NotNeeded)
                    ))
            {
                done.over = true;
            }
        }
    }

    /// `sent` did not go through: its item is open again and there is nothing to take back.
    pub fn undo_failed(&mut self, sent: &str) {
        self.done.retain(|done| done.sent.as_deref() != Some(sent));
    }

    /// Takes the newest thing back, and gives what the host has to take back with it. The one
    /// before it is offered next; when that one is past taking back, nothing is.
    pub fn undo(&mut self) -> Option<String> {
        let undo = self.done.pop_if(|done| !done.over)?;
        if self.done.last().is_some_and(|before| before.over) {
            self.done.clear();
        }
        for entry in &mut self.entries {
            if let Some((_, mark)) = undo.before.marks.iter().find(|(key, _)| *key == entry.key) {
                entry.mark = *mark;
                entry.returning = undo.sent.is_some();
            }
            entry.fresh |= undo.before.fresh.contains(&entry.key);
        }
        self.look_back();
        let here = (self.phase, self.current.take());
        self.phase = undo.before.phase;
        self.off = undo.before.off;
        self.only = undo.before.only;
        self.back = undo.before.back;
        self.current = undo.before.current;
        // What was shown then may have been answered elsewhere since.
        if self.phase == InboxRunPhase::Item && self.step().is_none() {
            (self.phase, self.current) = here;
        }
        undo.sent
    }

    /// The Undo of what was sent has been answered: the next list has everything again.
    pub fn undo_landed(&mut self) {
        for entry in &mut self.entries {
            entry.returning = false;
        }
    }

    /// How far the run is, from 0 to 1.
    pub fn progress(&self) -> f32 {
        let all = self
            .entries
            .iter()
            .filter(|entry| !entry.gone && (entry.mark.is_some() || self.in_scope(entry)))
            .count();
        let done = self
            .entries
            .iter()
            .filter(|entry| entry.mark.is_some())
            .count();
        if all == 0 {
            0.0
        } else {
            done as f32 / all as f32
        }
    }

    /// "22 things in 4 projects", "3 things in Cake orders".
    pub fn start_title(&self) -> String {
        let projects = self.projects_left();
        let things = things(self.left());
        match projects.as_slice() {
            [] => things,
            [only] => format!("{things} in {}", only.name),
            several => format!("{things} in {} projects", several.len()),
        }
    }

    /// What comes first, under the title.
    pub fn start_line(&self) -> String {
        if self.left() == 0 {
            return "Tick a project to go through it.".to_string();
        }
        let urgent = self
            .entries
            .iter()
            .filter(|entry| entry.urgent && self.is_left(entry))
            .count();
        let suggested = (self.entries.iter()).any(|entry| {
            entry.part == InboxPart::Suggestion && !entry.urgent && self.is_left(entry)
        });
        let last = if suggested { ", suggestions last" } else { "" };
        match (urgent, self.projects_left().len() > 1) {
            (0, true) if suggested => "Project by project, suggestions last.".to_string(),
            (0, true) => "Project by project, from the top of the list.".to_string(),
            (0, false) => format!("In the list\u{2019}s order{last}."),
            (urgent, many) => {
                let waits = match urgent {
                    1 => "agent that waits".to_string(),
                    count => format!("{count} agents that wait"),
                };
                let rest = if many {
                    "project by project"
                } else {
                    "in the list\u{2019}s order"
                };
                format!("First the {waits} for you, then {rest}{last}.")
            }
        }
    }

    /// The parts with something in them and how much, when there is more than one to choose from.
    pub fn parts(&self) -> Vec<(InboxPart, usize)> {
        let parts: Vec<(InboxPart, usize)> = InboxPart::ALL
            .into_iter()
            .map(|part| {
                let count = self
                    .entries
                    .iter()
                    .filter(|entry| {
                        entry.part == part
                            && entry.mark.is_none()
                            && !entry.gone
                            && !self.off.contains(&entry.project)
                    })
                    .count();
                (part, count)
            })
            .filter(|(_, count)| *count > 0)
            .collect();
        if parts.len() > 1 {
            parts
        } else {
            Vec::new()
        }
    }

    pub fn tally(&self) -> InboxTally {
        let mut tally = InboxTally::default();
        for entry in &self.entries {
            match entry.mark {
                Some(InboxMark::Answered) => tally.answered += 1,
                Some(InboxMark::Approved) => tally.approved += 1,
                Some(InboxMark::Read) => tally.read += 1,
                Some(InboxMark::Snoozed) => tally.snoozed += 1,
                Some(InboxMark::NotNeeded) => tally.not_needed += 1,
                Some(InboxMark::Later) => tally.later += 1,
                None if self.off.contains(&entry.project) && !entry.gone => tally.skipped += 1,
                None => {}
            }
        }
        tally
    }

    /// What the run did not go through and nobody put off.
    pub fn rest(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| {
                entry.mark.is_none() && !entry.gone && !self.off.contains(&entry.project)
            })
            .count()
    }

    /// Whether opening something further down left things above it.
    pub fn passed_over(&self) -> bool {
        (self.entries.iter()).any(|entry| self.is_left(entry))
    }

    /// The end's title, what was done, and what stays.
    pub fn end_words(&self) -> (String, String, String) {
        let tally = self.tally();
        let (stays, rest) = (tally.later + tally.skipped, self.rest());
        let (above, folded) = (self.passed_over(), self.left_folded());
        let title = match self.only {
            _ if above => "That\u{2019}s the end of the list",
            Some(_) if rest > 0 => "That part is done",
            _ if stays > 0 => "That was everything",
            _ => "All caught up",
        };
        let done = [
            (tally.answered, "answered"),
            (tally.approved, "approved"),
            (tally.read, "seen"),
            (tally.snoozed, "snoozed"),
            (tally.not_needed, "discarded"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, word)| format!("{count} {word}"))
        .collect::<Vec<_>>()
        .join(", ");
        let stay = |count: usize| if count == 1 { "stays" } else { "stay" };
        let kept = match (rest, stays) {
            (0, 0) => String::new(),
            (0, stays) => format!("{stays} {} in your Inbox, skipped", stay(stays)),
            (1, _) if folded == 1 => "1 more waits in a folded section".to_string(),
            (rest, _) if folded == rest => format!("{rest} more wait in folded sections"),
            (rest, _) if folded > 0 => {
                format!("{rest} more wait, {folded} of them in folded sections")
            }
            (1, _) if above => "1 more waits above".to_string(),
            (rest, _) if above => format!("{rest} more wait above"),
            (1, _) => "1 more waits in your Inbox".to_string(),
            (rest, _) => format!("{rest} more wait in your Inbox"),
        };
        (title.to_string(), done, kept)
    }
}
