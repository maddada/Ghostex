//! The Projects menu above the Inbox: which projects it shows. Its rows come back as `inboxMenu`
//! commands (menus.rs).
//!
//! CDXC:Inbox 2026-12-31 DECISION:
//! User, of the menu with muted projects dimmed in between the others: "please here move muted to the end of the list collapsed and when i select one of those we unmute it basically", "also please i want stuff like deselect all select all etc (just icon button for each)". So the muted ones stand folded at the end each time the menu opens, a pick there is the sidebar's own Unmute, and the row of icon buttons on top never unmutes anything. It supersedes muted rows that could not be picked.
//! SEE-ALSO: apps/mobile/app/src/inbox/ (the phone's filter).

use std::collections::{BTreeMap, HashSet};

use ghostex_gx_core::{InboxList, InboxProject, MachineId, ProjectKey};
use ghostex_i18n::{tr, tr_args};
use gpui::Context;
use serde_json::{Map, Value, json};

use super::menus::PROJECTS_MENU;
use crate::GhostexGpuiApp;
use crate::app::screenshot_mode::masked_string;

/// How the menu stands while it is open.
#[derive(Default)]
struct Standing<'a> {
    muted_open: bool,
    /// The projects it had when it opened. One that comes later goes below them, so no row moves
    /// under the pointer.
    known: Option<&'a HashSet<String>>,
}

/// The rows of the menu as it opens.
pub(super) fn projects_menu(list: &InboxList) -> Vec<Value> {
    menu_rows(list, &Standing::default())
}

fn menu_rows(list: &InboxList, standing: &Standing<'_>) -> Vec<Value> {
    if list.projects.is_empty() {
        return Vec::new();
    }
    let (mut muted, mut choices): (Vec<&InboxProject>, Vec<&InboxProject>) =
        list.projects.iter().partition(|project| project.muted);
    if let Some(known) = standing.known {
        // Stable: each part keeps the sidebar's order.
        for part in [&mut muted, &mut choices] {
            part.sort_by_key(|project| !known.contains(&project.key()));
        }
    }
    let ticked = choices.iter().filter(|project| !project.left_out).count();
    let mut rows = vec![tools(ticked, choices.len())];
    rows.extend(choices.iter().map(|project| {
        let mut row = project_row(project);
        row["checked"] = json!(!project.left_out);
        row["command"] = json!({
            "type": "inboxMenu",
            "op": "project",
            "machineId": project.machine.remote_id(),
            "projectId": project.project_id,
            "leftOut": !project.left_out,
        });
        if project.left_out || ticked > 1 {
            let name = masked_string(project.name.clone());
            row["only"] = json!({
                "label": "Only",
                "ariaLabel": tr_args("Show only {project}", &[("project", &name)]),
                "keepOpen": true,
                "command": {
                    "type": "inboxMenu",
                    "op": "projectOnly",
                    "machineId": project.machine.remote_id(),
                    "projectId": project.project_id,
                },
            });
        }
        row
    }));
    if muted.is_empty() {
        return rows;
    }
    if !choices.is_empty() {
        rows.push(json!({ "separator": true }));
    }
    let muted: Vec<Value> = muted.into_iter().map(muted_row).collect();
    let mut head = json!({
        "id": "muted",
        "label": "Muted",
        "suffix": muted.len().to_string(),
        "fold": standing.muted_open,
        "keepOpen": true,
        "firstClickOnly": true,
        "command": { "type": "inboxMenu", "op": "mutedProjects" },
    });
    if standing.muted_open {
        rows.push(head);
        rows.extend(muted);
    } else {
        // The menu is as wide as they need, so it keeps its width as they unfold.
        head["folded"] = Value::Array(muted);
        rows.push(head);
    }
    rows
}

fn project_row(project: &InboxProject) -> Value {
    let mut row = json!({
        "id": project.key(),
        "label": project.name,
        "keepOpen": true,
        "noLetters": true,
        "picks": true,
    });
    if let Some(computer) = &project.computer {
        row["suffix"] = json!(computer);
    }
    row
}

fn muted_row(project: &InboxProject) -> Value {
    let mut row = project_row(project);
    row["dim"] = json!(true);
    // A second click in the same place would unmute the project that moved there.
    row["firstClickOnly"] = json!(true);
    row["tooltip"] = json!("Unmute and show here");
    row["command"] = json!({
        "type": "inboxMenu",
        "op": "unmuteProject",
        "machineId": project.machine.remote_id(),
        "projectId": project.project_id,
    });
    row
}

/// The icon buttons on top; one with nothing to do is dimmed.
fn tools(ticked: usize, all: usize) -> Value {
    let button = |label: &str, icon: &str, pick: &str, works: bool| {
        json!({
            "label": label,
            "icon": icon,
            "disabled": !works,
            "keepOpen": true,
            "command": { "type": "inboxMenu", "op": "pickProjects", "pick": pick },
        })
    };
    json!({
        "id": "tools",
        "noLetters": true,
        "tools": [
            button("Select all", "checks", "all", ticked < all),
            button("Deselect all", "square-minus", "none", ticked > 0),
            button("Invert the selection", "switch-horizontal", "invert", all > 0),
        ],
    })
}

/// What each computer is asked to leave out, or show again, so that `shows` holds: the changes only.
fn left_out_changes(
    list: &InboxList,
    shows: impl Fn(&InboxProject) -> bool,
) -> Vec<(MachineId, Map<String, Value>)> {
    let mut changes: BTreeMap<MachineId, Map<String, Value>> = BTreeMap::new();
    for project in list.choices() {
        let left_out = !shows(project);
        if left_out != project.left_out {
            changes
                .entry(project.machine.clone())
                .or_default()
                .insert(project.project_id.clone(), json!(left_out));
        }
    }
    changes.into_iter().collect()
}

impl GhostexGpuiApp {
    pub(crate) fn inbox_projects_menu_is_open(&self) -> bool {
        (self.native_sidebar.menu.as_ref()).is_some_and(|menu| menu.opened_by(PROJECTS_MENU))
    }

    /// The menu stays open while its rows are ticked: its ticks follow the list.
    pub(crate) fn refresh_open_inbox_projects_menu(&mut self) {
        self.redraw_inbox_projects_menu(false);
    }

    /// A click on the folded Muted row, or on the open one.
    pub(super) fn toggle_muted_inbox_projects(&mut self) {
        self.redraw_inbox_projects_menu(true);
    }

    fn redraw_inbox_projects_menu(&mut self, toggle_muted: bool) {
        let list = self.gx_store.inbox.list();
        let known = self.gx_store.inbox.projects_when_opened();
        let Some(panel) = (self.native_sidebar.menu.as_mut())
            .filter(|menu| menu.opened_by(PROJECTS_MENU))
            .and_then(|menu| menu.panels.first_mut())
        else {
            return;
        };
        let was_open = panel.items.iter().any(|item| item["fold"] == true);
        let rows = menu_rows(
            &list,
            &Standing {
                muted_open: was_open != toggle_muted,
                known,
            },
        );
        if rows != panel.items {
            panel.replace_items_in_place(rows);
        }
    }

    /// Select all, Deselect all and Invert the selection. Muted projects stay muted.
    pub(super) fn pick_inbox_projects(&mut self, pick: &str, cx: &mut Context<Self>) {
        let pick = pick.to_string();
        self.show_inbox_projects(
            |project| match pick.as_str() {
                "all" => true,
                "none" => false,
                _ => project.left_out,
            },
            cx,
        );
    }

    /// Only this one of the projects that aren't muted.
    pub(super) fn show_only_inbox_project(&mut self, only: &ProjectKey, cx: &mut Context<Self>) {
        self.show_inbox_projects(
            |project| project.machine == only.machine && project.project_id == only.project_id,
            cx,
        );
    }

    fn show_inbox_projects(
        &mut self,
        shows: impl Fn(&InboxProject) -> bool,
        cx: &mut Context<Self>,
    ) {
        let list = self.gx_store.inbox.list();
        for (machine, left_out) in left_out_changes(&list, shows) {
            let params = json!({ "op": "projects", "leftOut": left_out });
            self.gx_store_choose_inbox_project(machine, params, cx);
        }
    }
}

/// What an empty Inbox says while the menu is why: nothing in it is ticked. `None` otherwise.
pub(super) fn nothing_picked_words(list: &InboxList) -> Option<(&'static str, &'static str)> {
    if !list.nothing_picked() {
        return None;
    }
    let words = if list.choices().next().is_none() {
        (
            tr("Every project here is muted"),
            tr("Unmute one in the projects menu above to see what waits there."),
        )
    } else {
        (
            tr("No projects selected"),
            tr("Tick one in the projects menu above to see what waits there."),
        )
    };
    Some(words)
}
