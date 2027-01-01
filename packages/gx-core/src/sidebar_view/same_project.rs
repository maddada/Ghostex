//! Which projects on other computers are the same project, whatever the sidebar's layout. With
//! every computer in one list the merge says it (`SidebarView::project_copies`); with Separate by
//! machine there is no merge, and something said once for a project (Mute) still means all of them.

use std::collections::BTreeMap;

use ghostex_gx_protocol::PresentationProject;

use super::merged::{HOME_KEY, NO_PROJECT_KEY};
use crate::presentation_store::PresentationStore;
use crate::unified_sidebar::repo::{
    folder_in_repository, merge_repo_identities, project_repo_key, repo_identity, RepoIdentity,
};
use crate::{MachineId, ProjectKey};

/// What a project is told apart by, as in the merge (`identity_of` in merged.rs): its origin and
/// its folder in the repository. `None` for one that is only itself: a worktree, a bot, or a
/// folder with no origin.
pub(crate) fn identity(project: &PresentationProject) -> Option<RepoIdentity> {
    if project.is_home
        || project.is_no_project
        || project.worktree.is_some()
        || project.bot_profile.is_some()
    {
        return None;
    }
    let path = project.path.as_deref().unwrap_or_default();
    let origin = project.git_remote_origin_url.value()?;
    let identity = repo_identity(Some(origin), path, None, &project.title);
    (!identity.key.starts_with("dir:")).then_some(identity)
}

/// The same for each project of every computer, as one text two copies share. Ghostex AI's and the
/// chats' projects are one across computers too, as in the merge (merged.rs `identity_of`).
pub fn same_project_keys(store: &PresentationStore) -> BTreeMap<ProjectKey, String> {
    let mut keys = BTreeMap::new();
    let mut known: Vec<(ProjectKey, RepoIdentity, Option<String>)> = Vec::new();
    for (machine, entry) in store.machines() {
        let projects = entry.loaded().into_iter();
        for project in projects.flat_map(|loaded| loaded.projects()) {
            let key = ProjectKey {
                machine: MachineId::clone(machine),
                project_id: project.project_id.clone(),
            };
            if project.is_home {
                keys.insert(key, HOME_KEY.to_string());
            } else if project.is_no_project {
                keys.insert(key, NO_PROJECT_KEY.to_string());
            } else if let Some(identity) = identity(project) {
                let folder = folder_in_repository(
                    project.path.as_deref().unwrap_or_default(),
                    project.git_repository_root_path.as_deref(),
                );
                known.push((key, identity, folder));
            }
        }
    }
    let canonical: BTreeMap<String, RepoIdentity> =
        merge_repo_identities(known.iter().map(|(_, identity, _)| identity));
    keys.extend(known.into_iter().map(|(key, identity, folder)| {
        let of = canonical.get(&identity.key).unwrap_or(&identity);
        (key, project_repo_key(&of.key, folder.as_deref()))
    }));
    keys
}

/// The copies of `project` on every other computer that is connected.
pub fn copies_on_other_computers(
    store: &PresentationStore,
    project: &ProjectKey,
) -> Vec<ProjectKey> {
    let keys = same_project_keys(store);
    let Some(wanted) = keys.get(project) else {
        return Vec::new();
    };
    let connected = |machine: &MachineId| {
        machine.is_local()
            || (store.machine(machine))
                .is_some_and(|entry| entry.connection().phase == crate::ConnectionPhase::Live)
    };
    (keys.iter())
        .filter(|(key, of)| {
            key.machine != project.machine && *of == wanted && connected(&key.machine)
        })
        .map(|(key, _)| key.clone())
        .collect()
}
