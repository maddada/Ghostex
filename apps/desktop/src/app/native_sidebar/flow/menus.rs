//! The right-click menus of the list: a lane's own, and what a chat's gains in Ghostex Flow. The
//! sidebar's menu builder draws them (menus.rs).

use ghostex_gx_core::confirm_in_place::CONFIRMED_IN_PLACE;
use ghostex_gx_core::flow_lanes::{FlowEdit, flow_lane_of_group, made_lane_id};
use ghostex_gx_core::{
    BulkAction, OTHER_SPACE_ID, SHOW_ONLY_COMPUTERS_LABEL, SessionKey, inactive_sessions_message,
};
use ghostex_i18n::tr_args;
use gpui::Window;
use serde_json::{Value, json};

use super::agent_row::{NEW_CHAT, OPEN_CHAT};
use super::lane_header::LANE_NAME;
use super::state::{lane_row_id, ungrouped_row_id};
use crate::GhostexGpuiApp;

/// What a picked row says it is for (native_sidebar/actions.rs).
pub(super) const TYPE: &str = "flowMenu";
const NEW_LANE: &str = "newLane";

fn line() -> Value {
    json!({ "separator": true })
}

pub(super) fn row(label: &str, icon: &str, command: Value) -> Value {
    json!({ "label": label, "icon": icon, "command": command })
}

pub(super) fn page(label: &str, icon: &str, rows: Vec<Value>) -> Value {
    json!({ "label": label, "icon": icon, "presentation": "page", "children": rows })
}

/// New lane, while the top row has no room for its button (navigation.rs).
pub(in crate::app::native_sidebar) fn new_lane_menu_row() -> Value {
    row("New lane", "plus", json!({ "type": TYPE, "do": NEW_LANE }))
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
        let mut new_chat = own("New chat here", "message-plus", "newChat");
        new_chat["disabled"] = json!(!lane.can_start_chat());
        let mut items = vec![new_chat, own("Rename", "pencil", "rename")];
        if let Some(into) = lane.joins.as_deref().and_then(|into| list.lane(into)) {
            let join = tr_args("Join {lane}", &[("lane", &into.name)]);
            items.push(own(&join, "git-merge", "join"));
        }
        // A lane that is one chat goes where that chat can go.
        let chat = lane.coordinator.as_ref().filter(|_| lane.own);
        if let Some(chat) = chat {
            items.extend(self.flow_chat_moves(&chat.id));
        }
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
            let leads = lane.coordinator.as_ref().and_then(|chat| chat.row.as_ref());
            let page = match lane.own && !leads.is_some_and(|row| row.is_coordinator) {
                true => page("Chat", "message", rows),
                false => page("Coordinator", "coordinator-crown", rows),
            };
            items.extend([line(), page]);
        }
        // A project's own two rows, for the chats of the lane instead of the project's.
        let inactive = |label: &str, icon: &str, does: &str, action: BulkAction| {
            let mut row = own(label, icon, does);
            row["disabled"] = json!(self.flow_lane_inactive(lane_id, action).is_none());
            row
        };
        let mut close = inactive("Close Inactive", "x", "closeInactive", BulkAction::Close);
        close["danger"] = json!(true);
        close["confirm"] = json!(true);
        items.extend([
            line(),
            inactive("Sleep Inactive", "moon", "sleepInactive", BulkAction::Sleep),
            close,
            line(),
        ]);
        if lane.hidden {
            items.push(own("Unhide", "eye", "unhide"));
        } else if self.gx_store_flow_lane_hidden_in_classic(lane) {
            let mut hidden = row("Hidden in Classic", "eye-off", Value::Null);
            hidden["disabled"] = json!(true);
            items.push(hidden);
        } else {
            items.push(own("Hide", "eye-off", "hide"));
        }
        if lane.made && !lane.own {
            let mut delete = own("Delete lane", "trash", "delete");
            delete["danger"] = json!(true);
            items.push(delete);
        }
        Some(json!(items))
    }

    /// What puts the lane's chats that nobody is waiting on to sleep, or closes them.
    fn flow_lane_inactive(&self, lane: &str, action: BulkAction) -> Option<Value> {
        let list = self.gx_store_flow_list()?;
        let chats = list.chats().into_iter();
        let keys = chats
            .filter(|(place, _)| place.is_some_and(|place| place.id == lane))
            .filter_map(|(_, chat)| chat.row.as_ref()?.key.clone());
        inactive_sessions_message(&self.gx_store.core, keys, action)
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

    /// The rows that take a chat to another lane: back to its own one, when it was put where it is,
    /// and all the others. None for the chats that are always at Home.
    fn flow_chat_moves(&self, chat: &str) -> Vec<Value> {
        let Some(list) = self.gx_store_flow_list() else {
            return Vec::new();
        };
        let at_home = list.is_flow_chat(chat) || list.ghostex_ai.iter().any(|it| it.id == chat);
        let chats = list.chats();
        let found = chats.iter().find(|(_, known)| known.id == chat);
        let Some((now, found)) = found.filter(|_| !at_home) else {
            return Vec::new();
        };
        let to = |label: &str, icon: &str, does: &str, lane: Option<&str>| {
            row(
                label,
                icon,
                json!({ "type": TYPE, "do": does, "chat": chat, "lane": lane }),
            )
        };
        let now = now.map(|now| now.id.as_str());
        let mut rows = Vec::new();
        let home = list
            .lane(&found.home)
            .filter(|home| now != Some(home.id.as_str()));
        if let Some(home) = home {
            let back = tr_args("Back to {lane}", &[("lane", &home.name)]);
            rows.push(to(&back, "arrow-back-up", "move", Some(&home.id)));
        }
        let scope = self.gx_store_flow_scope();
        let others = list
            .lanes()
            .filter(|lane| now != Some(lane.id.as_str()) && scope.has(&list, &lane.id));
        let mut lanes: Vec<Value> = others
            .map(|lane| to(&lane.name, "layout-columns", "move", Some(&lane.id)))
            .collect();
        if !lanes.is_empty() {
            lanes.push(line());
        }
        if !list.lanes().any(|lane| lane.is_own_of(chat)) {
            lanes.push(to("Its own lane", "layout-board-split", "ownLane", None));
        }
        lanes.push(to("New lane", "plus", "moveToNew", None));
        if now.is_some() {
            lanes.push(to("No project", "messages", "move", None));
        }
        rows.push(page("Move to lane", "switch-horizontal", lanes));
        rows
    }

    /// A chat's own menu with Move to lane in it, in Ghostex Flow.
    pub(crate) fn with_flow_chat_rows(
        &self,
        sidebar_session_id: &str,
        mut rows: Vec<Value>,
    ) -> Vec<Value> {
        if rows.is_empty() {
            return rows;
        }
        let key = SessionKey::parse_sidebar_session_id(sidebar_session_id);
        let place = key.and_then(|key| self.gx_store_flow_place(&key));
        let moves = place.map(|place| self.flow_chat_moves(&place.chat));
        let moves = moves.unwrap_or_default();
        // Beside Classic's own Move to rows, wherever the user keeps them.
        let beside = rows.iter().rposition(|row| {
            let label = row["label"].as_str().unwrap_or_default();
            label.starts_with("Move to ")
        });
        let is_park = |row: &Value| row["label"] == "Park" || row["label"] == "Unpark";
        let after = beside.or_else(|| rows.iter().position(is_park));
        let at = after.map_or(rows.len(), |at| at + 1);
        rows.splice(at..at, moves);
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

    /// Adds to the sidebar's menu what only the app knows of the lanes: the computers to pick from,
    /// which Classic has tabs for, and whether they are folded.
    pub(crate) fn flow_more_menu(&self, rows: &mut Vec<Value>) {
        let is_sort = |row: &Value| row["label"] == "Sort & Filter";
        let Some(at) = rows.iter().position(is_sort) else {
            return;
        };
        if let Some(sort) = rows[at]["children"].as_array_mut() {
            sort.extend(self.flow_computers_menu());
        }
        let (lanes, open) = self.gx_store_flow_fold_all();
        if !lanes.is_empty() && self.flow_lanes_listed() {
            let (label, icon) = match open {
                true => ("Expand Previous", ghostex_gx_core::EXPAND_ALL_ICON),
                false => ("Collapse All", ghostex_gx_core::COLLAPSE_ALL_ICON),
            };
            let fold = row(label, icon, json!({ "type": TYPE, "do": "foldAll" }));
            rows.insert(at + 1, fold);
        }
    }

    /// Show only computers, while there is more than one.
    fn flow_computers_menu(&self) -> Option<Value> {
        let computers = self.gx_store_flow_computers();
        let picks = computers.iter().any(|(.., picked)| *picked);
        let of_computer = computers.into_iter().map(|(id, name, picked)| {
            let command = json!({ "type": TYPE, "do": "computer", "computer": id });
            let mut row = row(&name, "device-desktop", command);
            row["checked"] = json!(picked);
            row["keepOpen"] = json!(true);
            row
        });
        let children: Vec<Value> = of_computer.collect();
        (!children.is_empty()).then(|| {
            json!({
                "label": SHOW_ONLY_COMPUTERS_LABEL,
                "icon": "device-desktop",
                "presentation": "beside",
                "checked": picks,
                "children": children,
            })
        })
    }

    /// `command` was picked in the + menu of a lane's header, which is the one of its main project
    /// (lane_header.rs): what it starts goes in that lane, also when the project is in another.
    pub(in crate::app::native_sidebar) fn note_flow_start(&mut self, command: &Value) {
        let menu = self.native_sidebar.menu.as_ref();
        let trigger = menu.and_then(|menu| menu.trigger.as_deref());
        let of_header = trigger.and_then(|trigger| trigger.strip_prefix("project:"));
        let lane = of_header
            .and_then(flow_lane_of_group)
            .and_then(|lane| lane.rsplit_once(':'))
            .map(|(lane, _)| lane.to_string());
        let starts = match command["type"].as_str() {
            Some("projectAction") => ["agent", "coordinator"]
                .iter()
                .any(|action| command["action"] == *action),
            Some("agentAccounts") => command["action"] == "launch",
            Some("command") => command["message"]["type"] == "createProjectTerminal",
            _ => false,
        };
        let group = command["groupId"].as_str();
        let group = group.or_else(|| command["message"]["groupId"].as_str());
        if let Some((lane, group)) = lane.zip(group).filter(|_| starts) {
            self.gx_store_flow_starts_in(group, lane);
        }
    }

    /// A row of one of these menus was picked.
    pub(in crate::app::native_sidebar) fn run_flow_menu_command(
        &mut self,
        command: &Value,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match command["do"].as_str() {
            Some(NEW_LANE) => return self.gx_store_start_new_lane(cx),
            Some("foldAll") => return self.gx_store_fold_all_flow_lanes(cx),
            Some("computer") => {
                let computer = command["computer"].as_str().unwrap_or_default();
                self.gx_store_toggle_flow_computer(computer, cx);
                // The menu stays open, so its check marks follow.
                let rows = self.flow_computers_menu();
                if let Some(menu) = &mut self.native_sidebar.menu {
                    menu.refresh_from(rows.iter());
                }
                return;
            }
            Some("newLooseChat") => return self.gx_store_start_loose_flow_chat(cx),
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
            match command["do"].as_str() {
                Some("moveToNew") => self.open_flow_new_lane(vec![chat.to_string()], window, cx),
                Some("ownLane") => self.give_flow_chat_own_lane(chat, None, false, cx),
                _ => self.move_flow_chat(chat, lane, cx),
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
            Some(does @ ("sleepInactive" | "closeInactive")) => {
                let action = match does {
                    "sleepInactive" => BulkAction::Sleep,
                    _ => BulkAction::Close,
                };
                // Asked again, since one may have started to work while the menu was open.
                if let Some(message) = self.flow_lane_inactive(lane, action) {
                    let mut asked = json!({ "type": "command", "message": message });
                    asked[CONFIRMED_IN_PLACE] = command[CONFIRMED_IN_PLACE].clone();
                    self.dispatch_native_sidebar_ui(asked, cx);
                }
                return;
            }
            Some("join") => return self.join_flow_lane(lane, cx),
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

    /// Gives a chat a lane of its own above (or below) the lane in `beside`, or where it is now.
    /// `here` puts it in the picked Space when there is no lane to stand beside.
    pub(super) fn give_flow_chat_own_lane(
        &mut self,
        chat: &str,
        beside: Option<(&str, bool)>,
        here: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(list) = self.gx_store_flow_list() else {
            return;
        };
        let lane = made_lane_id(&uuid::Uuid::new_v4().simple().to_string());
        let Some(mut edits) = list.own_lane(chat, lane.clone(), beside) else {
            return;
        };
        if let Some(FlowEdit::Own { space, .. }) =
            edits.first_mut().filter(|_| here && beside.is_none())
        {
            let picked = self.gx_store_flow_scope().space.clone();
            *space = Some(picked.unwrap_or_default());
        }
        let own = list.lanes().find(|known| known.is_own_of(chat));
        let row = lane_row_id(own.map_or(&lane, |own| &own.id));
        self.islands_stay_while(cx, |app, cx| {
            app.gx_store_edit_flow_lanes_with_undo(edits, Some(row), cx);
        });
    }

    /// Puts a chat's own lane in the lane of the project it works on.
    pub(super) fn join_flow_lane(&mut self, lane: &str, cx: &mut gpui::Context<Self>) {
        let Some(list) = self.gx_store_flow_list() else {
            return;
        };
        let into = list.lane(lane).and_then(|lane| lane.joins.as_deref());
        if let Some((into, edits)) = into.zip(list.join_lane(lane)) {
            let beside = lane_row_id(into);
            self.islands_stay_while(cx, |app, cx| {
                app.gx_store_edit_flow_lanes_with_undo(edits, Some(beside), cx);
            });
        }
    }

    /// Puts a chat in `lane`, or out of all lanes.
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
