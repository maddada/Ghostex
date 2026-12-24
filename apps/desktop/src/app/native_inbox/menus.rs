//! The page's menus, drawn by the sidebar's menu builder: a question's Choices, a project's Mute,
//! and which projects the Inbox shows. Their rows come back as `inboxMenu` commands
//! (native_sidebar/actions.rs).

use ghostex_gx_core::{InboxList, InboxMark, InboxProject, InboxStepId, MachineId, SessionKey};
use gpui::{
    AnyElement, Bounds, Context, IntoElement as _, StatefulInteractiveElement as _, Window, point,
    px,
};
use serde_json::{Value, json};

use super::page::InboxPage;
use super::parts::small_button;
use super::rows::text;
use crate::GhostexGpuiApp;
use crate::app::gx_store::InboxItemRef;
use crate::app::native_sidebar::menus::{
    MenuOwner, SidebarMenuOpener, press_position, record_menu_owner,
};
use crate::app::window::native_modal_kit::ModalPalette;

pub(super) const PROJECTS_MENU: &str = "inbox-projects";

fn machine_of(command: &Value) -> MachineId {
    match command["machineId"].as_str() {
        Some(id) => MachineId::Remote(id.to_string()),
        None => MachineId::Local,
    }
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
                "command": {
                    "type": "inboxMenu",
                    "op": "answer",
                    "machineId": session.machine.remote_id(),
                    "projectId": session.project_id,
                    "sessionId": session.session_id,
                    "item": row["id"],
                    "offer": row["offer"],
                    "command": answer["command"],
                    "words": format!("{label}: {}", text(row, "title")),
                },
            });
            if answer["recommended"] == true {
                item["tag"] = json!("Recommended");
            }
            item
        })
        .collect()
}

/// What a row's ⋯ and right-click have besides its buttons. `key` names the item in Catch up while
/// it is the one on screen; `gone` when it was answered somewhere else.
pub(super) fn item_menu(
    session: &SessionKey,
    row: &Value,
    key: Option<&str>,
    gone: bool,
) -> Vec<Value> {
    let command = |op: &str| {
        json!({
            "type": "inboxMenu",
            "op": op,
            "machineId": session.machine.remote_id(),
            "projectId": session.project_id,
            "sessionId": session.session_id,
        })
    };
    let mut chat = command("chat");
    if row["finished"] != true && !gone {
        chat["ask"] = row["id"].clone();
    }
    let mut items = vec![json!({ "label": "Open chat", "icon": "message", "command": chat })];
    if row["page"].is_object() {
        let mut page = command("page");
        page["url"] = row["page"]["url"].clone();
        items.push(json!({
            "label": "Open page on its own",
            "icon": "external-link",
            "command": page,
        }));
    }
    if let Some(key) = key.filter(|_| row["dismiss"].is_object() && !gone) {
        items.push(json!({
            "label": row["dismiss"]["label"],
            "icon": "x",
            "detail": "Takes it out of your Inbox",
            "command": run_command(
                "notNeeded",
                key,
                text(&row["dismiss"], "label"),
                &row["dismiss"]["command"],
            ),
        }));
    }
    items
}

/// Catch up's Snooze: the row's own lengths, which also move the run on.
pub(super) fn snooze_menu(row: &Value, key: &str) -> Vec<Value> {
    row["snooze"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|choice| {
            let mut choice = choice.clone();
            if choice["command"].is_object() {
                choice["command"] = run_command("snoozed", key, "Snoozed", &choice["command"]);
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

pub(super) fn project_menu(project: &InboxProject) -> Vec<Value> {
    vec![json!({
        "label": "Mute project",
        "icon": "volume-off",
        "detail": "Not shown or counted",
        "command": {
            "type": "inboxMenu",
            "op": "mute",
            "machineId": project.machine.remote_id(),
            "projectId": project.project_id,
        },
    })]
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
        opener.align_right = true;
        GhostexGpuiApp::show_native_menu_in_region(
            &Value::Array(items),
            opener,
            region,
            window,
            cx,
        );
    }

    /// A small button that opens `items` under it.
    pub(super) fn menu_button(
        &self,
        id: gpui::SharedString,
        label: &'static str,
        items: Vec<Value>,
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
                        items.clone(),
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
            "answer" => {
                let session = SessionKey {
                    machine,
                    project_id,
                    session_id: text(command, "sessionId").to_string(),
                };
                self.gx_store_answer_inbox_item(
                    InboxItemRef {
                        session,
                        item: text(command, "item").to_string(),
                    },
                    text(command, "offer"),
                    command["command"].clone(),
                    Some(text(command, "words").to_string()),
                    cx,
                );
            }
            op @ ("snoozed" | "notNeeded") => {
                let mark = if op == "snoozed" {
                    InboxMark::Snoozed
                } else {
                    InboxMark::NotNeeded
                };
                self.inbox_run_answer(
                    &InboxStepId::One(text(command, "key").to_string()),
                    mark,
                    text(command, "words"),
                    command["command"].clone(),
                    cx,
                );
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
            "mute" => self.gx_store_choose_inbox_project(
                machine,
                json!({ "op": "mute", "projectId": project_id, "muted": true }),
                cx,
            ),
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
