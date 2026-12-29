//! Active projects: the star tile first in the Spaces row, a view that lists the projects being
//! worked on from every Space in one list.
//!
//! CDXC:Spaces 2026-11-12 DECISION:
//! User: "i wanna add a feature called 'active projects' and it should just show the projects that i'm actively working on from all spaces in 1 place so i can jump between them easily without switching spaces". Then, on the design page: a project is active while a session of it works, waits on the user or still runs something in the background, or was used in the last 8 hours (Q2651 B, no pins); the list is flat, in the Spaces row's order and each Space's own project order, with no Space headers (Q2652 D); a project row is the one its own Space draws, unfolded with every session (Q2653 A); a project leaves the list as soon as neither rule holds, with no fade (Q2654 A); and it works in the Project and the Unified sidebar, across every connected computer (Q2655 A). The project holding the session open now always stays, so opening a session from the list never makes it vanish under the pointer; in Ghostex Flow one the user only swiped to stays as its folded header alone, while they are there (CDXC:Islands 2026-12-28 in inputs.rs `OpenedLast`). Selecting it never moves another Space's selection, and opening a session from it keeps it selected.
//!
//! CDXC:Spaces 2026-12-28 DECISION:
//! User: "also please let's remove from "active" space old projects if possible even if they have pings/etc". A session that waits on the user keeps its project for 24 hours from when it began to wait or was last used, whichever is later, also while something it started (a dev server) still runs in the background; one that works, or waits for nothing and still runs something in the background, keeps it with no end. Only this list drops the project: the wait stays in the Inbox, on the project itself and on its own Space's tile. Supersedes the part of 2026-11-12 where a waiting session kept its project with no end.
//! SEE-ALSO: packages/settings-catalog/src/spaces.rs (`ACTIVE_PROJECTS_KEY`), assemble.rs (the list), unified_sidebar/build.rs (the Unified scope), apps/desktop/src/app/native_sidebar/active_projects.rs (the star tile).

use super::inputs::{SidebarInputs, LOCAL_MACHINE_ID};
use super::view::SessionRow;

/// The reserved Space id the Active projects tile selects. No saved Space can take it: a Space id
/// is made by the Space editor, never typed.
pub const ACTIVE_SPACE_ID: &str = "active";

/// What the tile and the Unified empty list call it.
pub const ACTIVE_SPACE_LABEL: &str = "Active projects";

/// The star the tile draws (`star-filled.svg`) and its colour, the menus' star yellow.
pub const ACTIVE_SPACE_ICON: &str = "starFilled";
pub const ACTIVE_SPACE_COLOR: &str = "#e8b931";

/// How long a project stays active after it was last used.
pub const ACTIVE_RECENT_MS: i64 = 8 * 60 * 60 * 1000;

/// How long a session that waits on the user keeps its project active.
pub const ACTIVE_WAITING_MS: i64 = 24 * 60 * 60 * 1000;

/// Whether `row` keeps its project in Active projects at `now_ms`, and when that ends because time
/// passes alone (`None` while it works, which only a store change ends).
pub(crate) fn row_keeps_active(row: &SessionRow, now_ms: u64) -> (bool, Option<u64>) {
    if row.is_browser {
        return (false, None);
    }
    if row.activity == "working" {
        return (true, None);
    }
    let ends = if row.needs_you().is_some() {
        [
            row.timing.waiting_since_ms,
            row.timing.last_interaction_ms,
            row.user_wrote_ms(),
        ]
        .into_iter()
        .flatten()
        .max()
        .map(|at| at + ACTIVE_WAITING_MS)
    } else if row.shows_background_work() {
        return (true, None);
    } else {
        row.timing
            .last_interaction_ms
            .map(|at| at + ACTIVE_RECENT_MS)
    };
    match ends {
        Some(ends) if ends > now_ms as i64 => (true, u64::try_from(ends).ok()),
        _ => (false, None),
    }
}

/// [`row_keeps_active`] over a project's rows: whether any keeps it, and the earliest time the
/// answer can change with no store change.
pub(crate) fn rows_keep_active<'a>(
    rows: impl IntoIterator<Item = &'a SessionRow>,
    now_ms: u64,
) -> (bool, Option<u64>) {
    let mut active = false;
    let mut until: Option<u64> = None;
    for row in rows {
        let (keeps, ends) = row_keeps_active(row, now_ms);
        if keeps {
            // A working row holds it with no end; a recent or waiting one until its hours are up.
            match ends {
                None if !active || until.is_some() => {
                    active = true;
                    until = None;
                }
                None => {}
                Some(ends) => {
                    if !active {
                        active = true;
                        until = Some(ends);
                    } else if let Some(current) = until {
                        until = Some(current.max(ends));
                    }
                }
            }
        }
    }
    (active, until)
}

/// Whether the Project sidebar's list takes every machine's projects (`merged.rs`): always unless
/// Separate by machine, and with it while this computer's Active projects is selected, so the list
/// still spans every connected computer (Q2655 A). The machine tabs stay (assemble.rs).
pub fn project_list_merges_machines(inputs: &SidebarInputs) -> bool {
    !inputs.settings.separate_by_machine || active_projects_selected_here(inputs)
}

fn active_projects_selected_here(inputs: &SidebarInputs) -> bool {
    inputs.settings.active_projects
        && inputs.settings.sidebar_spaces_enabled
        && inputs.ui.selected_machine_id == LOCAL_MACHINE_ID
        && inputs
            .ui
            .collapse
            .selected_space_by_section
            .get(&inputs.ui.section_key())
            .map(String::as_str)
            == Some(ACTIVE_SPACE_ID)
}
