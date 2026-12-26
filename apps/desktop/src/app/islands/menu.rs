//! An island's menu, from its three dots, a right-click on its bar and, in the overview, one on
//! all of it: what its page or session has for it. Drawn by the sidebar's menu builder.

use ghostex_islands_core::{Action, ContentId, ContentKind, DragSource, TileId, Width};
use gpui::{Bounds, ClickEvent, Context, Pixels, Point, Window};
use serde_json::{Value, json};

use super::bar::menu_trigger;
use super::page_bar::PageAsked;
use super::page_menu::{page_rows, wish_of_row};
use super::stage::{CloseAsked, IslandsStage, OtherViewAsked, PopOutAsked};
use super::view_menu::ViewAsked;
use crate::GhostexGpuiApp;
use crate::app::model::TabSound;
use crate::app::native_sidebar::menus::{SidebarMenuAlign, SidebarMenuOpener, press_position};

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

    /// The same menu, hung from the bar's three dots.
    pub(super) fn show_button_menu(
        &mut self,
        id: TileId,
        button: Option<Bounds<Pixels>>,
        press: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(items), Some(button)) = (self.menu_items(DragSource::Tile(id)), button) else {
            return;
        };
        let room = Bounds::new(self.origin, self.size);
        let mut opener = SidebarMenuOpener::below(button)
            .from_button(button)
            .toggled_by(menu_trigger(id), press_position(press));
        opener.align = SidebarMenuAlign::Right;
        GhostexGpuiApp::show_native_menu_in_region(&items, opener, room, window, cx);
    }

    /// CDXC:Islands 2026-12-25 DECISION:
    /// User, page "Flow: what the three dots on a pane show": leave out what has a button right beside the three dots (fill and close). The chat's own rows, Terminal View among them, are left out too: "ur shownig me the same stuff that's in the chatbox again". The overview draws no buttons, so fill and close are in its menu, and a tab's keeps Close tab.
    ///
    /// CDXC:Islands 2026-12-26 DECISION:
    /// User, page "A web page's menu in Ghostex Flow": "i don't like move left/right items and join as tab we can do those by just drag and drop pls remove those from all the different ones (drop right in the middle of another pane should be join as a tab, and dragging a ta out allows u to untab something". Supersedes the day before, when they asked for the three rows. The dragging is islands-core's scene/drag.rs.
    ///
    /// `None` without anything to offer, and then there are no three dots.
    pub(super) fn menu_items(&self, of: DragSource) -> Option<Value> {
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

        let mut items = Vec::new();
        // Without buttons to press for them.
        let bare = self.scene.in_overview();
        if bare && tab.is_none() && lane.columns.len() > 1 {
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
            if !items.is_empty() {
                items.push(line());
            }
            let face = self.face(page.id).and_then(|face| face.page.as_ref());
            let muted = face.is_some_and(|page| page.sound == Some(TabSound::Muted));
            let in_front = lane.tile(tile).map(|tile| tile.content().id) == Some(page.id);
            let button = !bare && in_front && self.outside_buttons.borrow().contains(&tile);
            let web = face.is_some_and(|page| page.web);
            items.extend(page_rows(page.id, muted, web && !button, row));
        }
        if let Some(content) = content
            && let Some(face) = self.face(content.id)
            && !face.view_rows.is_empty()
        {
            if !items.is_empty() {
                items.push(line());
            }
            for view in &face.view_rows {
                let does = json!({ "do": "view", "view": view.does, "content": content.id.0 });
                items.push(row(view.label, view.icon, does));
            }
        }
        if let Some(content) = content.filter(|content| content.kind == ContentKind::Terminal)
            && self.face(content.id).is_some_and(|face| face.both)
        {
            // As today's window calls it (render/terminal_agent_action_bar.rs).
            let show = json!({ "do": "otherView", "content": content.id.0 });
            items.push(row("Chat View", "message-circle", show));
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
        if bare || tab.is_some() {
            if !items.is_empty() {
                items.push(line());
            }
            let close = if tab.is_some() { "Close tab" } else { "Close" };
            items.push(row(close, "x", json!({ "do": "close" })));
        }
        (!items.is_empty()).then(|| json!(items))
    }

    fn run_menu_command(&mut self, command: &Value, cx: &mut Context<Self>) -> Option<()> {
        let id = TileId(command["island"].as_u64()?);
        let island = self.scene.lanes.tile(id)?;
        let tab = match command["tab"].as_u64() {
            Some(tab) => Some(island.tabs.iter().position(|other| other.id.0 == tab)?),
            None => None,
        };
        match command["do"].as_str()? {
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
            "view" => {
                let view = ContentId(command["content"].as_u64()?);
                let does = command["view"].as_str()?.to_string();
                cx.emit(ViewAsked { view, does });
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
    /// A row of an island's menu was picked.
    pub(crate) fn run_islands_menu_command(&mut self, command: &Value, cx: &mut Context<Self>) {
        if let Some(stage) = &self.islands.stage {
            stage.update(cx, |stage, cx| stage.run_menu_command(command, cx));
        }
    }
}
