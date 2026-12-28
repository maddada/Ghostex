//! A project's Folders › submenu, and the menu one of its folder rows opens on a right-click (the
//! rows the folder count chip unfolds under the header).
//!
//! CDXC:Projects 2026-12-15 DECISION: user (Q1584 to Q1586, "Projects with several folders"): a
//! project keeps a main folder and gains extra folders; the project menu's Folders › lists the
//! main folder (starred) and each extra folder with Make Main Folder, Open Folder, Copy Path and
//! Remove from Project, then Add Folder…. Every project but a worktree and a bot has the row, so a
//! one-folder project can add its first extra folder. Add Folder… needs this computer's folder
//! picker, so a connected computer's project and the phone have no Add Folder….
//! SEE-ALSO: server/src/domain/project_folders.rs (the rules), apps/desktop/src/app/native_sidebar/project_folders.rs
//! (the chip and rows), apps/mobile/app/src/components/sessions/ProjectFolders.tsx (the phone's).

use crate::sidebar_view::view::ProjectContextView;

use super::commands::{message, MenuCommand};
use super::item::MenuItem;

/// The last part of a folder's path, either separator.
pub fn folder_display_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

/// What a right-click on one folder row shows: `folder` is `None` for the main folder. `computer`
/// is the other computer the project is on.
pub fn project_folder_menu(
    group_id: &str,
    project: &ProjectContextView,
    folder: Option<&str>,
    computer: Option<&str>,
) -> Vec<MenuItem> {
    let command = MenuCommand::command;
    let Some(folder) = folder else {
        return vec![
            MenuItem::row(
                "Open Folder",
                "folder-open",
                command(message::open_project_in_finder(group_id)),
            ),
            MenuItem::copy_path(
                computer,
                command(message::copy_path(&project.path, computer)),
            ),
        ];
    };
    let missing = project
        .missing_extra_folders
        .iter()
        .any(|gone| gone == folder);
    let mut rows = Vec::new();
    if !missing {
        rows.push(MenuItem::row(
            "Make Main Folder",
            "star",
            command(message::set_project_main_folder(group_id, folder)),
        ));
        rows.push(MenuItem::row(
            "Open Folder",
            "folder-open",
            command(message::open_project_folder_path(group_id, folder)),
        ));
    }
    rows.push(MenuItem::copy_path(
        computer,
        command(message::copy_path(folder, computer)),
    ));
    rows.push(MenuItem::separator());
    rows.push(
        MenuItem::row(
            "Remove from Project",
            "folder-minus",
            command(message::remove_project_folder(group_id, folder)),
        )
        .with_danger(),
    );
    rows
}

/// The Folders › submenu's rows: the main folder, each extra folder, then Add Folder… on this
/// computer's projects.
pub(crate) fn folder_rows(
    group_id: &str,
    project: &ProjectContextView,
    is_remote: bool,
    computer: Option<&str>,
) -> Vec<MenuItem> {
    let mut rows = vec![MenuItem::submenu(
        folder_display_name(&project.path),
        "star",
        project_folder_menu(group_id, project, None, computer),
    )
    .with_tag("main")];
    for extra in &project.extra_folders {
        let missing = project
            .missing_extra_folders
            .iter()
            .any(|gone| gone == extra);
        let row = MenuItem::submenu(
            folder_display_name(extra),
            "folder",
            project_folder_menu(group_id, project, Some(extra), computer),
        );
        rows.push(if missing {
            row.with_tag("missing")
        } else {
            row
        });
    }
    if !is_remote {
        rows.push(MenuItem::separator());
        rows.push(MenuItem::row(
            "Add Folder…",
            "folder-plus",
            MenuCommand::command(message::add_project_folder(group_id)),
        ));
    }
    rows
}
