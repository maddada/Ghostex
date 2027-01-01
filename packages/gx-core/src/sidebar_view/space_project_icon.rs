//! A Space whose tile shows its first project's icon: which project that is, and what the tile
//! draws (CDXC:Spaces 2026-12-22 DECISION in gx-protocol space_icon.rs `SpaceIconChoice`).
//!
//! SEE-ALSO: apps/mobile/app/src/spaces/firstProjectIcon.ts, the phone's half of the same rule in
//! its own list's order.

use super::collections::{project_sidebar_collections, CollectionItem, CollectionsState};
use super::groups::{GroupKind, GroupPlan};
use super::inputs::{SidebarHostInputs, SidebarSettings, SidebarUiState, LOCAL_MACHINE_ID};
use super::spaces::Space;
use super::view::{SpaceFirstProject, SpaceView};

/// What picking the first project reads beside the Space itself.
pub(super) struct FirstProjectInput<'a> {
    pub(super) plans: &'a [GroupPlan],
    pub(super) collections: &'a CollectionsState,
    pub(super) section_key: &'a str,
    pub(super) ui: &'a SidebarUiState,
    pub(super) settings: &'a SidebarSettings,
    pub(super) host: &'a SidebarHostInputs,
    /// The row as it was drawn last.
    pub(super) previous: &'a [SpaceView],
    pub(super) project_of_group: &'a dyn Fn(&str) -> Option<String>,
    pub(super) parent_project_of_group: &'a dyn Fn(&str) -> Option<String>,
}

/// The first project of the Space whose groups `in_space` answers for, in the order its list draws
/// them, groups of projects included.
///
/// A hidden project never counts, not even while Show hidden draws it. A project left out for
/// having no sessions, or by a tag filter, does count: the tile would otherwise change whenever a
/// session ends. One the list leaves out as a worker's empty folder doesn't (assemble.rs
/// `is_empty_worker_folder`). Main Hub, No project, bots and Autopilot are not the user's projects.
pub(super) fn first_project(
    input: &FirstProjectInput<'_>,
    space_id: &str,
    in_space: &dyn Fn(&str) -> bool,
) -> Option<SpaceFirstProject> {
    let hidden = &input.ui.hidden_items;
    let shown: Vec<String> = input
        .plans
        .iter()
        .filter(|plan| plan.kind == GroupKind::Project)
        .filter(|plan| !plan.is_worker_folder() || !plan.rows.is_empty())
        .filter(|plan| {
            plan.project.as_ref().is_some_and(|project| {
                !project.is_home
                    && !project.is_help_home
                    && !project.is_no_project
                    && !project.is_autopilot
                    && project.gbot.is_none()
                    && project.bot_profile.is_none()
            })
        })
        .map(|plan| &plan.group_id)
        .filter(|group_id| !hidden.group_ids.contains(*group_id) && in_space(group_id))
        .cloned()
        .collect();
    let first = project_sidebar_collections(
        &shown,
        input.collections,
        input.project_of_group,
        input.parent_project_of_group,
    )
    .into_iter()
    .find_map(|item| match item {
        CollectionItem::Project { group_id } => Some((group_id, None)),
        CollectionItem::Collection {
            collection,
            group_ids,
        } => (!hidden.collection_keys.contains(&format!(
            "{}:{}",
            input.section_key, collection.collection_id
        )))
        .then(|| group_ids.into_iter().next())
        .flatten()
        .map(|group_id| (group_id, Some(collection.collection_id.clone()))),
    });
    if let Some(kept) = left_out_while_offline(input, space_id) {
        return Some(kept);
    }
    let (group_id, collection_id) = first?;
    let plan = input.plans.iter().find(|plan| plan.group_id == group_id)?;
    let project = plan.project.as_ref()?;
    Some(SpaceFirstProject {
        group_id,
        collection_id,
        machine_id: plan
            .remote_machine
            .as_ref()
            .map_or(LOCAL_MACHINE_ID, |remote| remote.machine_id.as_str())
            .to_string(),
        icon_data_url: project
            .icon_data_url
            .as_deref()
            .or(project.discovered_icon_data_url.as_deref())
            .map(str::to_string),
    })
}

/// The project the tile followed until its computer went offline, while Hide sessions and projects
/// from computers that aren't connected takes that computer's projects out of the list. Without
/// that setting an offline computer keeps its last projects, icons included, and needs nothing here.
fn left_out_while_offline(
    input: &FirstProjectInput<'_>,
    space_id: &str,
) -> Option<SpaceFirstProject> {
    if !input.settings.hide_disconnected_machines {
        return None;
    }
    let before = input
        .previous
        .iter()
        .find(|space| space.id == space_id)?
        .first_project
        .as_ref()?;
    // Hidden since: it no longer counts, whether its computer is there or not.
    let hidden = &input.ui.hidden_items;
    if hidden.group_ids.contains(&before.group_id)
        || before.collection_id.as_ref().is_some_and(|id| {
            hidden
                .collection_keys
                .contains(&format!("{}:{id}", input.section_key))
        })
    {
        return None;
    }
    let offline = before.machine_id != LOCAL_MACHINE_ID
        && input
            .host
            .machine(&before.machine_id)
            .is_some_and(|machine| !machine.is_connected());
    (offline
        && !input
            .plans
            .iter()
            .any(|plan| plan.group_id == before.group_id))
    .then(|| before.clone())
}

/// The `icon` and `logo` the Space's tile draws: its first project's icon, else its own look.
pub(super) fn drawn_icon(
    space: &Space,
    first_project: Option<&SpaceFirstProject>,
) -> (String, Option<String>) {
    let (icon, logo) = space.own_look();
    let logo = first_project
        .and_then(|project| project.icon_data_url.as_deref())
        .or(logo);
    (icon.to_string(), logo.map(str::to_string))
}
