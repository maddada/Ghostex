//! The page's menus, drawn by the sidebar's menu builder: an item's own, a question's Choices, a
//! project's and the whole Inbox's ⋯, and which projects the Inbox shows. Their rows come back as `inboxMenu` commands
//! (native_sidebar/actions.rs).

use ghostex_gx_chat_core::extras::inbox_hints::PINGS_READ;
use ghostex_gx_chat_core::extras::page_menu::{self, PageAction};
use ghostex_gx_chat_core::extras::{inbox_review, inbox_snooze_all};
use ghostex_gx_core::{InboxList, InboxMark, InboxProject, InboxStepId, MachineId, SessionKey};
use ghostex_gx_protocol::suggestion_ratings;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement as _, IntoElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, point, px,
};
use serde_json::{Value, json};

use super::page::InboxPage;
use super::parts::{icon_button, small_button};
use super::rows::text;
use crate::GhostexGpuiApp;
use crate::app::gx_store::{
    InboxItemRef, InboxSweep, InboxWrite, SnoozeSection, can_read_pings, done_words, merge_picks,
    offered, sweep_count,
};
use crate::app::native_sidebar::menus::{
    MenuOwner, SidebarMenuAlign, SidebarMenuOpener, press_position, record_menu_owner,
};
use crate::app::window::native_modal_kit::{ModalPalette, hsla, ui_focus_ring_inset};

pub(super) const PROJECTS_MENU: &str = "inbox-projects";

/// Makes a menu's rows when it opens: they are far more work than the button that opens them.
pub(super) type MenuItems = std::rc::Rc<dyn Fn() -> Vec<Value>>;

fn machine_of(command: &Value) -> MachineId {
    match command["machineId"].as_str() {
        Some(id) => MachineId::Remote(id.to_string()),
        None => MachineId::Local,
    }
}

/// Runs `command`, one that `row` offers. `words` say what was done, for its Undo.
fn answer_command(session: &SessionKey, row: &Value, command: &Value, words: &str) -> Value {
    json!({
        "type": "inboxMenu",
        "op": "answer",
        "machineId": session.machine.remote_id(),
        "projectId": session.project_id,
        "sessionId": session.session_id,
        "item": row["id"],
        "offer": row["offer"],
        "command": command,
        "words": done_words(words, text(row, "title")),
    })
}

/// A question's answers.
pub(super) fn choices(session: &SessionKey, row: &Value) -> Vec<Value> {
    row["answers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|answer| {
            let label = text(answer, "label");
            let description = text(answer, "description");
            let mut item = json!({
                "label": label,
                "detail": description,
                "twoLineRow": true,
                "command": answer_command(session, row, &answer["command"], &format!("Sent: {label}")),
            });
            // An answer that goes on in its chat (an expiring reset's prepared prompt).
            item["command"]["opensChat"] = json!(answer["opensChat"] == true);
            if answer["recommended"] == true {
                item["tag"] = json!("Recommended");
            }
            item
        })
        .collect()
}

/// Whose ⋯ an item's menu is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuPlace {
    /// A row's, and its right click's.
    Row,
    /// The item's that is open in Catch up, whose bar has Seen or Merge, Reply, Snooze and Seen, and whose
    /// page has its own Ask for changes.
    CatchUp,
    /// The card's its row opened, whose foot has the same but Snooze.
    Card,
}

/// What an item's ⋯ has at `place`. `key` names the item; `gone` when it was answered somewhere else; `agents_shown` when its
/// card shows its links and numbers.
///
/// `finds`: its page is there to see, so Find in page can look through it.
///
/// Which rows and in what order is the item's own `menu` (gx-chat-core `extras/inbox_menu.rs`), the
/// same one its row has in the chat.
pub(super) fn item_menu(
    session: &SessionKey,
    row: &Value,
    key: &str,
    place: MenuPlace,
    gone: bool,
    agents_shown: bool,
    finds: bool,
) -> Vec<Value> {
    let on_screen = place != MenuPlace::Row;
    let command = |op: &str| {
        json!({
            "type": "inboxMenu",
            "op": op,
            "machineId": session.machine.remote_id(),
            "projectId": session.project_id,
            "sessionId": session.session_id,
        })
    };
    // The page's own rows (gx-chat-core `extras/page_menu.rs`); on a done row they are the menu.
    let page_rows = |entries: &[Value]| page_rows(entries, session, row);
    let answered = gone || row["busy"] == true;
    let mut chat = command("chat");
    if row["finished"] != true && !gone {
        chat["ask"] = row["id"].clone();
    }
    let page_on_screen = on_screen && row["page"].is_object();
    let done = |rows: Vec<Value>| {
        let rows = headed(rows);
        if page_on_screen && on_this_client(PageAction::Reload) {
            add_page_on_screen_rows(rows, finds)
        } else {
            rows
        }
    };
    let own_page = page_on_screen.then(|| {
        let mut page = command("page");
        page["url"] = row["page"]["url"].clone();
        json!({ "label": "Open page on its own", "icon": "external-link", "command": page })
    });
    // Runs one of the item's own commands: in Catch up, which goes on with it, or from the list.
    let run = |op: &str, words: &str, command: &Value| {
        if on_screen {
            run_command(op, key, words, command)
        } else {
            answer_command(session, row, command, words)
        }
    };
    let write = |op: &str| json!({ "type": "inboxMenu", "op": op, "key": key });
    let copy = |words: &str| json!({ "type": "inboxMenu", "op": "copy", "text": words });
    let item = |label: &str, icon: &str, command: Value| {
        Some(json!({ "label": label, "icon": icon, "command": command }))
    };
    // Named here and not in the item's own `menu`, where a phone from before it would draw a row that
    // does nothing (gx-chat-core `extras/inbox_catch_up/items.rs` `menu_of`).
    let for_agents = (!text(row, "forAgents").is_empty()).then(|| {
        json!({
            "label": "For agents",
            "icon": "robot",
            "tooltip": "Show the links and numbers agents use, such as pull requests and work numbers.",
            "checked": on_screen && agents_shown,
            "command": write("forAgents"),
        })
    });
    // First in the menu; named here for the same reason.
    let open_sender = Some(super::sender::open_of(row))
        .filter(Value::is_object)
        .map(|open| {
            let mut command = write("openSender");
            command["open"] = open;
            command["projectId"] = json!(session.project_id);
            command["sessionId"] = json!(session.session_id);
            command["machineId"] = json!(session.machine.remote_id());
            super::sender::menu_row(row, command)
        });
    // How much a suggestion counts; named here for the same reason.
    let rating = (row["rate"].as_array())
        .filter(|_| !answered)
        .map(|choices| {
            let choices: Vec<Value> = choices
                .iter()
                .map(|choice| {
                    let mut command = command("rate");
                    command["item"] = row["id"].clone();
                    command["priority"] = choice["id"].clone();
                    // This Ghostex's own words, whatever version the computer has.
                    let known = suggestion_ratings::parse(text(choice, "id"));
                    json!({
                        "label": known.map_or(text(choice, "label"), |rating| rating.label),
                        "checked": choice["checked"],
                        "command": command,
                    })
                })
                .collect();
            json!({
                "label": suggestion_ratings::MENU,
                "iconPath": "titlebar/arrows-sort.svg",
                "tooltip": suggestion_ratings::MENU_HINT,
                "children": choices,
            })
        });
    // What its row has no button for: Always allow.
    let mut more_answers: Vec<Value> = (row["answers"].as_array().into_iter().flatten())
        .filter(|answer| !on_screen && !answered && answer["role"] == "more")
        .filter_map(|answer| {
            let label = text(answer, "label");
            let mut entry = item(label, "check", run("answered", label, &answer["command"]))?;
            // A plain check would say that it is on.
            entry["iconPath"] = json!("titlebar/shield-check.svg");
            entry["tooltip"] = answer["description"].clone();
            Some(entry)
        })
        .collect();
    if !more_answers.is_empty() {
        more_answers.push(json!({ "separator": true }));
    }
    let menu = (row["pageRows"].as_array())
        .or_else(|| row["menu"].as_array())
        .filter(|_| !answered);
    let Some(menu) = menu else {
        // Sending, answered elsewhere, or from a Ghostex that lists no menu with its items yet.
        let dismiss = &row["dismiss"];
        let label = text(dismiss, "label");
        let dismiss = (!answered && dismiss.is_object())
            .then(|| item(label, "x", run("notNeeded", label, &dismiss["command"])))
            .flatten();
        let (_, page) = page_menu::row_entries(row);
        let elsewhere = json!({ "label": page_menu::ELSEWHERE, "heading": true });
        return done(
            (open_sender.into_iter())
                .chain(more_answers)
                .chain(dismiss)
                .chain([elsewhere])
                .chain(item("Show in chat", "message-share", chat))
                .chain(page_rows(&page))
                .chain(own_page)
                .chain(for_agents.filter(|_| on_screen))
                .collect(),
        );
    };
    let merges = inbox_review::merges(row);
    let rows = menu.iter().filter_map(|entry| {
        let label = text(entry, "label");
        if entry["heading"] == true {
            return Some(json!({ "label": label, "heading": true }));
        }
        if entry["separator"] == true {
            return Some(entry.clone());
        }
        let action = text(entry, "action");
        // The chat that lists the item sent it itself: its row stands at the top (`open_sender`).
        if open_sender.is_some() && !row["openThread"].is_object() && action == "openChat" {
            return None;
        }
        let in_bar = matches!(action, "approve" | "reply" | "askForChanges")
            || (action == "snooze" && place == MenuPlace::CatchUp)
            || (action == "seen" && !merges);
        if on_screen && in_bar {
            return None;
        }
        match action {
            "approve" if merges => {
                let approve = &row["review"]["approve"]["command"];
                item(label, "check", run("approved", "Approved", approve))
            }
            // From a Ghostex where Review was approved: its other row marks it seen.
            "approve" => None,
            "reply" => item(label, "arrow-back-up", write("reply")),
            "askForChanges" => item(label, "edit", write("askForChanges")),
            "markAnswered" => item(
                label,
                "circle-check",
                run("answered", "Marked answered", &row["markAnswered"]),
            ),
            "snooze" => Some(json!({
                "label": label,
                "icon": "moon",
                "children": snooze_rows(row, |command| run("snoozed", "Snoozed", command)),
            })),
            "seen" if merges => item(label, "x", run("notNeeded", "Discarded", &row["read"])),
            "seen" => item("Seen", "check", run("read", "Seen", &row["read"])),
            // Catch up's bar has it.
            "dismiss" if place == MenuPlace::CatchUp && row["link"].is_null() => None,
            "dismiss" => {
                let dismiss = &row["dismiss"]["command"];
                item(label, "x", run("notNeeded", "Discarded", dismiss))
            }
            "copyCommand" => item(label, "copy", copy(text(row, "command"))),
            "showInChat" | "openChat" => item(label, "message-share", chat.clone()),
            "copyReference" => {
                let link = match text(row, "reference") {
                    "" => text(&row["pageMenu"], "reference"),
                    link => link,
                };
                item(label, "hash", copy(link))
            }
            _ => page_rows(std::slice::from_ref(entry)).pop(),
        }
    });
    // Beside the item's own menu, as on the phone: a client from before it would draw a dead row.
    let remove = (row["removable"] == true).then(|| {
        let mut remove = command("removeAnswer");
        remove["item"] = row["id"].clone();
        json!({ "label": "Remove", "icon": "trash", "command": remove })
    });
    let first = open_sender.clone();
    done(
        (first.into_iter())
            .chain(rating)
            .chain(more_answers)
            .chain(rows)
            .chain(own_page)
            .chain(for_agents)
            .chain(remove)
            .collect(),
    )
}

/// The right-click menu of a done row in Catch up's list. `restore` names the item when it can be
/// open again.
pub(super) fn done_menu(
    session: &SessionKey,
    row: &Value,
    restore: Option<&str>,
    label: &str,
) -> Vec<Value> {
    let restore = restore.map(|key| {
        json!({
            "label": label,
            "icon": "arrow-back-up",
            "command": { "type": "inboxMenu", "op": "restore", "key": key },
        })
    });
    (restore.into_iter())
        .chain(item_menu(
            session,
            row,
            "",
            MenuPlace::Row,
            true,
            false,
            false,
        ))
        .collect()
}

/// The rows of a page's menu among `entries`, each run by [`GhostexGpuiApp::run_inbox_page_action`].
fn page_rows(entries: &[Value], session: &SessionKey, row: &Value) -> Vec<Value> {
    entries
        .iter()
        .filter_map(|entry| {
            if entry["separator"] == true || entry["heading"] == true {
                return Some(entry.clone());
            }
            let action = PageAction::named(text(entry, "action"), &row["pageMenu"])?;
            if !on_this_client(action) {
                return None;
            }
            let mut item = json!({
                "label": action.label(),
                "iconPath": action.icon(),
                "tooltip": action.hint(),
            });
            if let Some(rows) = entry["rows"].as_array() {
                item["children"] = json!(page_rows(rows, session, row));
            } else if action == PageAction::CopyReference {
                let link = text(&row["pageMenu"], "reference");
                item["command"] = json!({ "type": "inboxMenu", "op": "copy", "text": link });
            } else {
                item["command"] = json!({
                    "type": "inboxMenu",
                    "op": "pageMenu",
                    "action": action.name(),
                    "page": row["pageMenu"],
                    "machineId": session.machine.remote_id(),
                    "projectId": session.project_id,
                    "sessionId": session.session_id,
                });
            }
            Some(item)
        })
        .collect()
}

/// Puts Find in page, Export as PDF and Reload under More where the open page's own menu has them
/// (`page_menu::more`).
fn add_page_on_screen_rows(mut rows: Vec<Value>, finds: bool) -> Vec<Value> {
    let entry = |action: PageAction, op: &str| {
        json!({
            "label": action.label(),
            "iconPath": action.icon(),
            "tooltip": action.hint(),
            "command": { "type": "inboxMenu", "op": op },
        })
    };
    let more = (rows.iter_mut()).find(|row| row["label"] == PageAction::More.label());
    if let Some(more) = more.and_then(|more| more["children"].as_array_mut()) {
        let mut find = entry(PageAction::Find, "findInPage");
        find["keyLabel"] = json!(crate::app::hotkeys::gpui_configured_hotkey_label(
            page_menu::FIND_HOTKEY
        ));
        if finds {
            more.insert(0, find);
        }
        let export = (more.iter()).position(|row| row["label"] == PageAction::Export.label());
        let at = export.map_or(more.len(), |at| at + 1);
        more.insert(at, entry(PageAction::ExportPdf, "exportPagePdf"));
        more.push(entry(PageAction::Reload, "reloadPage"));
    }
    rows
}

/// Share link, Send to Claude, Import answers, Find in page, Export as PDF and Reload need the app. A browser's
/// own find bar already finds in the page.
pub(crate) fn on_this_client(action: PageAction) -> bool {
    !cfg!(ghostex_web)
        || !matches!(
            action,
            PageAction::ShareLink
                | PageAction::SendToClaude
                | PageAction::Import
                | PageAction::Find
                | PageAction::ExportPdf
                | PageAction::Reload
        )
}

/// Leaves out a heading with nothing under it, and the only one there is.
fn headed(rows: Vec<Value>) -> Vec<Value> {
    fn heads(row: &Value) -> bool {
        row["heading"] == true
    }
    let filled: Vec<Value> = rows
        .iter()
        .enumerate()
        .filter(|(at, row)| !heads(row) || rows.get(at + 1).is_some_and(|next| !heads(next)))
        .map(|(_, row)| row.clone())
        .collect();
    let several = filled.iter().filter(|row| heads(row)).count() > 1;
    filled
        .into_iter()
        .filter(|row| several || !heads(row))
        .collect()
}

/// Catch up's Snooze: the row's own lengths, which also move the run on.
pub(super) fn snooze_menu(row: &Value, key: &str) -> Vec<Value> {
    snooze_rows(row, |command| {
        run_command("snoozed", key, "Snoozed", command)
    })
}

/// The row's own Snooze lengths, each run through `run`.
fn snooze_rows(row: &Value, run: impl Fn(&Value) -> Value) -> Vec<Value> {
    row["snooze"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|choice| {
            let mut choice = choice.clone();
            if choice["command"].is_object() {
                choice["command"] = run(&choice["command"]);
            }
            choice
        })
        .collect()
}

fn run_command(op: &str, key: &str, words: &str, command: &Value) -> Value {
    json!({
        "type": "inboxMenu",
        "op": op,
        "key": key,
        "words": words,
        "command": command,
    })
}

/// Snooze all's lengths for `section`, under what they apply to; empty with nothing to snooze.
fn snooze_all_choices(list: &InboxList, section: &SnoozeSection) -> Vec<Value> {
    let count = section.count(list);
    if count == 0 {
        return Vec::new();
    }
    let mut command = json!({ "type": "inboxMenu", "op": "snoozeAll" });
    if let SnoozeSection::Project(machine, project_id) = section {
        command["machineId"] = json!(machine.remote_id());
        command["projectId"] = json!(project_id);
    }
    let heading = json!({ "label": inbox_snooze_all::heading(count, "items"), "heading": true });
    let rows = ghostex_gx_protocol::snooze::menu_rows(&command);
    std::iter::once(heading)
        .chain(rows.as_array().cloned().unwrap_or_default())
        .collect()
}

/// Snooze all as a row of a ⋯, as in the chat's Inbox.
fn snooze_all_row(choices: &[Value]) -> Option<Value> {
    (!choices.is_empty())
        .then(|| json!({ "label": inbox_snooze_all::LABEL, "icon": "moon", "children": choices }))
}

/// The ⋯ of Urgent.
pub(super) fn urgent_menu(list: &InboxList) -> Vec<Value> {
    snooze_all_row(&snooze_all_choices(list, &SnoozeSection::Urgent))
        .into_iter()
        .collect()
}

/// What goes for all rows of `projects` at once; `of` says which projects they are.
fn sweep_rows<'a>(
    projects: impl Iterator<Item = &'a InboxProject> + Clone,
    of: Value,
) -> Vec<Value> {
    let row = |label: &str, icon: &str, hint: &str, mut command: Value| {
        if let (Some(command), Some(of)) = (command.as_object_mut(), of.as_object()) {
            command.extend(of.clone());
        }
        json!({ "label": label, "icon": icon, "tooltip": hint, "command": command })
    };
    let read = projects.clone().any(can_read_pings).then(|| {
        let command = json!({ "type": "inboxMenu", "op": "readPings" });
        row("Mark all pings as read", "mail-opened", PINGS_READ, command)
    });
    let sweeps = offered(projects.clone()).into_iter().map(|sweep| {
        let (label, icon) = sweep.menu_row();
        let count = (projects.clone())
            .map(|project| sweep_count(project, sweep))
            .sum();
        let mut command = sweep_command(sweep);
        if sweep == InboxSweep::MergePings {
            command["picks"] = projects.clone().flat_map(merge_picks).collect();
        }
        row(label, icon, &sweep.hint(count), command)
    });
    read.into_iter().chain(sweeps).collect()
}

fn sweep_command(sweep: InboxSweep) -> Value {
    json!({ "type": "inboxMenu", "op": "sweep", "sweep": sweep.name() })
}

/// The ⋯ of Suggestions, which are every project's.
pub(super) fn suggestions_menu<'a>(
    projects: impl Iterator<Item = &'a InboxProject> + Clone,
) -> Vec<Value> {
    (InboxSweep::FOR_SUGGESTIONS.into_iter())
        .map(|sweep| {
            let of = projects.clone();
            (sweep, of.map(|project| sweep_count(project, sweep)).sum())
        })
        .filter(|(_, count): &(_, usize)| *count > 0)
        .map(|(sweep, count)| {
            let (label, icon) = sweep.menu_row();
            let mut command = sweep_command(sweep);
            command["all"] = json!(true);
            json!({ "label": label, "icon": icon, "tooltip": sweep.hint(count), "command": command })
        })
        .collect()
}

/// The ⋯ above the list: what goes for every project shown.
pub(super) fn all_menu(list: &InboxList) -> Vec<Value> {
    let shown: Vec<&InboxProject> = list.shown().collect();
    sweep_rows(shown.iter().copied(), json!({ "all": true }))
}

pub(super) fn project_menu(list: &InboxList, project: &InboxProject) -> Vec<Value> {
    let sweeps = sweep_rows(
        std::iter::once(project),
        json!({
            "machineId": project.machine.remote_id(),
            "projectId": project.project_id,
        }),
    );
    let snooze = snooze_all_row(&snooze_all_choices(list, &section_of(project)));
    let mut rows: Vec<Value> = snooze.into_iter().chain(sweeps).collect();
    let mute = json!({
        "label": "Mute project",
        "icon": "bell-off",
        "command": {
            "type": "inboxMenu",
            "op": "mute",
            "machineId": project.machine.remote_id(),
            "projectId": project.project_id,
        },
    });
    if !rows.is_empty() {
        rows.push(json!({ "separator": true }));
    }
    rows.push(mute);
    rows
}

/// What stands under a project's own heading.
pub(super) fn section_of(project: &InboxProject) -> SnoozeSection {
    SnoozeSection::Project(project.machine.clone(), project.project_id.clone())
}

/// The projects the Inbox can show, ticked when it does; the muted ones say so.
pub(super) fn projects_menu(list: &InboxList) -> Vec<Value> {
    list.projects
        .iter()
        .map(|project| {
            let mut item = json!({
                "label": project.name,
                "checked": !project.left_out && !project.muted,
                "keepOpen": true,
                "disabled": project.muted,
                "command": {
                    "type": "inboxMenu",
                    "op": "project",
                    "machineId": project.machine.remote_id(),
                    "projectId": project.project_id,
                    "leftOut": !project.left_out,
                },
            });
            if project.muted {
                item["suffix"] = json!("Muted");
            } else if let Some(computer) = &project.computer {
                item["suffix"] = json!(computer);
            }
            item
        })
        .collect()
}

impl InboxPage {
    pub(super) fn show_menu(
        &self,
        name: String,
        items: Vec<Value>,
        owner: Bounds<gpui::Pixels>,
        press: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let region = self
            .page_bounds
            .get()
            .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), window.viewport_size()));
        let mut opener = SidebarMenuOpener::below(owner).toggled_by(name, press);
        opener.align = SidebarMenuAlign::Right;
        GhostexGpuiApp::show_native_menu_in_region(
            &Value::Array(items),
            opener,
            region,
            window,
            cx,
        );
    }

    /// The ⋯ at the end of a row: always there without a `group`, else while the pointer is on the
    /// row (`group`) or the keyboard on the button. It opens `items` under it.
    pub(super) fn more_button(
        &self,
        id: gpui::SharedString,
        group: Option<gpui::SharedString>,
        items: MenuItems,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = MenuOwner::default();
        let record = record_menu_owner(&owner);
        gpui_component::ElementExt::on_prepaint(
            icon_button(id.clone(), "titlebar/dots.svg", "More", p)
                .map(|button| self.header_button(button, &id, group, p, cx))
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        let Some(bounds) = owner.get() else { return };
                        let press = press_position(event);
                        this.show_menu(id.to_string(), items(), bounds, press, window, cx);
                    }),
                ),
            record,
        )
        .into_any_element()
    }

    /// `button` as one of a header's (`group`): seen while the pointer is on the header, the keyboard
    /// on the button, or its menu (`id`) open. Its room stays, so nothing moves. Without a `group`,
    /// or on a touch screen, it is always there.
    pub(super) fn header_button(
        &self,
        button: gpui::Stateful<gpui::Div>,
        id: &str,
        group: Option<gpui::SharedString>,
        p: &ModalPalette,
        cx: &gpui::App,
    ) -> gpui::Stateful<gpui::Div> {
        let (raised, ring) = (p.raised, p.focus_border);
        let group = group.filter(|_| {
            crate::app::native_chat::pointer_can_hover()
                && self.open_menu(cx).as_deref() != Some(id)
        });
        button
            .when_some(group, |button, group| {
                button
                    .invisible()
                    .group_hover(group, |button| button.visible())
            })
            .focus_visible(move |button| {
                button
                    .visible()
                    .bg(hsla(raised))
                    .shadow(ui_focus_ring_inset(ring))
            })
    }

    /// Snooze all on a heading, folded or not: a clock that opens the lengths. `None` with nothing to
    /// snooze (CDXC:Coordinators 2026-12-27 in gx-chat-core extras/inbox_snooze_all.rs).
    pub(super) fn snooze_all_button(
        &self,
        id: gpui::SharedString,
        section: &SnoozeSection,
        group: gpui::SharedString,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let items = snooze_all_choices(&self.list(cx), section);
        if items.is_empty() {
            return None;
        }
        let owner = MenuOwner::default();
        let record = record_menu_owner(&owner);
        let button = icon_button(id.clone(), "titlebar/clock.svg", inbox_snooze_all::LABEL, p)
            .map(|button| self.header_button(button, &id, Some(group), p, cx))
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let Some(bounds) = owner.get() else { return };
                    let press = press_position(event);
                    this.show_menu(id.to_string(), items.clone(), bounds, press, window, cx);
                }),
            );
        Some(gpui_component::ElementExt::on_prepaint(button, record).into_any_element())
    }

    /// A small button that opens `items` under it.
    pub(super) fn menu_button(
        &self,
        id: gpui::SharedString,
        label: &'static str,
        items: MenuItems,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = MenuOwner::default();
        let record = record_menu_owner(&owner);
        gpui_component::ElementExt::on_prepaint(
            small_button(id.clone(), None, label, true, p).on_click(cx.listener(
                move |this, event: &gpui::ClickEvent, window, cx| {
                    let Some(bounds) = owner.get() else { return };
                    this.show_menu(
                        id.to_string(),
                        items(),
                        bounds,
                        press_position(event),
                        window,
                        cx,
                    );
                },
            )),
            record,
        )
        .into_any_element()
    }
}

impl GhostexGpuiApp {
    /// A row of one of the page's menus was picked.
    pub(crate) fn run_inbox_menu_command(&mut self, command: &Value, cx: &mut Context<Self>) {
        let machine = machine_of(command);
        let project_id = text(command, "projectId").to_string();
        match text(command, "op") {
            "openSender" => {
                let session = SessionKey {
                    machine,
                    project_id,
                    session_id: text(command, "sessionId").to_string(),
                };
                let key = Some(text(command, "key").to_string());
                self.open_inbox_sender(session, command["open"].clone(), key, false, cx);
            }
            "answer" => {
                let session = SessionKey {
                    machine,
                    project_id,
                    session_id: text(command, "sessionId").to_string(),
                };
                // An answer that goes on in its chat opens it, so there is no Undo to wait out.
                let opens_chat = command["opensChat"] == true;
                if opens_chat {
                    self.open_inbox_chat(&session, None, cx);
                }
                self.gx_store_answer_inbox_item(
                    InboxItemRef {
                        session,
                        item: text(command, "item").to_string(),
                    },
                    text(command, "offer"),
                    command["command"].clone(),
                    (!opens_chat).then(|| text(command, "words").to_string()),
                    cx,
                );
            }
            op @ ("answered" | "approved" | "read" | "snoozed" | "notNeeded") => {
                let mark = match op {
                    "answered" => InboxMark::Answered,
                    "approved" => InboxMark::Approved,
                    "read" => InboxMark::Read,
                    "snoozed" => InboxMark::Snoozed,
                    _ => InboxMark::NotNeeded,
                };
                self.inbox_run_answer(
                    &InboxStepId(text(command, "key").to_string()),
                    mark,
                    text(command, "words"),
                    command["command"].clone(),
                    cx,
                );
            }
            "skip" => self.inbox_run_later(&InboxStepId(text(command, "key").to_string()), cx),
            op @ ("reply" | "askForChanges") => {
                let write = if op == "reply" {
                    InboxWrite::Reply
                } else {
                    InboxWrite::Change
                };
                self.write_in_inbox_run(text(command, "key"), write, cx);
            }
            "removeAnswer" => {
                let session = SessionKey {
                    machine,
                    project_id,
                    session_id: text(command, "sessionId").to_string(),
                };
                let row = json!({ "id": command["item"] });
                self.gx_store_remove_inbox_answer(session, &row, cx);
            }
            "rate" => {
                let session = SessionKey {
                    machine,
                    project_id,
                    session_id: text(command, "sessionId").to_string(),
                };
                let item = InboxItemRef {
                    session,
                    item: text(command, "item").to_string(),
                };
                self.gx_store_rate_suggestion(item, text(command, "priority"), cx);
            }
            "forAgents" => self.toggle_inbox_run_for_agents(text(command, "key"), cx),
            #[cfg(not(ghostex_web))]
            "reloadPage" => {
                let inbox = self.islands_inbox().or(self.inbox_takeover.as_ref());
                if let Some(inbox) = inbox.cloned() {
                    inbox.update(cx, |inbox, cx| inbox.reload_live_page(cx));
                }
            }
            #[cfg(not(ghostex_web))]
            "findInPage" => {
                let inbox = self.islands_inbox().or(self.inbox_takeover.as_ref());
                if let Some(inbox) = inbox.cloned() {
                    inbox.update(cx, |inbox, cx| {
                        inbox.find_in_live_page(cx);
                    });
                }
            }
            #[cfg(not(ghostex_web))]
            "exportPagePdf" => {
                let inbox = self.islands_inbox().or(self.inbox_takeover.as_ref());
                let surface = inbox.and_then(|inbox| inbox.read(cx).live_page_on_screen());
                self.export_page_as_pdf(surface, cx);
            }
            "restore" => self.inbox_run_restore(text(command, "key"), cx),
            "pageMenu" => self.run_inbox_page_action(machine, command, cx),
            "copy" => {
                let words = text(command, "text").to_string();
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(words));
            }
            op @ ("chat" | "page") => {
                let session = SessionKey {
                    machine,
                    project_id,
                    session_id: text(command, "sessionId").to_string(),
                };
                if op == "chat" {
                    let ask = command["ask"].as_str().map(str::to_string);
                    self.open_inbox_chat(&session, ask, cx);
                } else {
                    self.open_inbox_page(&session, text(command, "url"), cx);
                }
            }
            op @ ("sweep" | "readPings") => {
                let project = (command["all"] != true).then_some((machine, project_id));
                if op == "readPings" {
                    self.gx_store_read_inbox_pings(project, cx);
                } else if let Some(sweep) = InboxSweep::named(text(command, "sweep")) {
                    let picks = command["picks"].as_array().map_or(&[][..], Vec::as_slice);
                    self.gx_store_sweep_inbox(sweep, project, picks, cx);
                }
            }
            "snoozeAll" => {
                let section = if project_id.is_empty() {
                    SnoozeSection::Urgent
                } else {
                    SnoozeSection::Project(machine, project_id)
                };
                self.gx_store_snooze_inbox(section, command, cx);
            }
            "mute" => {
                let project_id = project_id.to_string();
                let project = ghostex_gx_core::ProjectKey {
                    machine,
                    project_id,
                };
                self.gx_store_mute_project(project, true, cx)
            }
            "project" => self.gx_store_choose_inbox_project(
                machine,
                json!({ "op": "projects", "leftOut": { project_id: command["leftOut"] } }),
                cx,
            ),
            _ => {}
        }
    }

    /// The Projects menu stays open while its rows are ticked: its ticks follow the list.
    pub(crate) fn refresh_open_inbox_projects_menu(&mut self) {
        let list = self.gx_store.inbox.list();
        let Some(menu) = self
            .native_sidebar
            .menu
            .as_mut()
            .filter(|menu| menu.trigger.as_deref() == Some(PROJECTS_MENU))
        else {
            return;
        };
        if let Some(panel) = menu.panels.first_mut() {
            panel.items = projects_menu(&list);
        }
    }
}
