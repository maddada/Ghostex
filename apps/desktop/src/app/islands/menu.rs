//! An island's right-click menu, on its bar at rest and on all of it in the overview: to another
//! lane, over the whole window, its session's other view, closed. Drawn by the sidebar's menu builder.

use ghostex_islands_core::{
    Action, ContentId, ContentKind, Destination, DragSource, LaneId, TileId, Width,
};
use gpui::{Bounds, Context, Pixels, Point, Window};
use serde_json::{Value, json};

use super::bar::chat_menu_trigger;
use super::page_bar::PageAsked;
use super::page_menu::{page_rows, wish_of_row};
use super::stage::{ChatMenuAsked, CloseAsked, IslandsStage, OtherViewAsked, PopOutAsked};
use crate::GhostexGpuiApp;
use crate::app::model::TabSound;
use crate::app::native_sidebar::menus::{SidebarMenuAlign, SidebarMenuOpener};

/// What a picked row says it is for (native_sidebar/actions.rs).
const TYPE: &str = "islandsMenu";

impl IslandsStage {
    pub(super) fn show_menu(
        &mut self,
        of: DragSource,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(items) = self.menu_items(of) else {
            return;
        };
        let room = Bounds::new(self.origin, self.size);
        // Its corner is at the pointer.
        let opener = SidebarMenuOpener::below(Bounds::new(position, Default::default()));
        GhostexGpuiApp::show_native_menu_in_region(&items, opener, room, window, cx);
    }

    fn menu_items(&self, of: DragSource) -> Option<Value> {
        let (tile, tab) = match of {
            DragSource::Tile(tile) => (tile, None),
            DragSource::Tab(tile, tab) => (tile, Some(tab)),
        };
        let lanes = &self.scene.lanes;
        let lane = lanes.lane_of(tile)?;
        // The tab by its id: others may come and go while the menu is up.
        let tab = match tab {
            Some(tab) => Some(lane.tile(tile)?.tabs.get(tab)?.id.0),
            None => None,
        };
        let row = |label: &str, icon: &str, does: Value| {
            let mut command = json!({ "type": TYPE, "island": tile.0, "tab": tab });
            for (name, value) in does.as_object().into_iter().flatten() {
                command[name] = value.clone();
            }
            json!({ "label": label, "icon": icon, "command": command })
        };
        let line = || json!({ "separator": true });

        let mut to = self
            .known
            .lanes
            .iter()
            .filter(|(other, _)| *other != lane.id)
            .map(|(other, name)| {
                let to = json!({ "do": "move", "lane": other.0 });
                row(name, "layout-columns", to)
            })
            .collect::<Vec<_>>();
        if !to.is_empty() {
            to.push(line());
        }
        to.push(row("New lane", "plus", json!({ "do": "newLane" })));
        if self.scene.can_ungroup(of) {
            to.push(row("No project", "messages", json!({ "do": "ungroup" })));
        }
        let mut items = vec![json!({
            "label": "Move to lane",
            "icon": "switch-horizontal",
            "presentation": "beside",
            "children": to,
        })];
        if tab.is_none() && lane.columns.len() > 1 {
            let column = lane.find(tile).and_then(|at| lane.columns.get(at.col));
            let filled = column.is_some_and(|column| column.width == Width::Fill);
            let (label, icon) = if filled {
                ("Share the window", "layout-columns")
            } else {
                ("Fill the window", "maximize")
            };
            items.push(row(label, icon, json!({ "do": "fill" })));
        }
        let tabs = lane.tile(tile).map(|island| (&island.tabs, island.active));
        let content = tabs.and_then(|(tabs, active)| match tab {
            Some(tab) => tabs.iter().find(|other| other.id.0 == tab),
            None => tabs.get(active),
        });
        let content = content.map(|tab| tab.content);
        if let Some(page) = content.filter(|content| content.kind == ContentKind::Page) {
            items.push(line());
            let face = self.face(page.id).and_then(|face| face.page.as_ref());
            let muted = face.is_some_and(|page| page.sound == Some(TabSound::Muted));
            items.extend(page_rows(page.id, muted, row));
        }
        if let Some(content) = content
            && self.face(content.id).is_some_and(|face| face.both)
        {
            // As today's window calls the two (render/terminal_agent_action_bar.rs).
            let (label, icon) = if content.kind == ContentKind::Terminal {
                ("Chat View", "message-circle")
            } else {
                ("Terminal View", "terminal-2")
            };
            let show = json!({ "do": "otherView", "content": content.id.0 });
            items.push(row(label, icon, show));
        }
        if let Some(content) =
            content.filter(|content| !matches!(content.kind, ContentKind::Page | ContentKind::View))
            && let Some(popout) = ghostex_gx_core::session_menu_layout::entry("popout")
        {
            let does = json!({ "do": "popOut", "content": content.id.0 });
            let mut row = row(popout.label, popout.icon, does);
            row["hotkey"] = json!(popout.hotkey);
            items.push(row);
        }
        items.push(line());
        let close = if tab.is_some() { "Close tab" } else { "Close" };
        items.push(row(close, "x", json!({ "do": "close" })));
        Some(json!(items))
    }

    fn run_menu_command(
        &mut self,
        command: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let id = TileId(command["island"].as_u64()?);
        let island = self.scene.lanes.tile(id)?;
        let tab = match command["tab"].as_u64() {
            Some(tab) => Some(island.tabs.iter().position(|other| other.id.0 == tab)?),
            None => None,
        };
        let what = tab.map_or(DragSource::Tile(id), |tab| DragSource::Tab(id, tab));
        match command["do"].as_str()? {
            "move" => {
                let lane = LaneId(command["lane"].as_u64()?);
                self.move_to(what, Destination::Lane(lane), window, cx);
            }
            "newLane" => {
                self.move_to(what, Destination::NewLane, window, cx);
            }
            "ungroup" => {
                self.move_to(what, Destination::Ungrouped, window, cx);
            }
            "fill" => {
                self.act(Action::FocusTile(id), cx);
                self.act(Action::ToggleFill, cx);
            }
            "close" => {
                let close = tab.map_or(Action::CloseTile(id), |tab| Action::CloseTab(id, tab));
                cx.emit(CloseAsked(close));
            }
            "otherView" => {
                cx.emit(OtherViewAsked(ContentId(command["content"].as_u64()?)));
            }
            "popOut" => {
                cx.emit(PopOutAsked(ContentId(command["content"].as_u64()?)));
            }
            does => {
                let page = ContentId(command["content"].as_u64()?);
                let wish = wish_of_row(does)?;
                cx.emit(PageAsked { page, wish });
            }
        }
        Some(())
    }
}

impl GhostexGpuiApp {
    /// Opens the three-dot menu for a chat island using the sidebar's native menu builder.
    pub(super) fn islands_open_chat_menu(
        &mut self,
        asked: &ChatMenuAsked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.islands.contents.key(asked.content).cloned() else {
            return;
        };
        let mut items = self.gx_store_island_chat_menu_rows(&session.to_sidebar_session_id(), cx);
        if items.is_empty() {
            return;
        }
        if asked.both {
            let terminal_view = json!({
                "label": "Terminal View",
                "icon": "terminal-2",
                "command": {
                    "type": TYPE,
                    "island": asked.tile.0,
                    "tab": Value::Null,
                    "do": "otherView",
                    "content": asked.content.0,
                },
            });
            let more = ghostex_gx_core::session_menu_layout::MORE.label;
            let at = items
                .iter()
                .position(|item| item["label"] == more)
                .unwrap_or(items.len());
            items.insert(at, terminal_view);
        }
        let mut opener = match asked.button {
            Some(button) => {
                let mut opener = SidebarMenuOpener::below(button).from_button(button);
                opener.align = SidebarMenuAlign::Right;
                opener
            }
            None => SidebarMenuOpener::below(Bounds::new(asked.position, Default::default())),
        };
        opener = opener.toggled_by(chat_menu_trigger(asked.tile), asked.press);
        GhostexGpuiApp::show_native_menu_in_region(
            &Value::Array(items),
            opener,
            asked.room,
            window,
            cx,
        );
    }

    /// A row of an island's menu was picked.
    pub(crate) fn run_islands_menu_command(
        &mut self,
        command: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(stage) = &self.islands.stage {
            stage.update(cx, |stage, cx| stage.run_menu_command(command, window, cx));
        }
    }
}
