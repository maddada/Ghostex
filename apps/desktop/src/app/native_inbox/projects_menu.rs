//! The Projects menu above the Inbox: which projects it shows. Its rows come back as `inboxMenu`
//! commands (menus.rs).
//!
//! CDXC:Inbox 2026-12-31 DECISION:
//! User, of the menu with muted projects dimmed in between the others: "please here move muted to the end of the list collapsed and when i select one of those we unmute it basically", "also please i want stuff like deselect all select all etc (just icon button for each)". So the muted ones stand folded at the end each time the menu opens, a pick there is the sidebar's own Unmute, and the row of icon buttons on top never unmutes anything. It supersedes muted rows that could not be picked.
//! SEE-ALSO: apps/mobile/app/src/inbox/ (the phone's filter).

use std::collections::{BTreeMap, HashSet};

use ghostex_gx_core::{InboxList, InboxProject, MachineId, PROJECT_PICKER_PLACEHOLDER, ProjectKey};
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
    let choices = InboxList::lines(choices);
    let muted = InboxList::lines(muted);
    let shows = |line: &Vec<&InboxProject>| line.iter().all(|project| !project.left_out);
    let ticked = choices.iter().filter(|line| shows(line)).count();
    let mut rows = vec![tools(ticked, choices.len())];
    rows.extend(choices.iter().map(|line| {
        let project = line[0];
        let ticks = shows(line);
        let mut row = line_row(line);
        row["checked"] = json!(ticks);
        row["command"] = json!({
            "type": "inboxMenu",
            "op": "project",
            "copies": copies(line),
            "leftOut": ticks,
        });
        if !ticks || ticked > 1 {
            let name = masked_string(project.name.clone());
            row["only"] = json!({
                "label": "Only",
                "ariaLabel": tr_args("Show only {project}", &[("project", &name)]),
                "keepOpen": true,
                "command": {
                    "type": "inboxMenu",
                    "op": "projectOnly",
                    "copies": copies(line),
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
    let muted: Vec<Value> = muted.iter().map(|line| muted_row(line)).collect();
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

/// Says after two projects of one name on one computer which folder each is.
pub(super) fn note_same_names(rows: &mut [Value], list: &InboxList, app: &GhostexGpuiApp) {
    let named: Vec<(MachineId, String, String)> = (list.projects.iter())
        .map(|project| {
            let name = match &project.computer {
                Some(computer) => format!("{} {computer}", project.name),
                None => project.name.clone(),
            };
            (project.machine.clone(), project.project_id.clone(), name)
        })
        .collect();
    let notes = app.gx_store_same_name_notes(&named);
    let noted: BTreeMap<String, String> = (list.projects.iter().zip(notes))
        .filter_map(|(project, note)| Some((project.key(), masked_string(note?))))
        .collect();
    let write = |row: &mut Value| {
        if let Some(note) = row["id"].as_str().and_then(|id| noted.get(id)) {
            row["detail"] = json!(note);
        }
    };
    for row in rows {
        if let Some(folded) = row.get_mut("folded").and_then(Value::as_array_mut) {
            folded.iter_mut().for_each(write);
        }
        write(row);
    }
}

/// Every copy of the project a line stands for, for its command.
fn copies(line: &[&InboxProject]) -> Value {
    (line.iter())
        .map(|project| {
            json!({
                "machineId": project.machine.remote_id(),
                "projectId": project.project_id,
            })
        })
        .collect()
}

/// The copies a line's command names.
pub(super) fn copies_of(command: &Value) -> Vec<ProjectKey> {
    (command["copies"].as_array().into_iter().flatten())
        .filter_map(|copy| {
            Some(ProjectKey {
                machine: match copy["machineId"].as_str() {
                    Some(id) => MachineId::Remote(id.to_string()),
                    None => MachineId::Local,
                },
                project_id: copy["projectId"].as_str()?.to_string(),
            })
        })
        .collect()
}

fn line_row(line: &[&InboxProject]) -> Value {
    let project = line[0];
    let mut row = json!({
        "id": project.key(),
        "label": project.name,
        "keepOpen": true,
        "noLetters": true,
        "picks": true,
    });
    if let (Some(computer), [_]) = (&project.computer, line) {
        row["suffix"] = json!(computer);
        row["computer"] = json!(project.machine.remote_id());
    }
    row
}

fn muted_row(line: &[&InboxProject]) -> Value {
    let mut row = line_row(line);
    row["dim"] = json!(true);
    // A second click in the same place would unmute the project that moved there.
    row["firstClickOnly"] = json!(true);
    row["tooltip"] = json!("Unmute and show here");
    row["command"] = json!({
        "type": "inboxMenu",
        "op": "unmuteProject",
        "copies": copies(line),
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
        "search": { "placeholder": PROJECT_PICKER_PLACEHOLDER, "startsFirst": true },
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
        let Some(panel) = (self.native_sidebar.menu.as_ref())
            .filter(|menu| menu.opened_by(PROJECTS_MENU))
            .and_then(|menu| menu.panels.first())
        else {
            return;
        };
        let was_open = panel.all_items().iter().any(|item| item["fold"] == true);
        let mut rows = menu_rows(
            &list,
            &Standing {
                muted_open: was_open != toggle_muted,
                known,
            },
        );
        note_same_names(&mut rows, &list, self);
        let Some(panel) =
            (self.native_sidebar.menu.as_mut()).and_then(|menu| menu.panels.first_mut())
        else {
            return;
        };
        if rows != panel.all_items() {
            panel.replace_items_in_place(rows);
        }
        // At the end of a long menu the muted ones unfold below its edge: as many as fit come into
        // view, and nothing moves when they already are.
        let unfolded = panel.items.iter().position(|item| item["fold"] == true);
        if let Some(row) = unfolded.filter(|_| toggle_muted) {
            panel.scroll.scroll_to_top_of_item(row);
        }
    }

    /// Select all, Deselect all and Invert the selection. Muted projects stay muted.
    pub(super) fn pick_inbox_projects(&mut self, pick: &str, cx: &mut Context<Self>) {
        // Inverting goes by what the lines say: one is ticked when all of its copies are.
        let list = self.gx_store.inbox.list();
        let inverted: HashSet<String> = (InboxList::lines(list.choices().collect()).iter())
            .filter(|line| line.iter().any(|project| project.left_out))
            .flatten()
            .map(|project| project.key())
            .collect();
        self.show_inbox_projects(
            |project| match pick {
                "all" => true,
                "none" => false,
                _ => inverted.contains(&project.key()),
            },
            cx,
        );
    }

    /// Only this one of the projects that aren't muted.
    pub(super) fn show_only_inbox_project(&mut self, only: &[ProjectKey], cx: &mut Context<Self>) {
        self.show_inbox_projects(
            |project| {
                (only.iter()).any(|copy| {
                    copy.machine == project.machine && copy.project_id == project.project_id
                })
            },
            cx,
        );
    }

    /// A line ticked or unticked, on every computer that has the project.
    pub(super) fn leave_out_inbox_projects(
        &mut self,
        copies: &[ProjectKey],
        left_out: bool,
        cx: &mut Context<Self>,
    ) {
        let list = self.gx_store.inbox.list();
        let is_copy = |project: &InboxProject| {
            (copies.iter()).any(|copy| {
                copy.machine == project.machine && copy.project_id == project.project_id
            })
        };
        let shows = |project: &InboxProject| match is_copy(project) {
            true => !left_out,
            false => !project.left_out,
        };
        for (machine, left_out) in left_out_changes(&list, shows) {
            let params = json!({ "op": "projects", "leftOut": left_out });
            self.gx_store_choose_inbox_project(machine, params, cx);
        }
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

/// Under "All caught up" when a project that isn't ticked has something waiting.
pub(super) const WAITS_UNTICKED: &str = "Nothing waits in the projects shown here. More waits in projects that aren't ticked in the menu above.";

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

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str, muted: bool, left_out: bool) -> InboxProject {
        InboxProject {
            same: None,
            machine: MachineId::Local,
            computer: None,
            project_id: id.to_string(),
            name: id.to_string(),
            muted,
            muted_by_space: false,
            left_out,
            unread: 0,
            pings: Vec::new(),
            review: Vec::new(),
            finished: Vec::new(),
            suggestions: Vec::new(),
            snoozed: Vec::new(),
            marks_pings_read: true,
        }
    }

    fn list(projects: Vec<InboxProject>) -> InboxList {
        InboxList {
            projects,
            ..InboxList::default()
        }
    }

    fn labels(rows: &[Value]) -> Vec<&str> {
        (rows.iter())
            .filter_map(|row| row["label"].as_str())
            .collect()
    }

    fn works(rows: &[Value]) -> Vec<bool> {
        let tools = rows[0]["tools"].as_array().unwrap();
        tools.iter().map(|tool| tool["disabled"] == false).collect()
    }

    #[test]
    fn muted_projects_stand_folded_at_the_end() {
        let list = list(vec![
            project("a", false, false),
            project("b", true, false),
            project("c", false, true),
        ]);
        let rows = projects_menu(&list);
        assert_eq!(labels(&rows), ["a", "c", "Muted"]);
        assert_eq!(rows.last().unwrap()["suffix"], "1");
        assert_eq!(works(&rows), [true, true, true]);
        let open = Standing {
            muted_open: true,
            known: None,
        };
        let rows = menu_rows(&list, &open);
        assert_eq!(labels(&rows), ["a", "c", "Muted", "b"]);
        assert_eq!(rows.last().unwrap()["command"]["op"], "unmuteProject");
    }

    #[test]
    fn without_muted_projects_there_is_no_muted_row_and_idle_buttons_are_dimmed() {
        let all = projects_menu(&list(vec![project("a", false, false)]));
        assert_eq!(labels(&all), ["a"]);
        assert_eq!(works(&all), [false, true, true]);
        assert!(all[1].get("only").is_none());
        let muted = projects_menu(&list(vec![project("a", true, false)]));
        assert_eq!(works(&muted), [false, false, false]);
    }

    #[test]
    fn a_project_that_comes_later_goes_below() {
        let list = list(vec![
            project("new", false, false),
            project("a", false, false),
        ]);
        let known = HashSet::from([project("a", false, false).key()]);
        let standing = Standing {
            muted_open: false,
            known: Some(&known),
        };
        assert_eq!(labels(&menu_rows(&list, &standing)), ["a", "new"]);
    }

    #[test]
    fn the_same_project_on_two_computers_is_one_line() {
        let there = |id: &str, same: Option<&str>, left_out: bool| InboxProject {
            machine: MachineId::Remote("m2".to_string()),
            computer: Some("Studio".to_string()),
            same: same.map(str::to_string),
            name: "a".to_string(),
            ..project(id, false, left_out)
        };
        let here = InboxProject {
            same: Some("repo".to_string()),
            ..project("a", false, false)
        };
        let list = list(vec![
            here,
            there("a2", Some("repo"), true),
            there("a3", None, false),
        ]);
        assert_eq!(list.projects_label(), "1 of 2 projects");
        let rows = projects_menu(&list);
        assert_eq!(labels(&rows), ["a", "a"]);
        // One copy is left out, so the line isn't ticked and a click shows both.
        assert_eq!(rows[1]["checked"], false);
        assert_eq!(rows[1]["command"]["leftOut"], false);
        assert_eq!(copies_of(&rows[1]["command"]).len(), 2);
        assert!(rows[1].get("suffix").is_none());
        assert_eq!(rows[2]["suffix"], "Studio");
        assert_eq!(rows[2]["computer"], "m2");
    }

    #[test]
    fn select_all_sends_the_changes_and_never_a_muted_project() {
        let list = list(vec![
            project("a", false, false),
            project("b", true, true),
            project("c", false, true),
        ]);
        let changes = left_out_changes(&list, |_| true);
        assert_eq!(changes.len(), 1);
        assert_eq!(Value::Object(changes[0].1.clone()), json!({ "c": false }));
    }

    #[test]
    fn the_button_and_the_empty_page_say_that_nothing_is_picked() {
        let none = list(vec![project("a", false, true), project("b", true, false)]);
        assert_eq!(none.projects_label(), "No projects");
        assert_eq!(
            nothing_picked_words(&none).unwrap().0,
            "No projects selected"
        );
        let muted = list(vec![project("b", true, false)]);
        assert_eq!(muted.projects_label(), "No projects");
        assert!(nothing_picked_words(&muted).unwrap().0.contains("muted"));
        assert_eq!(list(Vec::new()).projects_label(), "All projects");
        assert!(nothing_picked_words(&list(Vec::new())).is_none());
    }
}
