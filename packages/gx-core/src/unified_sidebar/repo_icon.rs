//! Which project's icon a repository draws in the Unified list, where its cards come from several
//! projects: the main checkout, its worktrees and their copies on other computers.

use std::collections::BTreeMap;

use super::repo::RepoIdentity;
use crate::keys::MachineId;
use crate::sidebar_view::{ProjectContextView, SidebarView};

/// The best project group of each repository so far.
///
/// CDXC:Icons 2026-12-25 WHY: the list took the first card's icon, so a repository whose first card was a worktree's or another computer's drew the logo found there instead of the icon the user chose for the project. An icon the user chose wins over a found logo, then the main checkout over a worktree, then this computer over another one. Every project of the list counts, also one without a chat on screen. The phone ranks them the same way in apps/mobile/app/src/contract/unified/fromSummary.ts (`repoIcons`).
#[derive(Default)]
pub(super) struct RepoIcons(BTreeMap<String, (Rank, (MachineId, String))>);

/// Smaller wins: a found logo, a worktree, another computer.
type Rank = (bool, bool, bool);

impl RepoIcons {
    pub(super) fn add(
        &mut self,
        machine: &MachineId,
        view: &SidebarView,
        repos: &BTreeMap<String, RepoIdentity>,
    ) {
        for group in &view.groups {
            let Some(project) = &group.core.project_context else {
                continue;
            };
            let (Some(rank), Some(repo)) = (rank(machine, project), repos.get(&project.project_id))
            else {
                continue;
            };
            if self.0.get(&repo.key).is_none_or(|(best, _)| rank < *best) {
                let group = (machine.clone(), group.core.group_id.clone());
                self.0.insert(repo.key.clone(), (rank, group));
            }
        }
    }

    pub(super) fn picked(self) -> BTreeMap<String, (MachineId, String)> {
        self.0
            .into_iter()
            .map(|(key, (_, group))| (key, group))
            .collect()
    }
}

/// `None` for a project that shows only the first letter of its name.
fn rank(machine: &MachineId, project: &ProjectContextView) -> Option<Rank> {
    let chosen =
        project.icon_tile.is_some() || project.icon_data_url.is_some() || project.gbot.is_some();
    (chosen || project.discovered_icon_data_url.is_some())
        .then(|| (!chosen, project.worktree.is_some(), !machine.is_local()))
}
