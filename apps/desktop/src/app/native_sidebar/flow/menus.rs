//! The right-click menus of the list: a lane's own, and what a chat's gains in Ghostex Flow. The
//! sidebar's menu builder draws them (menus.rs).

use std::sync::Arc;

use ghostex_gx_core::flow_lanes::{FlowEdit, FlowRow, made_lane_id};
use ghostex_gx_core::{OTHER_SPACE_ID, SessionKey, SessionRow};
use gpui::Window;
use serde_json::{Value, json};

use super::agent_row::{NEW_CHAT, OPEN_CHAT};
use super::lane_row::LANE_NAME;
use super::state::{lane_row_id, ungrouped_row_id};
use crate::GhostexGpuiApp;

/// What a picked row says it is for (native_sidebar/actions.rs).
pub(super) const TYPE: &str = "flowMenu";

fn line() -> Value {
    json!({ "separator": true })
}

pub(super) fn row(label: &str, icon: &str, command: Value) -> Value {
    json!({ "label": label, "icon": icon, "command": command })
}

pub(super) fn page(label: &str, icon: &str, rows: Vec<Value>) -> Value {
    json!({ "label": label, "icon": icon, "presentation": "page", "children": rows })
}

impl GhostexGpuiApp {
    pub(super) fn flow_lane_menu(
        &mut self,
        lane_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Value> {
        let list = self.gx_store_flow_list()?;
        let lane = list.lane(lane_id)?;
        let own = |label: &str, icon: &str, does: &str| {
            row(
                label,
                icon,
                json!({ "type": TYPE, "do": does, "lane": lane_id }),
            )
        };
        let mut items = vec![
            own("New chat here", "message-plus", "newChat"),
            own("Rename", "pencil", "rename"),
        ];
        items.extend(self.flow_space_page(lane_id));
        if lane.projects.len() > 1 {
            items.push(own("Split back into projects", "unlink", "split"));
        }
        // The lane's row is its coordinator, so what a chat can do is here for that one.
        let coordinator = lane.coordinator.as_ref().and_then(|chat| chat.row.as_ref());
        let coordinator = coordinator
            .map(|row| self.gx_store_session_menu_rows(&row.sidebar_session_id, None, cx))
            .filter(|rows| !rows.is_empty());
        if let Some(rows) = coordinator {
            items.extend([line(), page("Coordinator", "coordinator-crown", rows)]);
        }
        items.push(line());
        if lane.hidden {
            items.push(own("Unhide", "eye", "unhide"));
        } else if self.gx_store_flow_lane_hidden_in_classic(lane) {
            let mut hidden = row("Hidden in Classic", "eye-off", Value::Null);
            hidden["disabled"] = json!(true);
            items.push(hidden);
        } else {
            items.push(own("Hide", "eye-off", "hide"));
        }
        if lane.made {
            let mut delete = own("Delete lane", "trash", "delete");
            delete["danger"] = json!(true);
            items.push(delete);
        }
        Some(json!(items))
    }

    fn flow_space_page(&self, lane: &str) -> Option<Value> {
        let spaces = self.gx_store_flow_spaces();
        if spaces.is_empty() {
            return None;
        }
        let now = self.gx_store_flow_space_of(lane).unwrap_or_default();
        let to = |label: &str, icon: &str, id: &str, here: bool| {
            let command = json!({ "type": TYPE, "do": "space", "lane": lane, "space": id });
            let mut row = row(label, icon, command);
            row["checked"] = json!(here);
            row
        };
        let mut rows: Vec<Value> = spaces
            .iter()
            .map(|tile| {
                let space = &tile.space;
                let here = !now.id.is_empty()
                    && (space.id == now.id
                        || space.name.trim().eq_ignore_ascii_case(now.name.trim()));
                to(&space.name, &tile.icon, &space.id, here)
            })
            .collect();
        rows.push(line());
        rows.push(to("Other", "inbox", OTHER_SPACE_ID, now.id.is_empty()));
        Some(page("Move to Space", "stack", rows))
    }

    /// The rows under a chat in this list, for Sleep Below and Close Below: the rest of its lane, or
    /// of the heading it is under. `None` while the sidebar lists something else.
    pub(crate) fn flow_rows_below(&self, sidebar_session_id: &str) -> Option<Vec<Arc<SessionRow>>> {
        let view = self.native_sidebar.flow.view.as_ref();
        let view = view.filter(|_| self.flow_lanes_listed())?;
        let mut rows = view.rows.iter();
        let is_it = |row: &FlowRow| matches!(row, FlowRow::Chat(chat) if chat.chat.row.sidebar_session_id == sidebar_session_id);
        let _ = rows.find(|row| is_it(row));
        let below = rows.map_while(|row| match row {
            FlowRow::Chat(chat) => Some(Some(chat.chat.row.clone())),
            FlowRow::Older(_) => Some(None),
            _ => None,
        });
        Some(below.flatten().collect())
    }

    /// A chat's own menu with Move to lane in it, in Ghostex Flow.
    pub(crate) fn with_flow_chat_rows(
        &self,
        sidebar_session_id: &str,
        mut rows: Vec<Value>,
    ) -> Vec<Value> {
        let list = self.gx_store_flow_list().filter(|_| !rows.is_empty());
        let Some(list) = list else {
            return rows;
        };
        let key = SessionKey::parse_sidebar_session_id(sidebar_session_id);
        let place = key.and_then(|key| self.gx_store_flow_place(&key));
        let Some(place) = place.filter(|place| !list.is_flow_chat(&place.chat)) else {
            return rows;
        };
        let to = |label: &str, icon: &str, does: &str, lane: Option<&str>| {
            row(
                label,
                icon,
                json!({ "type": TYPE, "do": does, "chat": place.chat, "lane": lane }),
            )
        };
        let scope = self.gx_store_flow_scope();
        let mut lanes: Vec<Value> = list
            .lanes()
            .filter(|lane| place.lane.as_ref() != Some(&lane.id) && scope.has(&list, &lane.id))
            .map(|lane| to(&lane.name, "layout-columns", "move", Some(&lane.id)))
            .collect();
        if !lanes.is_empty() {
            lanes.push(line());
        }
        lanes.push(to("New lane", "plus", "moveToNew", None));
        if place.lane.is_some() {
            lanes.push(to("Ungrouped", "messages", "move", None));
        }
        let page = page("Move to lane", "switch-horizontal", lanes);
        // Beside Classic's own Move to rows, wherever the user keeps them.
        let beside = rows.iter().rposition(|row| {
            let label = row["label"].as_str().unwrap_or_default();
            label.starts_with("Move to ")
        });
        match beside {
            Some(at) => rows.insert(at + 1, page),
            None => {
                let park = rows
                    .iter()
                    .position(|row| row["label"] == "Park" || row["label"] == "Unpark");
                rows.insert(park.map_or(rows.len(), |at| at + 1), page);
            }
        }
        rows
    }

    /// A web page's menu, in the words of an island's (islands/menu.rs).
    pub(super) fn flow_page_menu(&self, page_id: &str) -> Value {
        let own = |label: &str, icon: &str, does: &str, lane: Option<&str>| {
            row(
                label,
                icon,
                json!({ "type": TYPE, "do": does, "page": page_id, "lane": lane }),
            )
        };
        let list = self.gx_store_flow_list();
        let scope = self.gx_store_flow_scope();
        let lanes = list.iter().flat_map(|list| {
            let lanes = list.lanes().filter(|lane| scope.has(list, &lane.id));
            lanes.map(|lane| own(&lane.name, "layout-columns", "move", Some(&lane.id)))
        });
        let mut lanes: Vec<Value> = lanes.collect();
        if !lanes.is_empty() {
            lanes.push(line());
        }
        lanes.push(own("New lane", "plus", "moveToNew", None));
        json!([
            page("Move to lane", "switch-horizontal", lanes),
            line(),
            own("Close", "x", "close", None),
        ])
    }

    /// The sidebar's menu over the lanes. What Sort & Filter does is for Classic's list, except Show
    /// Hidden, and there are no computers to pick here, so the rows left all change what is shown.
    pub(crate) fn flow_more_menu(&self, rows: &mut Vec<Value>) {
        let does = |row: &Value, action: &str| row["command"]["action"] == action;
        let is_classics = |row: &Value| {
            let sort = row["children"].as_array().into_iter().flatten();
            let mut sort = sort.map(|row| &row["command"]["action"]);
            sort.any(|action| action == ghostex_gx_core::SWITCH_SIDEBAR_VIEW_ACTION)
                || does(row, ghostex_gx_core::UNIFIED_TOGGLE_GROUPS_ACTION)
                || does(row, "toggleProjects")
                || does(row, "editMachine")
        };
        let at = rows.iter().position(is_classics).unwrap_or(0);
        rows.retain(|row| !is_classics(row));
        let mut hidden = row(
            "Show Hidden",
            "eye",
            json!({ "type": "sidebarAction", "action": "showHidden" }),
        );
        hidden["checked"] = json!(self.gx_store.sidebar_list.last_inputs.ui.show_hidden);
        let mut own = vec![hidden];
        let (lanes, open) = self.gx_store_flow_fold_all();
        if !lanes.is_empty() && self.flow_lanes_listed() {
            let (label, icon) = match open {
                true => ("Expand Previous", ghostex_gx_core::EXPAND_ALL_ICON),
                false => ("Collapse All", ghostex_gx_core::COLLAPSE_ALL_ICON),
            };
            own.push(row(label, icon, json!({ "type": TYPE, "do": "foldAll" })));
        }
        let at = at.min(rows.len());
        if rows.get(at).is_some_and(|row| row["separator"] != true) {
            own.push(line());
        }
        rows.splice(at..at, own);
    }

    /// A row of one of these menus was picked.
    pub(in crate::app::native_sidebar) fn run_flow_menu_command(
        &mut self,
        command: &Value,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match command["do"].as_str() {
            Some("foldAll") => return self.gx_store_fold_all_flow_lanes(cx),
            Some(NEW_CHAT) => return self.gx_store_open_flow_agent_chat(true, cx),
            Some(OPEN_CHAT) => {
                let session = command["session"].as_str().unwrap_or_default();
                return self.open_flow_chat(session, cx);
            }
            Some("holds") => {
                let space = command["space"].as_str().unwrap_or_default();
                return self.open_flow_space_panel(space, cx);
            }
            _ => {}
        }
        let lane = command["lane"].as_str();
        if let Some(chat) = command["chat"].as_str() {
            match command["do"] == "moveToNew" {
                true => self.open_flow_new_lane(vec![chat.to_string()], window, cx),
                false => self.move_flow_chat(chat, lane, cx),
            }
            return;
        }
        if let Some(page) = command["page"].as_str() {
            match (command["do"].as_str(), lane) {
                (Some("move"), Some(lane)) => self.move_flow_page(page, lane, cx),
                (Some("moveToNew"), _) => self.open_flow_new_lane_with_page(page, window, cx),
                (Some("close"), _) => self.islands_close_lone_page(page, cx),
                _ => {}
            }
            return;
        }
        let Some(lane) = lane else {
            return;
        };
        let edit = match command["do"].as_str() {
            Some("newChat") => return self.new_flow_chat(lane, cx),
            Some("rename") => {
                return self.begin_native_sidebar_rename(LANE_NAME, lane, window, cx);
            }
            Some("space") => {
                let space = command["space"].as_str().unwrap_or_default();
                return self.move_flow_lane_to_space(lane, space, cx);
            }
            Some("hide") => FlowEdit::Hide {
                lane: lane.to_string(),
            },
            Some("unhide") => FlowEdit::Unhide {
                lane: lane.to_string(),
            },
            Some("split") => FlowEdit::Split {
                lane: lane.to_string(),
            },
            Some("delete") => FlowEdit::Delete {
                lane: lane.to_string(),
            },
            _ => return,
        };
        self.gx_store_edit_flow_lanes_with_undo(vec![edit], Some(lane_row_id(lane)), cx);
    }

    /// Puts a chat in `lane`, or out in Ungrouped.
    pub(super) fn move_flow_chat(
        &mut self,
        chat: &str,
        lane: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(list) = self.gx_store_flow_list() else {
            return;
        };
        let beside = lane.map_or_else(ungrouped_row_id, lane_row_id);
        let edit = list.put_chats(&[chat.to_string()], lane);
        self.islands_stay_while(cx, |app, cx| {
            app.gx_store_edit_flow_lanes_with_undo(vec![edit], Some(beside), cx);
        });
    }

    /// Puts a web page in `lane`, which another computer may have merged into another one meanwhile.
    pub(super) fn move_flow_page(&mut self, id: &str, lane: &str, cx: &mut gpui::Context<Self>) {
        if let Some(lane) = self.gx_store_flow_lane_now(lane) {
            self.islands_move_lone_page(id, &lane, cx);
        }
    }

    /// A lane's name was typed; `None` keeps the one it has. An empty one gives the lane its
    /// project's name again.
    pub(crate) fn finish_flow_lane_name(
        &mut self,
        lane: &str,
        name: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.islands_hand_over_keyboard();
        let list = self.gx_store_flow_list();
        let known = list.as_ref().and_then(|list| list.lane(lane));
        let Some((known, name)) = known.zip(name) else {
            return;
        };
        if name == known.name || (name.is_empty() && !known.named) {
            return;
        }
        let edit = FlowEdit::Rename {
            lane: lane.to_string(),
            name: (!name.is_empty()).then_some(name),
        };
        self.gx_store_edit_flow_lanes_with_undo(vec![edit], Some(lane_row_id(lane)), cx);
    }

    /// A lane made from nothing, first in the picked Space. Returns the edit and the lane's id.
    pub(crate) fn flow_new_lane_edit(&self, name: &str) -> (String, FlowEdit) {
        let lane = made_lane_id(&uuid::Uuid::new_v4().simple().to_string());
        let edit = FlowEdit::New {
            lane: Some(lane.clone()),
            name: Some(name.to_string()),
            space: self.gx_store_flow_scope().space.clone(),
        };
        (lane, edit)
    }
}
