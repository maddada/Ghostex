//! The order Manual session order starts from: the one the Project sidebar showed.
//!
//! CDXC:Sidebar 2026-12-22 DECISION in sidebar_view/inputs.rs (`ProjectSessionOrder`): moving to
//! Manual, by choice or because the default changed, starts from the order the list showed, never a
//! shuffled or old hidden manual order.
//!
//! CDXC:Sidebar 2026-12-22 WHY:
//! Manual draws a project's rows by `sidebarOrder`, which under any other order is whatever the last
//! drag left (or 0 everywhere, which reads as newest first). So before Manual takes over, each of
//! this computer's projects is renumbered (`/api/updateSessionOrder`, 1000, 2000, ...) in the order
//! its rows are drawn right now, then the rows no list draws (another Space, a filter) after them
//! in the projection's own order. Pinned rows are left out: they keep the Pinned order of their
//! own. Another computer's rows keep that computer's order; its own app numbers them when it
//! moves to Manual.

use std::collections::{BTreeMap, HashSet};

use crate::core::Core;
use crate::keys::{MachineId, ProjectKey};
use crate::sidebar_view::membership::project_members;
use crate::sidebar_view::SidebarViewModel;

/// For each of this computer's projects with unpinned sessions, its session ids (the daemon's own
/// ids) in the order Manual should start from. `model` must be the list as it was drawn under the
/// order being left.
pub fn plan_manual_order_seed(
    core: &Core,
    model: &SidebarViewModel,
) -> Vec<(ProjectKey, Vec<String>)> {
    let store = core.presentation();
    let Some(entry) = store.machine(&MachineId::Local) else {
        return Vec::new();
    };
    let Some(loaded) = entry.loaded() else {
        return Vec::new();
    };
    let mut drawn: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for group in &model.view().groups {
        for session in &group.core.sessions {
            let row = &session.row;
            if row.is_browser || row.is_pinned {
                continue;
            }
            let Some(key) = row.key.as_ref().filter(|key| key.machine.is_local()) else {
                continue;
            };
            let ids = drawn.entry(key.project_id.clone()).or_default();
            if !ids.contains(&key.session_id) {
                ids.push(key.session_id.clone());
            }
        }
    }
    let mut plans = Vec::new();
    for project in loaded.projects() {
        let project_id = &project.project_id;
        let members = project_members(store, entry, &MachineId::Local, project_id);
        let mut ids = drawn.remove(project_id).unwrap_or_default();
        let mut seen: HashSet<String> = ids.iter().cloned().collect();
        let rest = members.session_ids.iter().chain(
            members
                .subgroups
                .iter()
                .flat_map(|group| group.session_ids.iter()),
        );
        for session_id in rest {
            let pinned = entry
                .effective_session(project_id, session_id)
                .is_none_or(|session| session.is_pinned);
            if !pinned && seen.insert(session_id.clone()) {
                ids.push(session_id.clone());
            }
        }
        if !ids.is_empty() {
            plans.push((ProjectKey::local(project_id.clone()), ids));
        }
    }
    plans
}
