//! The list of computers in Sort & Filter › Computers and in a project's ⋯ › Computers
//! (CDXC:RemoteMachines 2027-01-01 in sidebar_view/computers.rs).
//!
//! It is built like the Inbox's project filter: a search field, icon buttons for all, none and
//! invert, a tick per computer with Only, and the offline ones folded at the end.
//! SEE-ALSO: apps/desktop/src/app/native_inbox/projects_menu.rs (the filter it is alike with),
//! apps/desktop/src/app/native_sidebar/menu_state.rs (which keeps an open one current).

use serde_json::{json, Map, Value};

use super::commands::MenuCommand;
use super::item::MenuItem;
use crate::sidebar_view::{ListedComputer, MachineChip, NeedsYou, LOCAL_MACHINE_ID};

/// The command of every press in the list; the host turns it into `SidebarUiIntent::PickMachines`.
pub const PICK_COMPUTERS: &str = "pickComputers";
/// Folds or unfolds the offline ones, in the open menu alone.
pub const FOLD_MENU_ROWS: &str = "foldMenuRows";
/// Names the list on its first row, so the host can find the same list as it is now.
pub const COMPUTERS_LIST_KEY: &str = "computersList";

struct Computer<'a> {
    machine_id: &'a str,
    label: &'a str,
    connected: bool,
    hidden: bool,
    wait: Option<NeedsYou>,
}

/// Sort & Filter's Computers row; `None` while there is nothing to choose.
pub(super) fn computers_menu(computers: &[ListedComputer]) -> Option<MenuItem> {
    let rows: Vec<Computer<'_>> = computers
        .iter()
        .map(|computer| Computer {
            machine_id: &computer.machine_id,
            label: &computer.label,
            connected: computer.connected,
            hidden: computer.hidden,
            wait: computer.hidden_needs_you,
        })
        .collect();
    (!rows.is_empty()).then(|| menu(None, &rows))
}

/// A project's Computers row: its list while it is on several, else the one it is on. `None` while
/// only this computer is in the sidebar.
pub(super) fn project_computers_menu(
    group_id: &str,
    chips: &[MachineChip],
    computers: &[ListedComputer],
) -> Option<MenuItem> {
    let rows: Vec<Computer<'_>> = chips
        .iter()
        .filter(|chip| !chip.left_out)
        .map(|chip| Computer {
            machine_id: &chip.machine_id,
            label: &chip.name,
            connected: computers
                .iter()
                .find(|computer| computer.machine_id == chip.machine_id)
                .is_none_or(|computer| computer.connected),
            hidden: chip.hidden,
            wait: chip.hidden_needs_you,
        })
        .collect();
    match rows.as_slice() {
        [] => None,
        [only] => Some(MenuItem {
            label: Some(format!("On {}", only.label)),
            disabled: true,
            extra: extra(json!({ "computerIcon": only.machine_id })),
            ..MenuItem::default()
        }),
        _ => Some(menu(Some(group_id), &rows)),
    }
}

/// "2 of 25".
pub fn computers_shown(shown: usize, all: usize) -> String {
    format!("{shown} of {all}")
}

fn menu(group_id: Option<&str>, computers: &[Computer<'_>]) -> MenuItem {
    let shown = computers.iter().filter(|computer| !computer.hidden).count();
    let suffix = match shown == computers.len() {
        true => "All".to_string(),
        false => computers_shown(shown, computers.len()),
    };
    MenuItem {
        suffix: Some(suffix),
        ..MenuItem::submenu(
            "Computers",
            "device-desktop",
            rows(group_id, computers, shown),
        )
        .with_beside()
    }
}

fn rows(group_id: Option<&str>, computers: &[Computer<'_>], shown: usize) -> Vec<MenuItem> {
    let all: Vec<&str> = (computers.iter())
        .map(|computer| computer.machine_id)
        .collect();
    let command = |pick: &str, machine_id: Option<&str>| {
        let mut command = json!({ "type": PICK_COMPUTERS, "pick": pick });
        if let Some(group_id) = group_id {
            command["groupId"] = json!(group_id);
        }
        if let Some(machine_id) = machine_id {
            command["machineId"] = json!(machine_id);
        }
        // A tick's command stays the same whatever computers there are: an open menu finds its
        // rows by it.
        if pick != "toggle" {
            command["machines"] = json!(all);
        }
        command
    };
    let tool = |label: &str, icon: &str, pick: &str, works: bool| {
        json!({
            "label": label,
            "icon": icon,
            "disabled": !works,
            "keepOpen": true,
            "command": command(pick, None),
        })
    };
    let mut rows = vec![MenuItem {
        search: Some("Search"),
        extra: extra(json!({
            "id": "tools",
            COMPUTERS_LIST_KEY: group_id.unwrap_or_default(),
            "noLetters": true,
            "tools": [
                tool("Select all", "checks", "all", shown < computers.len()),
                tool("Deselect all", "square-minus", "none", shown > 0),
                tool("Invert the selection", "switch-horizontal", "invert", true),
            ],
        })),
        ..MenuItem::default()
    }];
    let row = |computer: &Computer<'_>| {
        let id = computer.machine_id;
        let mut more = json!({
            "id": id,
            "computerIcon": id,
            "picks": true,
            "noLetters": true,
        });
        if computer.hidden || shown > 1 {
            more["only"] = json!({
                "label": "Only",
                "ariaLabel": format!("Show only {}", computer.label),
                "keepOpen": true,
                "command": command("only", Some(id)),
            });
        }
        if !computer.connected {
            more["away"] = json!(true);
        }
        if let Some(wait) = computer.wait.filter(|_| computer.hidden) {
            more["wait"] = json!(wait.as_str());
        }
        MenuItem {
            label: Some(computer.label.to_string()),
            suffix: (id == LOCAL_MACHINE_ID).then(|| "This computer".to_string()),
            command: Some(MenuCommand::host(command("toggle", Some(id)))),
            keep_open: true,
            checked: !computer.hidden,
            extra: extra(more),
            ..MenuItem::default()
        }
    };
    let (here, away): (Vec<_>, Vec<_>) = computers.iter().partition(|computer| computer.connected);
    rows.extend(here.iter().map(|computer| row(computer)));
    if away.is_empty() {
        return rows;
    }
    rows.push(MenuItem::separator());
    let folded: Vec<Value> = (away.iter())
        .map(|computer| row(computer).to_json())
        .collect();
    let wait = crate::sidebar_view::most_urgent(
        (away.iter()).map(|computer| computer.wait.filter(|_| computer.hidden)),
    );
    let mut more = json!({
        "id": "offline",
        "fold": false,
        "firstClickOnly": true,
        "noLetters": true,
        "folded": folded,
    });
    if let Some(wait) = wait {
        more["wait"] = json!(wait.as_str());
    }
    rows.push(MenuItem {
        label: Some("Offline".to_string()),
        suffix: Some(away.len().to_string()),
        command: Some(MenuCommand::host(json!({ "type": FOLD_MENU_ROWS }))),
        keep_open: true,
        extra: extra(more),
        ..MenuItem::default()
    });
    rows
}

fn extra(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(id: &str, connected: bool, hidden: bool) -> ListedComputer {
        ListedComputer {
            machine_id: id.to_string(),
            label: id.to_uppercase(),
            connected,
            hidden,
            hidden_needs_you: hidden.then_some(NeedsYou::Question),
        }
    }

    #[test]
    fn the_offline_ones_are_folded_at_the_end_and_say_what_waits() {
        let computers = [
            computer("local", true, false),
            computer("a", false, true),
            computer("b", true, true),
        ];
        let menu = computers_menu(&computers).unwrap();
        assert_eq!(menu.suffix.as_deref(), Some("1 of 3"));
        let rows: Vec<Value> = menu
            .children
            .unwrap()
            .iter()
            .map(MenuItem::to_json)
            .collect();
        assert_eq!(rows[0]["search"]["placeholder"], "Search");
        assert_eq!(rows[1]["label"], "LOCAL");
        assert!(rows[1].get("only").is_none(), "it is the only one already");
        assert_eq!(rows[2]["label"], "B");
        assert_eq!(rows[2]["wait"], "question");
        let offline = rows.last().unwrap();
        assert_eq!(offline["suffix"], "1");
        assert_eq!(offline["wait"], "question");
        assert_eq!(offline["folded"][0]["label"], "A");
    }

    #[test]
    fn a_project_on_one_computer_only_says_which() {
        let chip = |id: &str, left_out: bool| MachineChip {
            name: id.to_string(),
            machine_id: id.to_string(),
            left_out,
            ..MachineChip::default()
        };
        assert!(project_computers_menu("g", &[], &[]).is_none());
        let one = project_computers_menu("g", &[chip("a", false), chip("b", true)], &[]).unwrap();
        assert_eq!(one.label.as_deref(), Some("On a"));
        assert!(one.disabled && one.children.is_none());
        let two = project_computers_menu("g", &[chip("a", false), chip("b", false)], &[]).unwrap();
        assert_eq!(two.suffix.as_deref(), Some("All"));
    }
}
