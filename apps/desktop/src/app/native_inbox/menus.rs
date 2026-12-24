//! The page's menus, drawn by the sidebar's menu builder: a question's Choices, a project's Mute,
//! and which projects the Inbox shows. Their rows come back as `inboxMenu` commands
//! (native_sidebar/actions.rs).

use ghostex_gx_core::{InboxList, InboxProject, MachineId, SessionKey};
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
                "twoLineRow": true,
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
                    "opensChat": answer["opensChat"] == true,
                },
            });
            if answer["recommended"] == true {
                item["tag"] = json!("Recommended");
            }
            item
        })
        .collect()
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
