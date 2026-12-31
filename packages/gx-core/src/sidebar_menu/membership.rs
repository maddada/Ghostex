//! The Spaces and Add to Group submenus a project or a collection carries.
//!
//! Ported from the TypeScript sidebar page's membership menus (frozen in the deleted
//! `tooling/gx-core/sidebar-page-frozen/membership.ts`; see git history).

use crate::sidebar_view::collections::CollectionsState;
use crate::sidebar_view::gbots::bot_stands_at_home;
use crate::sidebar_view::home_space::{HOME_SPACE_ICON, HOME_SPACE_ID, HOME_SPACE_LABEL};
use crate::sidebar_view::spaces::SpacesState;

use super::commands::MenuCommand;
use super::item::MenuItem;

/// Which member a Spaces submenu is being built for.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SpaceMember<'a> {
    Collection(&'a str),
    Project(&'a str),
}

impl<'a> SpaceMember<'a> {
    fn command(self, space_id: Option<&str>) -> MenuCommand {
        match self {
            SpaceMember::Collection(collection_id) => {
                MenuCommand::space_membership(space_id, Some(collection_id), None)
            }
            SpaceMember::Project(project_id) => {
                MenuCommand::space_membership(space_id, None, Some(project_id))
            }
        }
    }

    fn is_member_of(self, spaces: &SpacesState, space_id: &str) -> bool {
        let Some(space) = spaces.spaces.get(space_id) else {
            return false;
        };
        match self {
            SpaceMember::Collection(collection_id) => space
                .member_collection_ids
                .iter()
                .any(|member| member == collection_id),
            SpaceMember::Project(project_id) => space
                .member_project_ids
                .iter()
                .any(|member| member == project_id),
        }
    }
}

/// `createNativeSpaceMembershipMenu`: the Spaces page, or nothing when Spaces are off.
pub(crate) fn space_membership_menu(
    spaces: Option<&SpacesState>,
    member: SpaceMember<'_>,
) -> Option<MenuItem> {
    let spaces = spaces?;
    let mut children: Vec<MenuItem> = spaces
        .order
        .iter()
        .filter_map(|space_id| {
            let space = spaces.spaces.get(space_id)?;
            Some(MenuItem {
                label: Some(space.name.clone()),
                icon: Some(space.own_look().0.to_string()),
                checked: member.is_member_of(spaces, space_id),
                command: Some(member.command(Some(space_id))),
                ..MenuItem::default()
            })
        })
        .collect();
    children.push(MenuItem::separator());
    children.push(MenuItem::row("New Space", "plus", member.command(None)));
    Some(MenuItem::submenu("Spaces", "stack", children).with_page())
}

/// The Spaces page of a GBot, which is in one Space at a time and at Home while none has it
/// (gbots.rs), so a row moves it there.
pub(crate) fn gbot_space_menu(
    spaces: Option<&SpacesState>,
    group_id: &str,
    project_id: &str,
) -> Option<MenuItem> {
    let spaces = spaces?;
    let row = |id: &str, name: &str, icon: &str, checked: bool| MenuItem {
        label: Some(name.to_string()),
        icon: Some(icon.to_string()),
        checked,
        command: Some(MenuCommand::move_to_space(group_id, id)),
        ..MenuItem::default()
    };
    let member = SpaceMember::Project(project_id);
    let at_home = bot_stands_at_home(spaces, project_id, None);
    let mut children = vec![row(
        HOME_SPACE_ID,
        HOME_SPACE_LABEL,
        HOME_SPACE_ICON,
        at_home,
    )];
    children.extend(spaces.order.iter().filter_map(|space_id| {
        let space = spaces.spaces.get(space_id)?;
        let checked = member.is_member_of(spaces, space_id);
        Some(row(space_id, &space.name, space.own_look().0, checked))
    }));
    children.push(MenuItem::separator());
    children.push(MenuItem::row("New Space", "plus", member.command(None)));
    Some(MenuItem::submenu("Spaces", "stack", children).with_page())
}

/// `createNativeProjectMembershipMenu`: Add to Group, plus the Spaces page for a project that is
/// not in a collection (a collection owns its projects' Space membership).
///
/// CDXC:ContextMenus 2026-11-05 DECISION:
/// User (Q1311): Add to Group's first row is "New Group" (it was New Project Group); a group of a
/// project's sessions is a sessions group (Move to New Group on a session).
pub(crate) fn project_membership_menu(
    group_id: &str,
    project_id: Option<&str>,
    current_collection_id: Option<&str>,
    collections: &CollectionsState,
    spaces: Option<&SpacesState>,
) -> Vec<MenuItem> {
    let Some(project_id) = project_id else {
        return Vec::new();
    };
    let mut children = vec![MenuItem::row(
        "New Group",
        "plus",
        MenuCommand::project_membership(group_id, "createCollection", None),
    )];
    for collection in &collections.collections {
        children.push(MenuItem {
            label: Some(collection.title.clone()),
            icon: Some("folder".to_string()),
            checked: current_collection_id == Some(collection.collection_id.as_str()),
            command: Some(MenuCommand::project_membership(
                group_id,
                "moveCollection",
                Some(&collection.collection_id),
            )),
            ..MenuItem::default()
        });
    }
    if current_collection_id.is_some() {
        children.push(MenuItem::separator());
        children.push(MenuItem::row(
            "Remove from Group",
            "x",
            MenuCommand::project_membership(group_id, "moveCollection", None),
        ));
    }
    // Named and drawn as the project menu's list has it (layout.rs `projectGroup`).
    let head = super::layout::entry("projectGroup").expect("the list has Project Group");
    let mut items = vec![MenuItem::submenu(head.label, head.icon, children).with_page()];
    if current_collection_id.is_none() {
        if let Some(menu) = space_membership_menu(spaces, SpaceMember::Project(project_id)) {
            items.push(menu);
        }
    }
    items
}
