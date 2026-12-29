//! The one main coordinator of a project that is on several computers.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};

use ghostex_gx_protocol::{PresentationProject, PresentationSession};

use crate::change::ChangeSummary;
use crate::connection::ConnectionPhase;
use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::presentation_store::PresentationStore;
use crate::sidebar_view::merged::folder_name;
use crate::sidebar_view::same_project::identity;
use crate::sidebar_view::text::parse_iso_ms;
use crate::sidebar_view::SidebarSettings;
use crate::unified_sidebar::repo::{folder_in_repository, owner_repo, project_repo_key};

/// Which projects the lists draw as one, from Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectJoining {
    /// Separate by machine: every folder on every computer is a project of its own.
    pub apart: bool,
    /// Merge copies of the same repository: two folders of one computer are one project too.
    pub copies_on_one_computer: bool,
    /// Worktree sessions show in their project.
    pub worktrees_in_project: bool,
    /// Computers that aren't connected are left out of the lists.
    pub away_left_out: bool,
}

impl Default for ProjectJoining {
    fn default() -> Self {
        Self::of(&SidebarSettings::default())
    }
}

impl ProjectJoining {
    pub fn of(settings: &SidebarSettings) -> Self {
        Self {
            apart: settings.separate_by_machine,
            copies_on_one_computer: settings.merge_repository_copies,
            worktrees_in_project: settings.worktree_sessions_in_project,
            away_left_out: settings.hide_disconnected_machines,
        }
    }
}

/// A coordinator its own computer marks as the main one of a project there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComputersMain {
    key: SessionKey,
    group: Group,
    /// When the user made it main; `None` when Ghostex filled it in, and from an older gxserver.
    picked_at: Option<String>,
    created_at: String,
    /// Its computer is not connected now.
    away: bool,
}

/// What is drawn as one project.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Group {
    /// Only itself.
    Own(ProjectKey),
    /// Every copy of a folder of a repository, and which of its entries when one computer's copies
    /// are entries of their own.
    Repository(String, usize),
}

impl ComputersMain {
    /// The smallest one leads. Nothing in it depends on which computer looks: machine ids are each
    /// app's own.
    fn rank(&self) -> (bool, Reverse<Option<i64>>, i64, &str, &str) {
        let picked = self.picked_at.as_deref().and_then(parse_iso_ms);
        (
            picked.is_none(),
            Reverse(picked),
            parse_iso_ms(&self.created_at).unwrap_or(i64::MAX),
            &self.key.project_id,
            &self.key.session_id,
        )
    }
}

fn leader<'a>(mains: impl Iterator<Item = &'a ComputersMain>) -> Option<&'a ComputersMain> {
    mains.min_by(|left, right| left.rank().cmp(&right.rank()))
}

/// CDXC:Coordinators 2026-12-29 DECISION:
/// User, with two gold crowns in one project of the sidebar: "how is there 2 main coordinators here in sidebar for ghostex project this is wrong". A project the sidebar shows as one, whichever computers and folders it is on, has exactly one main coordinator, and everything that shows or uses the main one goes by it. This supersedes the "for that machine" of 2026-11-10 (server/src/coordinators/main_coordinator.rs) for those projects.
///
/// CDXC:Coordinators 2026-12-29 WHY:
/// Each gxserver still keeps its own main one and nothing is written to another computer: the one main is worked out from what each computer says, by the same rule in every app, on the phone and in gxserver. So a computer that is away, or on an older version, can't flip it back, and none loses its coordinator. Two apps agree as long as they see the same computers with the same settings. The one the user made main last leads. One that Ghostex filled in never beats it, and between those the oldest leads, as on a single computer; "used last" would move the crown with every message. A computer that is away counts with its last seen rows, or its crown would jump each time a laptop sleeps.
/// SEE-ALSO: apps/mobile/app/src/contract/oneMainCoordinator.ts (the same rule), server/src/coordinators/joined_main.rs.
impl PresentationStore {
    /// Works the one main of every project out again after `changes`, and adds the rows whose mark
    /// moved to them.
    pub(crate) fn settle_main_coordinators(&mut self, changes: &mut ChangeSummary) {
        let mains = self.computers_mains();
        if mains == self.mains {
            return;
        }
        let mut led: HashMap<&Group, &ComputersMain> = HashMap::new();
        for main in &mains {
            if !led.contains_key(&main.group) {
                let lead = self.lead_of(&mains, &main.group);
                led.insert(&main.group, lead.unwrap_or(main));
            }
        }
        let set_aside: BTreeSet<SessionKey> = mains
            .iter()
            .filter(|main| led[&main.group].key != main.key)
            .map(|main| main.key.clone())
            .collect();
        drop(led);
        for (machine, entry) in &mut self.machines {
            let here: BTreeSet<(String, String)> = set_aside
                .iter()
                .filter(|key| key.machine == *machine)
                .map(|key| (key.project_id.clone(), key.session_id.clone()))
                .collect();
            for (project_id, session_id) in here.symmetric_difference(&entry.mains_set_aside) {
                let is_there = entry
                    .loaded()
                    .is_some_and(|loaded| loaded.server_session(project_id, session_id).is_some());
                if is_there {
                    changes.note_session_changed(SessionKey {
                        machine: machine.clone(),
                        project_id: project_id.clone(),
                        session_id: session_id.clone(),
                    });
                }
            }
            entry.mains_set_aside = here;
        }
        self.mains = mains;
    }

    /// Sets which projects are drawn as one.
    pub(crate) fn set_project_joining(&mut self, joining: ProjectJoining) -> ChangeSummary {
        let mut changes = ChangeSummary::default();
        if self.joining != joining {
            self.joining = joining;
            // Read anew: who leads can move while what each computer says stays the same.
            self.mains.clear();
            self.settle_main_coordinators(&mut changes);
        }
        changes
    }

    /// The main coordinator of `project`, on whichever computer it is: the one with the gold crown.
    pub fn main_coordinator_of(&self, project: &ProjectKey) -> Option<SessionKey> {
        let group = self.group_of(project)?;
        self.lead_of(&self.mains, &group)
            .map(|main| main.key.clone())
    }

    /// The one to write to now: the main coordinator, or while its computer is away the one that
    /// leads among those that can be reached, `project`'s own computer first.
    pub fn main_coordinator_in_reach(&self, project: &ProjectKey) -> Option<SessionKey> {
        let group = self.group_of(project)?;
        let of = || self.mains.iter().filter(|main| main.group == group);
        let lead = self.lead_of(&self.mains, &group)?;
        if !lead.away {
            return Some(lead.key.clone());
        }
        let in_reach = || of().filter(|main| !main.away);
        leader(in_reach().filter(|main| main.key.machine == project.machine))
            .or_else(|| leader(in_reach()))
            .map(|main| main.key.clone())
    }

    /// When the user last made a coordinator of `project` main, on any computer. A new pick has to
    /// be later than this, also on a computer whose clock is behind.
    pub fn main_coordinator_picked_at(&self, project: &ProjectKey) -> Option<String> {
        let group = self.group_of(project)?;
        self.mains
            .iter()
            .filter(|main| main.group == group)
            .filter_map(|main| main.picked_at.clone())
            .max_by_key(|at| parse_iso_ms(at))
    }

    /// Whether another computer names a main coordinator for the same project too.
    pub fn has_main_on_another_computer(&self, project: &ProjectKey) -> bool {
        let group = self.group_of(project);
        self.mains
            .iter()
            .any(|main| Some(&main.group) == group.as_ref() && main.key.machine != project.machine)
    }

    fn lead_of<'a>(&self, mains: &'a [ComputersMain], group: &Group) -> Option<&'a ComputersMain> {
        let of = || mains.iter().filter(|main| main.group == *group);
        let shown = of().filter(|main| !(self.joining.away_left_out && main.away));
        leader(shown).or_else(|| leader(of()))
    }

    fn computers_mains(&self) -> Vec<ComputersMain> {
        let mut mains = Vec::new();
        for (machine, entry) in &self.machines {
            let Some(loaded) = entry.loaded() else {
                continue;
            };
            let away = !machine.is_local() && entry.connection().phase != ConnectionPhase::Live;
            for session in loaded.server_sessions().filter(|session| {
                is_marked_main(session)
                    && !entry.is_session_hidden(&session.project_id, &session.session_id)
            }) {
                let project = ProjectKey {
                    machine: machine.clone(),
                    project_id: session.project_id.clone(),
                };
                mains.push(ComputersMain {
                    group: self
                        .group_of(&project)
                        .unwrap_or_else(|| Group::Own(project)),
                    key: SessionKey {
                        machine: machine.clone(),
                        project_id: session.project_id.clone(),
                        session_id: session.session_id.clone(),
                    },
                    picked_at: session.main_coordinator_picked_at.clone(),
                    created_at: session.created_at.clone(),
                    away,
                });
            }
        }
        mains
    }

    /// `None` for a project the store doesn't have.
    fn group_of(&self, key: &ProjectKey) -> Option<Group> {
        let loaded = self.loaded(&key.machine)?;
        let project = loaded.project(&key.project_id)?;
        let parent = project
            .worktree
            .as_ref()
            .filter(|_| self.joining.worktrees_in_project)
            .and_then(|worktree| worktree.get("parentProjectId")?.as_str())
            .and_then(|parent| loaded.project(parent));
        let project = parent.unwrap_or(project);
        let own = ProjectKey {
            machine: key.machine.clone(),
            project_id: project.project_id.clone(),
        };
        Some(
            match repository_folder(project).filter(|_| !self.joining.apart) {
                None => Group::Own(own),
                Some(folder) => {
                    let entry = match self.joining.copies_on_one_computer {
                        true => 0,
                        false => self.entry_of(&own, &folder),
                    };
                    Group::Repository(folder, entry)
                }
            },
        )
    }

    /// Which entry of `folder` a copy is in while each computer's copies are entries of their own:
    /// the rule of `entry_for` in sidebar_view/merged.rs.
    fn entry_of(&self, wanted: &ProjectKey, folder: &str) -> usize {
        let mut entries: Vec<Vec<(&MachineId, &str)>> = Vec::new();
        for (machine, entry) in &self.machines {
            let Some(loaded) = entry.loaded() else {
                continue;
            };
            for project in loaded.projects() {
                if repository_folder(project).as_deref() != Some(folder) {
                    continue;
                }
                let name = folder_name(project.path.as_deref().unwrap_or_default());
                let open =
                    |copies: &Vec<(&MachineId, &str)>| copies.iter().all(|(on, _)| *on != machine);
                let at = entries
                    .iter()
                    .position(|copies| open(copies) && copies.iter().any(|(_, its)| *its == name))
                    .or_else(|| entries.iter().position(open))
                    .unwrap_or_else(|| {
                        entries.push(Vec::new());
                        entries.len() - 1
                    });
                if *machine == wanted.machine && project.project_id == wanted.project_id {
                    return at;
                }
                entries[at].push((machine, name));
            }
        }
        0
    }
}

fn is_marked_main(session: &PresentationSession) -> bool {
    session.is_main_coordinator && session.coordinator_role.as_deref() == Some("coordinator")
}

/// The repository and the folder in it, however each computer spells the host.
fn repository_folder(project: &PresentationProject) -> Option<String> {
    let folder = folder_in_repository(
        project.path.as_deref().unwrap_or_default(),
        project.git_repository_root_path.as_deref(),
    );
    Some(project_repo_key(
        &owner_repo(&identity(project)?.key),
        folder.as_deref(),
    ))
}
