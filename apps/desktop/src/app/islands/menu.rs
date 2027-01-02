//! An island's menu, from its three dots, a right-click on its bar and, in the overview, one on
//! all of it: what its page or session has for it, the header's controls that are not in its bar
//! (`bar_buttons`) and where it goes in its strip. Drawn by the sidebar's menu builder.

use ghostex_gx_chat_core::extras::page_menu::{FIND_HOTKEY, PageAction};
use ghostex_islands_core::{Action, ContentId, ContentKind, DragSource, TileId};
use gpui::{App, Bounds, ClickEvent, Context, Pixels, Point, Window};
use serde_json::{Value, json};

use super::bar::{FILL_KEYS, menu_trigger};
use super::chats::shell_id;
use super::page_bar::PageAsked;
use super::page_menu::{DUPLICATE, HISTORY, REOPEN_AT, REOPEN_CLOSED, page_rows, wish_of_row};
use super::stage::{CloseAsked, IslandsStage, OtherViewAsked, PopOutAsked};
use super::view_menu::ViewAsked;
use crate::GhostexGpuiApp;
use crate::app::helpers::{HEADER_MORE_GROUPS, HeaderSlot};
use crate::app::model::TabSound;
use crate::app::native_sidebar::menus::{SidebarMenuAlign, SidebarMenuOpener, press_position};
use crate::app::render::workarea_header::header_pins::header_pin_label;
use crate::hotkey_label::terminal_overlay_hotkey_chord_label;

/// What a picked row says it is for (native_sidebar/actions.rs).
pub(super) const TYPE: &str = "islandsMenu";

pub(super) fn pin_command(slot: HeaderSlot, pinned: bool) -> Value {
    json!({ "type": TYPE, "do": "pin", "slot": slot.key(), "pinned": pinned })
}

impl IslandsStage {
    pub(super) fn show_menu(
        &mut self,
        of: DragSource,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put_cards_away(of, cx);
        self.outside_notice_meets_menu(Some(position), cx);
        let Some(items) = self.menu_items(of, cx) else {
            return;
        };
        self.show_items_at(&items, position, window, cx);
    }

    /// The same menu, from a right-click on one of the header's controls in the bar: first its pin.
    pub(super) fn show_slot_menu(
        &mut self,
        id: TileId,
        slot: HeaderSlot,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put_cards_away(DragSource::Tile(id), cx);
        // The control's own menu, which a press on its button leaves to that button.
        let _ = self.app.update(cx, |app, cx| {
            app.close_gpui_titlebar_popup(None, window, cx);
        });
        let (Some(app), Some(tile)) = (self.app.upgrade(), self.scene.lanes.tile(id)) else {
            return;
        };
        let app = app.read(cx);
        let pinned = app.header_slot_pinned(slot);
        let in_use = app.island_slot_state(tile.content().id, slot, cx).in_use;
        let unpin = json!({
            "label": header_pin_label(pinned, in_use),
            "icon": "pin-outline",
            "command": pin_command(slot, !pinned),
        });
        self.show_menu_with(id, unpin, position, window, cx);
    }

    /// The pane's menu with `first` over its rows.
    pub(super) fn show_menu_with(
        &mut self,
        id: TileId,
        first: Value,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = vec![first];
        if let Some(Value::Array(rest)) = self.menu_items(DragSource::Tile(id), cx) {
            items.push(json!({ "separator": true }));
            items.extend(rest);
        }
        self.show_items_at(&json!(items), position, window, cx);
    }

    fn show_items_at(
        &self,
        items: &Value,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let room = Bounds::new(self.origin, self.size);
        // Its corner is at the pointer.
        let opener = SidebarMenuOpener::below(Bounds::new(position, Default::default()));
        GhostexGpuiApp::show_native_menu_in_region(items, opener, room, window, cx);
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
        self.put_cards_away(DragSource::Tile(id), cx);
        self.outside_notice_meets_menu(press_position(press), cx);
        let (Some(items), Some(button)) = (self.menu_items(DragSource::Tile(id), cx), button)
        else {
            return;
        };
        let room = Bounds::new(self.origin, self.size);
        let mut opener = SidebarMenuOpener::below(button)
            .from_button(button)
            .toggled_by(menu_trigger(id), press_position(press));
        opener.align = SidebarMenuAlign::Right;
        GhostexGpuiApp::show_native_menu_in_region(&items, opener, room, window, cx);
        // Commit's row shows the last numbers; the new ones follow (`refresh_button_menu`).
        let commit = |item: &Value| item["command"]["slot"] == HeaderSlot::Commit.key();
        if items
            .as_array()
            .is_some_and(|items| items.iter().any(commit))
        {
            let _ = self
                .app
                .update(cx, |app, cx| app.git_refresh_for_header_menu(cx));
        }
    }

    /// New Git numbers came: the open menu of a pane's three dots takes them where it stands.
    fn refresh_button_menu(&mut self, cx: &mut Context<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let tiles: Vec<TileId> = self.bars.borrow().keys().copied().collect();
        let open = app.read(cx).native_sidebar.menu.as_ref().and_then(|menu| {
            tiles
                .into_iter()
                .find(|id| menu.opened_by(&menu_trigger(*id)))
        });
        let Some(Value::Array(rows)) =
            open.and_then(|id| self.menu_items(DragSource::Tile(id), cx))
        else {
            return;
        };
        app.update(cx, |app, cx| {
            // The same rows again would close a submenu and undo an armed x.
            let menu = app.native_sidebar.menu.as_ref();
            let shown = menu.and_then(|menu| menu.panels.first());
            if shown.is_some_and(|panel| panel.items != rows) {
                app.replace_native_sidebar_menu_rows(rows, cx);
            }
        });
    }

    fn outside_notice_meets_menu(&self, press: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let _ = self.app.update(cx, |app, _| {
            app.outside_notice_meets_menu(press);
        });
    }

    /// A chat's Work or Session details card hangs from the same three dots, in a window over this
    /// one, and would cover the menu.
    pub(super) fn put_cards_away(&self, of: DragSource, cx: &mut Context<Self>) {
        let (DragSource::Tile(tile) | DragSource::Tab(tile, _)) = of;
        let content = self.scene.lanes.tile(tile).map(|tile| tile.content().id);
        let app = self.app.upgrade();
        let chat = content.zip(app).and_then(|(content, app)| {
            app.read(cx)
                .native_chat_view_for_shell_session(shell_id(content))
        });
        if let Some(chat) = chat {
            chat.update(cx, |chat, cx| chat.close_floating_menu(cx));
        }
    }

    /// CDXC:Islands 2026-12-26 DECISION:
    /// User: "we can move everything under the 3 dots tho except for the actual context %", and of the pictures they picked A. So a pane's three dots have every control of Classic's header that its bar does not, with Classic's groups and pins, and Customize last. Close is a button in the bar, and since 2026-12-27 fill is too (bar.rs), so only an island with tabs has a row here, which closes all of them. From 2026-12-25 stay that the chat's own rows are left out ("ur shownig me the same stuff that's in the chatbox again"), and that the overview, which draws no buttons, has fill and close here and a tab's menu Close tab. Move left, Move right and Join as a tab are gone: "i don't like move left/right items and join as tab we can do those by just drag and drop pls remove those from all the different ones (drop right in the middle of another pane should be join as a tab, and dragging a ta out allows u to untab something". The dragging is islands-core's scene/drag.rs.
    pub(super) fn menu_items(&self, of: DragSource, cx: &App) -> Option<Value> {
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

        let mut groups = vec![Vec::new()];
        // Without buttons to press.
        let bare = self.scene.in_overview();
        let tabs = lane.tile(tile).map(|island| (&island.tabs, island.active));
        let content = tabs.and_then(|(tabs, active)| match tab {
            Some(tab) => tabs.iter().find(|other| other.id.0 == tab),
            None => tabs.get(active),
        });
        let content = content.map(|tab| tab.content);
        if let Some(page) = content.filter(|content| content.kind == ContentKind::Page) {
            let face = self.face(page.id).and_then(|face| face.page.as_ref());
            let muted = face.is_some_and(|page| page.sound == Some(TabSound::Muted));
            let in_front = lane.tile(tile).map(|tile| tile.content().id) == Some(page.id);
            let bars = self.bars.borrow();
            let button = !bare && in_front && bars.get(&tile).is_some_and(|bar| bar.outside);
            let web = face.is_some_and(|page| page.web);
            let first = match tab {
                Some(_) => face.is_some_and(|page| !page.empty).then_some(DUPLICATE),
                None => Some(HISTORY),
            };
            let mut rows = page_rows(page.id, first, muted, web && !button, row);
            if tab.is_some()
                && let Some(app) = self.app.upgrade()
            {
                let app = app.read(cx);
                let project = app.islands.contents.page(page.id);
                let any =
                    project.is_some_and(|page| app.browser_closed_tabs.any(Some(&page.project)));
                let does = json!({ "do": REOPEN_CLOSED, "content": page.id.0 });
                let mut reopen = row("Reopen tab", "history", does);
                reopen["disabled"] = json!(!any);
                rows.insert(rows.len().min(REOPEN_AT), reopen);
            }
            // The page on screen, from its pane's own three dots.
            if tab.is_none() && !bare && face.is_some_and(|page| page.live_page) {
                let find = PageAction::Find;
                let does = json!({ "do": find.name(), "content": page.id.0 });
                let mut find = row(find.label(), "search", does);
                find["keyLabel"] = json!(crate::app::hotkeys::gpui_configured_hotkey_label(
                    FIND_HOTKEY
                ));
                rows.insert(0, find);
            }
            groups.push(rows);
        }
        if let Some(content) = content
            && let Some(face) = self.face(content.id)
            && !face.view_rows.is_empty()
        {
            let rows = face.view_rows.iter().map(|view| {
                let does = json!({ "do": "view", "view": view.does, "content": content.id.0 });
                row(view.label, view.icon, does)
            });
            groups.push(rows.collect());
        }
        if let Some(content) = content.filter(|content| content.kind == ContentKind::Terminal)
            && self.face(content.id).is_some_and(|face| face.both)
        {
            // As today's window calls it (render/terminal_agent_action_bar.rs).
            let show = json!({ "do": "otherView", "content": content.id.0 });
            groups.push(vec![row("Chat View", "message-circle", show)]);
        }
        let buttons = !bare && tab.is_none();
        if buttons && let Some(content) = content {
            groups.extend(self.slot_rows(tile, content.id, row, cx));
            groups.push(self.view_rows_without_room(tile));
        } else if let Some(content) =
            content.filter(|content| !matches!(content.kind, ContentKind::Page | ContentKind::View))
            && let Some(popout) = ghostex_gx_core::session_menu_layout::entry("popout")
        {
            let does = json!({ "do": "popOut", "content": content.id.0 });
            let mut row = row(popout.label, popout.icon, does);
            row["hotkey"] = json!(popout.hotkey);
            groups.push(vec![row]);
        }
        let mut place = Vec::new();
        if bare
            && tab.is_none()
            && let Some(filled) = self.fills_window(tile)
        {
            let (label, icon) = if filled {
                ("Share the window", "minimize")
            } else {
                ("Fill the window", "maximize")
            };
            let mut fill = row(label, icon, json!({ "do": "fill" }));
            fill["keyLabel"] = json!(terminal_overlay_hotkey_chord_label(FILL_KEYS));
            place.push(fill);
        }
        if tab.is_some() {
            place.push(row("Close tab", "x", json!({ "do": "close" })));
        } else if lane.tile(tile).is_some_and(|tile| tile.tabs.len() > 1) {
            place.push(row("Close all tabs", "x", json!({ "do": "close" })));
        } else if bare {
            place.push(row("Close", "x", json!({ "do": "close" })));
        }
        groups.push(place);
        if buttons {
            // Classic's words and icon (`header_more_customize_row`).
            groups.push(vec![row(
                "Customize",
                "adjustments-horizontal",
                json!({ "do": "customize" }),
            )]);
        }
        groups.retain(|group| !group.is_empty());
        let items = groups.join(&json!({ "separator": true }));
        (!items.is_empty()).then(|| json!(items))
    }

    /// The controls of Classic's header that apply to `content` and are not in the bar, by group.
    fn slot_rows(
        &self,
        tile: TileId,
        content: ContentId,
        row: impl Fn(&str, &str, Value) -> Value,
        cx: &App,
    ) -> Vec<Vec<Value>> {
        let Some(app) = self.app.upgrade() else {
            return Vec::new();
        };
        let app = app.read(cx);
        let bars = self.bars.borrow();
        let in_bar = |slot| bars.get(&tile).is_some_and(|bar| bar.slots.contains(&slot));
        let slot_row = |&slot: &HeaderSlot| {
            let state = app.island_slot_state(content, slot, cx);
            if !state.available || in_bar(slot) {
                return None;
            }
            let does = json!({ "do": "slot", "slot": slot.key(), "content": content.0 });
            let icon = slot.icon().trim_start_matches("titlebar/");
            let mut row = row(slot.label(), icon.trim_end_matches(".svg"), does);
            if let Some((added, removed)) = state.lines {
                row["lines"] = json!([added, removed]);
            } else if let Some(status) = state.status {
                row["suffix"] = json!(status);
            } else if slot == HeaderSlot::Popout
                && let Some(popout) = ghostex_gx_core::session_menu_layout::entry("popout")
            {
                row["hotkey"] = json!(popout.hotkey);
            }
            if slot.can_pin() {
                // One that is pinned is here for want of room in the bar.
                let pinned = app.header_slot_pinned(slot);
                let label = header_pin_label(pinned, false);
                row["secondary"] = json!({
                    "icon": if pinned { "pin-filled" } else { "pin-outline" },
                    "label": "",
                    "ariaLabel": label,
                    "tooltip": label,
                    "hoverOnly": true,
                    "command": pin_command(slot, !pinned),
                });
            }
            Some(row)
        };
        let groups = HEADER_MORE_GROUPS.iter();
        groups
            .map(|slots| slots.iter().filter_map(slot_row).collect())
            .collect()
    }

    /// Gives a pane the window, or lets it share it again.
    pub(super) fn toggle_fill(&mut self, id: TileId, cx: &mut Context<Self>) {
        self.act(Action::FocusTile(id), cx);
        self.act(Action::ToggleFill, cx);
    }

    fn run_menu_command(&mut self, command: &Value, cx: &mut Context<Self>) -> Option<()> {
        let id = TileId(command["island"].as_u64()?);
        let island = self.scene.lanes.tile(id)?;
        let tab = match command["tab"].as_u64() {
            Some(tab) => Some(island.tabs.iter().find(|other| other.id.0 == tab)?.id),
            None => None,
        };
        match command["do"].as_str()? {
            "fill" => self.toggle_fill(id, cx),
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
    /// New Git numbers came (`IslandsStage::refresh_button_menu`). Once this update is over: the
    /// menu's rows are read out of the app.
    pub(crate) fn refresh_island_button_menu(&mut self, cx: &mut Context<Self>) {
        if self.native_sidebar.menu.is_none() {
            return;
        }
        let Some(stage) = self.islands.stage.clone() else {
            return;
        };
        cx.defer(move |cx| stage.update(cx, |stage, cx| stage.refresh_button_menu(cx)));
    }

    /// A row of an island's menu was picked.
    pub(crate) fn run_islands_menu_command(
        &mut self,
        command: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command["do"].as_str() {
            Some("slot") => {
                self.run_island_slot(command, window, cx);
            }
            Some(super::terminal_computer::PICKED) => self.run_terminal_computer(command, cx),
            Some("newPane") => self.run_new_pane_menu(command, window, cx),
            Some("views") => self.open_gpui_settings_views(Some(window), cx),
            Some("pinView") => _ = self.run_new_pane_menu_part(command, cx),
            // Unpin, the first row of a control's right-click menu.
            Some("pin") => _ = self.run_islands_menu_pin(command, cx),
            Some("customize") => self.open_gpui_settings_header_buttons(Some(window), cx),
            _ => {
                if let Some(stage) = &self.islands.stage {
                    stage.update(cx, |stage, cx| stage.run_menu_command(command, cx));
                }
            }
        }
    }

    /// The pin of a row was pressed, or a control's Unpin: it goes to the bar or to the three dots,
    /// as Classic's goes to its header or menu. Or the pin or the x of a row of New pane's menu.
    /// Returns whether `command` was that.
    pub(crate) fn run_islands_menu_pin(&mut self, command: &Value, cx: &mut Context<Self>) -> bool {
        if command["type"] != TYPE {
            return false;
        }
        // The menu of New pane stays open for more.
        if self.run_new_pane_menu_part(command, cx) {
            return true;
        }
        if command["do"] != "pin" {
            return false;
        }
        if let Some(slot) = command["slot"].as_str().and_then(HeaderSlot::from_key) {
            self.set_header_slot_pinned(slot, command["pinned"] == true, cx);
        }
        self.dismiss_native_sidebar_menu(cx);
        true
    }
}
