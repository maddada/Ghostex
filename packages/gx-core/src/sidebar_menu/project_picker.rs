//! The rows of a menu's list of projects to pick from, and what tells two of one name apart.
//!
//! CDXC:Projects 2027-01-01 DECISION:
//! User, of Move to Project's list as tall as the window: "please let's not show this massive thing make it shorter please and with a filter bar for project names / always use this new one". Every list of projects to pick from has a filter field that takes what is typed and a height it scrolls inside. In a menu that is these rows (drawn by apps/desktop/src/app/native_sidebar/menu_state.rs `open_page`), in a dialog `ModalProjectPicker` (native_modal_kit/project_picker.rs), above the chat box draft_project_picker.rs.

use super::commands::MenuCommand;
use super::item::MenuItem;
use crate::sidebar_view::merged::distinguishing_path;

/// The placeholder of the filter field.
pub const PROJECT_PICKER_PLACEHOLDER: &str = "Search projects";

/// One project of the list, and what picking it does.
pub(crate) struct PickedProject<'a> {
    pub(crate) name: &'a str,
    pub(crate) path: &'a str,
    pub(crate) command: MenuCommand,
}

/// The page's rows. The first one asks for the filter field.
pub(crate) fn project_picker_rows(projects: Vec<PickedProject<'_>>) -> Vec<MenuItem> {
    let places: Vec<(&str, &str)> = (projects.iter())
        .map(|project| (project.name, project.path))
        .collect();
    let notes = same_name_notes(&places);
    let mut rows: Vec<MenuItem> = (projects.into_iter().zip(notes))
        .map(|(project, detail)| MenuItem {
            detail,
            ..MenuItem::row(project.name, "folder", project.command)
        })
        .collect();
    if let Some(first) = rows.first_mut() {
        first.search = Some(PROJECT_PICKER_PLACEHOLDER);
    }
    rows
}

/// For each `(name, folder)`, the end of its folder that tells it from the others with its name:
/// `clients/website` beside `demos/website`. `None` for a name no other one has.
pub fn same_name_notes(projects: &[(&str, &str)]) -> Vec<Option<String>> {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    (projects.iter().enumerate())
        .map(|(index, (name, path))| {
            let others: Vec<&str> = (projects.iter().enumerate())
                .filter(|(other, (sibling, _))| *other != index && same(sibling, name))
                .map(|(_, (_, path))| *path)
                .collect();
            (!others.is_empty() && !path.is_empty()).then(|| distinguishing_path(path, &others))
        })
        .collect()
}
