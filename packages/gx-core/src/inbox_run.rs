//! Catch up through the Inbox of every project: which item comes next, what is skipped, put off or
//! done, what an Undo brings back, and the counts at the end. The list stays beside the item, so
//! this also says how each of its rows stands. The apps draw it and send the answers.
//!
//! CDXC:Inbox 2026-12-24 DECISION:
//! User, of Catch up on the Inbox page: "when i click catch up at the top of the whole page it takes
//! me to the first one directly i dont like this man. please let's do somethign better". On the page
//! with four ways to start they picked "Beside the list": the list moves aside and stays, a start
//! next to it says how much there is, and each item opens there. "Stopped agents first", under the
//! name Urgent, then project by project. One project's finished work is one step. Supersedes the
//! 2026-12-23 tour that opened one chat after the other. A chat's own Catch up "stays as it is".
//!
//! CDXC:Inbox 2026-12-26 DECISION:
//! User (W1067), after Seen on an item opened from the middle of the list: "it took me up to review
//! the first item review. This is wrong. It should just keep me where I am and show me the next one
//! after, please." The run only ever goes down the list from where the reader is. What it passed
//! over stays there, and the end says so; Go on and Catch up start from the top.
//! SEE-ALSO: apps/desktop/src/app/native_inbox/run/ (the computer's and Ghostex web's page),
//! apps/mobile/app/src/inbox/run.ts (the phone's copy of these rules).

use std::collections::BTreeSet;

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
    Finished,
}

impl InboxPart {
    pub const ALL: [InboxPart; 4] = [
        InboxPart::Quick,
        InboxPart::Page,
        InboxPart::Review,
        InboxPart::Finished,
    ];

    pub fn of(row: &Value) -> Self {
        if row["review"].is_object() {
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
            Self::Review => "To review",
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
            Self::Finished => 2,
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

/// What is shown beside the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboxStepId {
    One(String),
    /// Everything finished in a project, as one list.
    Finished(String),
}

/// The Urgent group (no project), or a project.
pub struct InboxRunSection<'a> {
    pub project: Option<&'a InboxRunProject>,
    pub entries: Vec<&'a InboxRunEntry>,
}

/// How a section's head reads while the run is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboxSectionState {
    Open,
    Skipped,
    /// Every item has its mark; the words say so ("Done", "Later", "2 for later").
    Done(String),
}

pub struct InboxRunStep<'a> {
    pub id: InboxStepId,
    pub entries: Vec<&'a InboxRunEntry>,
    pub urgent: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Before {
    marks: Vec<(String, Option<InboxMark>)>,
    phase: InboxRunPhase,
    current: Option<InboxStepId>,
    off: BTreeSet<String>,
    only: Option<InboxPart>,
}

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
    projects: Vec<InboxRunProject>,
    entries: Vec<InboxRunEntry>,
    /// The projects unticked at the start or skipped since.
    off: BTreeSet<String>,
    only: Option<InboxPart>,
    current: Option<InboxStepId>,
    /// What was done, newest last.
    done: Vec<InboxRunUndo>,
}

fn entry_key(project: &InboxProject, row: &Value) -> String {
    let text = |name: &str| row[name].as_str().unwrap_or_default().to_string();
    format!("{}:{}:{}", project.key(), text("sessionId"), text("id"))
}

fn things(count: usize) -> String {
    format!("{count} {}", if count == 1 { "thing" } else { "things" })
}

impl InboxRun {
    /// A run over what `list` shows. One thing to go through opens right away.
    pub fn new(list: &InboxList) -> Self {
        let mut run = Self {
            phase: InboxRunPhase::Start,
            projects: Vec::new(),
            entries: Vec::new(),
            off: BTreeSet::new(),
            only: None,
            current: None,
            done: Vec::new(),
        };
        run.sync(list);
        if run.entries.len() == 1 {
            run.begin(None);
        }
        run
    }

    /// Takes in the list as it is now. What is read stays in place: a new item stands first among
    /// its kind in its project, one answered somewhere else leaves, and one whose answer did not go
    /// through is open again. A finished run goes on with what came in (CDXC:Coordinators
    /// 2026-12-26, W1083, in gx-chat-core `inbox_catch_up/arrivals.rs`).
    pub fn sync(&mut self, list: &InboxList) {
        let going = self.phase != InboxRunPhase::Start;
        let current: Vec<String> = self.current_keys();
        let mut listed: BTreeSet<String> = BTreeSet::new();
        let mut last = None;
        let mut came = Vec::new();
        for project in list.shown() {
            if !project.rows().any(|row| row["kind"] != "savedAnswer") {
                continue;
            }
            let key = project.key();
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
            for row in project.rows().filter(|row| row["kind"] != "savedAnswer") {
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
                        key: id,
                        project: key.clone(),
                        part: InboxPart::of(row),
                        urgent: row["urgent"] == true,
                        row: row.clone(),
                        mark: None,
                        gone: false,
                        fresh: going,
                        leaving: false,
                        returning: false,
                    }),
                }
            }
        }
        let at = if going { 0 } else { self.entries.len() };
        self.entries.splice(at..at, came);
        self.entries.retain_mut(|entry| {
            if listed.contains(&entry.key) || entry.returning {
                return true;
            }
            entry.leaving = false;
            if entry.mark.is_some_and(InboxMark::settles) {
                return true;
            }
            entry.mark = None;
            entry.gone = true;
            current.contains(&entry.key)
        });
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
        if self.phase == InboxRunPhase::End {
            let new = self.came_in();
            if new.is_some() {
                self.go_to(new);
            }
        }
    }

    /// The first thing that came in while the run was on and is still to be shown.
    fn came_in(&self) -> Option<InboxStepId> {
        (self.steps().iter())
            .find(|step| (step.entries.iter()).any(|entry| entry.fresh && self.is_left(entry)))
            .and_then(|step| self.left_of(step))
    }

    /// What going on to a step shows: the last one left of several finished things comes on its own.
    fn left_of(&self, step: &InboxRunStep<'_>) -> Option<InboxStepId> {
        let mut left = step.entries.iter().filter(|entry| self.is_left(entry));
        let first = left.next()?;
        Some(match left.next() {
            Some(_) => step.id.clone(),
            None if step.entries.len() == 1 => step.id.clone(),
            None => InboxStepId::One(first.key.clone()),
        })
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

    /// The list as it stands beside the item: Urgent, then the projects in the sidebar's order.
    pub fn sections(&self) -> Vec<InboxRunSection<'_>> {
        // A project left out takes its urgent items with it, under its own row.
        let urgent = |entry: &InboxRunEntry| {
            entry.urgent && self.entries.len() > 1 && !self.is_off(&entry.project)
        };
        let mut sections = Vec::new();
        let mut stopped: Vec<_> = self.entries.iter().filter(|entry| urgent(entry)).collect();
        stopped.sort_by_key(|entry| crate::inbox_list::secrets_first(&entry.row));
        if !stopped.is_empty() {
            sections.push(InboxRunSection {
                project: None,
                entries: stopped,
            });
        }
        for project in &self.projects {
            let mut entries: Vec<_> = self
                .entries
                .iter()
                .filter(|entry| entry.project == project.key && !urgent(entry))
                .collect();
            entries.sort_by_key(|entry| entry.part.rank());
            if !entries.is_empty() {
                sections.push(InboxRunSection {
                    project: Some(project),
                    entries,
                });
            }
        }
        sections
    }

    pub fn section_state(&self, section: &InboxRunSection<'_>) -> InboxSectionState {
        if section
            .project
            .is_some_and(|project| self.off.contains(&project.key))
        {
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
            "Later".to_string()
        } else {
            format!("{later} for later")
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
        let mut steps = Vec::new();
        for section in self.sections() {
            let urgent = section.project.is_none();
            let (finished, asked): (Vec<_>, Vec<_>) = section
                .entries
                .into_iter()
                .partition(|entry| entry.part == InboxPart::Finished && !urgent);
            steps.extend(asked.into_iter().map(|entry| InboxRunStep {
                id: InboxStepId::One(entry.key.clone()),
                entries: vec![entry],
                urgent,
            }));
            match (finished.as_slice(), section.project) {
                ([only], _) => steps.push(InboxRunStep {
                    id: InboxStepId::One(only.key.clone()),
                    entries: finished,
                    urgent,
                }),
                ([_, ..], Some(project)) => steps.push(InboxRunStep {
                    id: InboxStepId::Finished(project.key.clone()),
                    entries: finished,
                    urgent,
                }),
                _ => {}
            }
        }
        steps
    }

    /// How many cards are still to come after the one on screen.
    pub fn to_come(&self) -> usize {
        match self.phase {
            // What waits above does not come by itself.
            InboxRunPhase::End => 0,
            _ => {
                let below = self.below();
                // What came in above follows at the end of the list.
                let above = (self.steps().iter())
                    .filter(|step| {
                        (step.entries.iter()).any(|entry| entry.fresh && self.is_left(entry))
                    })
                    .filter_map(|step| self.left_of(step))
                    .filter(|id| !below.contains(id))
                    .count();
                below.len() + above
            }
        }
    }

    /// The steps still left below the one on screen, all of them without one. Where the reader is
    /// is no part of it, also when it was only put off.
    fn below(&self) -> Vec<InboxStepId> {
        let on = self.current_keys();
        let steps = self.steps();
        let here = (steps.iter())
            .position(|step| step.entries.iter().any(|entry| on.contains(&entry.key)));
        let mut below = Vec::new();
        // One of several finished things that was opened on its own: the next ones in its project
        // follow one by one too.
        if let (Some(at), Some(InboxStepId::One(key))) = (here, &self.current) {
            below.extend(
                (steps[at].entries.iter())
                    .skip_while(|entry| entry.key != *key)
                    .skip(1)
                    .filter(|entry| self.is_left(entry))
                    .map(|entry| InboxStepId::One(entry.key.clone())),
            );
        }
        below.extend(
            steps
                .iter()
                .skip(here.map_or(0, |at| at + 1))
                .filter_map(|step| self.left_of(step)),
        );
        below
    }

    /// What is beside the list.
    pub fn step(&self) -> Option<InboxRunStep<'_>> {
        let id = self.current.clone()?;
        let entries: Vec<_> = match &id {
            InboxStepId::One(key) => self.entry(key).into_iter().collect(),
            // What comes in while it is read waits its turn.
            InboxStepId::Finished(project) => {
                (self.finished_of(project).filter(|entry| !entry.fresh)).collect()
            }
        };
        let urgent = entries.first()?.urgent && self.entries.len() > 1;
        Some(InboxRunStep {
            id,
            entries,
            urgent,
        })
    }

    fn finished_of(&self, project: &str) -> impl Iterator<Item = &InboxRunEntry> {
        let project = project.to_string();
        self.entries
            .iter()
            .filter(move |entry| entry.project == project && entry.part == InboxPart::Finished)
    }

    pub fn current(&self) -> Option<&InboxStepId> {
        self.current.as_ref()
    }

    fn current_keys(&self) -> Vec<String> {
        self.step().map_or(Vec::new(), |step| {
            step.entries.iter().map(|entry| entry.key.clone()).collect()
        })
    }

    /// The item beside the list was answered, or taken back, somewhere else.
    pub fn answered_elsewhere(&self) -> bool {
        self.step()
            .is_some_and(|step| step.entries.iter().all(|entry| entry.gone))
    }

    /// Whether what is shown can be answered: an item is only opened again after Later.
    fn can_open(entry: &InboxRunEntry) -> bool {
        !entry.gone && !entry.mark.is_some_and(InboxMark::settles)
    }

    /// Whether pressing the entry's row, or its section's, opens something.
    pub fn opens(&self, id: &InboxStepId) -> bool {
        match id {
            InboxStepId::One(key) => self.entry(key).is_some_and(Self::can_open),
            InboxStepId::Finished(project) => self.finished_of(project).any(Self::can_open),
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
        self.advance();
    }

    /// The end's Go on: whatever is left, in every part.
    pub fn go_on(&mut self) {
        self.only = None;
        self.advance();
    }

    /// Opens the item of a row, wherever it is.
    pub fn open(&mut self, id: InboxStepId) {
        if !self.opens(&id) {
            return;
        }
        let keys: Vec<String> = match &id {
            InboxStepId::One(key) => vec![key.clone()],
            InboxStepId::Finished(project) => self
                .finished_of(project)
                .map(|entry| entry.key.clone())
                .collect(),
        };
        for entry in &mut self.entries {
            if !keys.contains(&entry.key) {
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
        self.current = Some(id);
        self.forget_gone();
    }

    /// Goes on to the next thing that is left below where the reader is, then to what came in
    /// above meanwhile; from the top at the start and from the end.
    pub fn advance(&mut self) {
        // A finished list can still have something in it after one of its pages was sent.
        let here = (self.step())
            .filter(|step| step.entries.iter().any(|entry| self.is_left(entry)))
            .map(|step| step.id);
        let next = (here.or_else(|| self.below().into_iter().next())).or_else(|| self.came_in());
        self.go_to(next);
    }

    fn go_to(&mut self, next: Option<InboxStepId>) {
        self.phase = if next.is_some() {
            InboxRunPhase::Item
        } else {
            InboxRunPhase::End
        };
        for entry in &mut self.entries {
            entry.fresh &= match &next {
                Some(InboxStepId::One(key)) => entry.key != *key,
                Some(InboxStepId::Finished(project)) => {
                    entry.project != *project || entry.part != InboxPart::Finished
                }
                None => true,
            };
        }
        self.current = next;
        self.forget_gone();
    }

    /// An item answered elsewhere leaves the list once the reader has moved on.
    fn forget_gone(&mut self) {
        let on = self.current_keys();
        self.entries
            .retain(|entry| !entry.gone || on.contains(&entry.key));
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
        }
    }

    /// The entries of what is shown that a press on it is for.
    pub fn taken(&self) -> Vec<&InboxRunEntry> {
        self.step().map_or(Vec::new(), |step| {
            step.entries
                .into_iter()
                .filter(|entry| Self::can_open(entry))
                .collect()
        })
    }

    /// Marks what is shown and goes on. `label` is what was pressed ("Allow", "Later"); `sent`
    /// names what the host sends for it.
    pub fn take(&mut self, mark: InboxMark, label: &str, sent: Option<String>) {
        let taken = self.taken();
        let title = match taken.as_slice() {
            [] => return,
            [only] => only.row["title"].as_str().unwrap_or_default().to_string(),
            several => format!("{} finished", several.len()),
        };
        let keys: Vec<String> = taken.iter().map(|entry| entry.key.clone()).collect();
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
        self.off.insert(project.to_string());
        self.done.push(InboxRunUndo {
            what: "Skipped".to_string(),
            title: name,
            sent: None,
            mark: None,
            over: false,
            before,
        });
        let on = self.current_keys();
        let here = self
            .entries
            .iter()
            .any(|entry| on.contains(&entry.key) && entry.project == project);
        if here {
            self.advance();
        }
    }

    /// A skipped project's row pressed: it is back in the run, which goes on with it from the end.
    pub fn unskip(&mut self, project: &str) {
        self.off.remove(project);
        if self.phase != InboxRunPhase::End {
            return;
        }
        let first = (self.steps().into_iter())
            .find(|step| {
                (step.entries.iter()).any(|entry| entry.project == project && self.is_left(entry))
            })
            .map(|step| step.id);
        if first.is_some() {
            self.go_to(first);
        }
    }

    /// The project Skip leaves out from here, when another one is left to go on with.
    pub fn can_skip(&self) -> Option<&InboxRunProject> {
        let step = self.step()?;
        if step.urgent || self.answered_elsewhere() {
            return None;
        }
        let project = self.project(&step.entries.first()?.project)?;
        (self.projects_left().len() > 1).then_some(project)
    }

    /// A Live page was sent, or a change to it was asked for: it goes at once and has no Undo.
    pub fn page_sent(&mut self, page_id: &str) {
        let on = self.current_keys();
        let before = self.before(&[]);
        let mut here = None;
        for entry in &mut self.entries {
            if entry.row["page"]["pageId"] != page_id || !Self::can_open(entry) {
                continue;
            }
            if on.contains(&entry.key) {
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
            self.note_sent("Sent", title, before);
            self.advance();
        }
    }

    /// A secret request was saved or declined from here: for good, so it has no Undo. The list can
    /// have dropped it before this was known, and the reader can have gone on with Later.
    pub fn secret_settled(&mut self, key: &str) {
        let here = self.current_keys().iter().any(|on| on == key);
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

    /// It did not go through after all.
    pub fn page_not_sent(&mut self, page_id: &str) {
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

    /// What was sent as `sent` is past its Undo. Seen can still be taken back where the computer
    /// can mark it unread again (`restores`).
    pub fn undo_over(&mut self, sent: &str, restores: bool) {
        for done in &mut self.done {
            if done.sent.as_deref() == Some(sent)
                && !(restores && done.mark == Some(InboxMark::Read))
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
        }
        let here = (self.phase, self.current.take());
        self.phase = undo.before.phase;
        self.off = undo.before.off;
        self.only = undo.before.only;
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
        let many = self.projects_left().len() > 1;
        let rest = if many {
            "project by project"
        } else {
            "in the list\u{2019}s order"
        };
        match urgent {
            0 if many => "Project by project, from the top of the list.".to_string(),
            0 => "In the list\u{2019}s order.".to_string(),
            1 => format!("First the agent that waits for you, then {rest}."),
            count => format!("First the {count} agents that wait for you, then {rest}."),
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
        let above = self.passed_over();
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
            (tally.not_needed, "dismissed"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, word)| format!("{count} {word}"))
        .collect::<Vec<_>>()
        .join(", ");
        let stay = |count: usize| if count == 1 { "stays" } else { "stay" };
        let why = match (tally.later > 0, tally.skipped > 0) {
            (true, true) => "skipped or kept for later",
            (false, true) => "skipped",
            _ => "kept for later",
        };
        let kept = match (rest, stays) {
            (0, 0) => String::new(),
            (0, stays) => format!("{stays} {} in your Inbox, {why}", stay(stays)),
            (1, _) if above => "1 more waits above".to_string(),
            (rest, _) if above => format!("{rest} more wait above"),
            (1, _) => "1 more waits in your Inbox".to_string(),
            (rest, _) => format!("{rest} more wait in your Inbox"),
        };
        (title.to_string(), done, kept)
    }

    /// Where the item is in its section: 2 of 6.
    pub fn place(&self) -> Option<(usize, usize)> {
        let step = self.step()?;
        let steps = self.steps();
        let first = step.entries.first()?;
        let mine: Vec<_> = steps
            .iter()
            .filter(|own| {
                own.urgent == step.urgent
                    && (own.urgent
                        || own
                            .entries
                            .first()
                            .is_some_and(|entry| entry.project == first.project))
            })
            .collect();
        let at = mine
            .iter()
            .position(|own| own.entries.iter().any(|entry| entry.key == first.key))?;
        Some((at + 1, mine.len()))
    }
}
