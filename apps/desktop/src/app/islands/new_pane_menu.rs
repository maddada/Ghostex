//! New pane: the button in the bar of every pane (bar_buttons.rs), the one in an empty window, and
//! the menu of their right click, with what to open.
//!
//! CDXC:Islands 2026-12-28 DECISION:
//! User: "let's show this dropdown thingy only when i right click on this button but if i just click it gimme empty pane and i pick option inside that pane basically / also allow me to pin from here to the top bar if someone wants / and have x button i need to click twice to disable a view / and at the bottom we need to show item called "Views" like we do in rail we show "Extensions" there". So a click opens an empty pane beside the one it is in, and a right click (or the menu key of the keyboard) the menu, which has no Empty pane any more. Its rows are what the empty pane offers, in the same order (`pane_choices` in render/view_picker.rs), each with a pin and an x as the rows of the rail's ⋯ have. A pinned view is an icon in the bar, left of the context %, and stays in the menu with its pin filled in. Unpin for the button itself (CDXC:Islands 2026-12-26 in bar_buttons.rs) is over Views. Supersedes the click of 2026-12-26 that opened the menu.
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! User: "i don't like new pane in the sidebar honestly, i want to just make it a small button on the top right of the chat". Its menu is the one they asked for before ("please also have dropdown for it"): what the empty pane's picker offers (`pane_choices` in render/view_picker.rs), in the user's order, now with the empty pane itself first, for a small button has no arrow of its own. With no pane open there is no bar, so the empty window has the button. Supersedes the same day's row of the sidebar with an arrow at its end.
//!
//! SEE-ALSO: workarea/view_switch.rs (what the x does).

use std::sync::Arc;

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, InteractiveElement as _, IntoElement as _,
    MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::ElementExt as _;

use ghostex_islands_core::{Action, DragSource, TileId};
use ghostex_settings_catalog::header_pins;
use serde_json::{Value, json};

use super::bar::{BUTTON, RADIUS, button_that_says};
use super::menu::{TYPE, pin_command};
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::extensions::GpuiInstalledExtension;
use crate::app::helpers::{
    HeaderSlot, header_icon_size, titlebar_active_text_color, titlebar_button_hover_color,
    titlebar_icon_color, titlebar_svg_icon, titlebar_tooltip, titlebar_tooltip_label,
};
use crate::app::model::{TitlebarMode, TitlebarModeSwitcherItem};
use crate::app::native_sidebar::images::svg_data_url;
use crate::app::native_sidebar::menus::{
    MenuOwner, SidebarMenuAlign, SidebarMenuOpener, press_position, record_menu_owner,
};
use crate::app::render::view_picker::{pane_choice_icon, pane_choice_label};
use crate::app::render::workarea_header::header_pins::header_pin_label;
use crate::app::workarea::view_switch::{ViewSwitch, view_turn_off_hint};
use crate::shared_settings;

/// What opens an empty pane without the menu.
const HOTKEY: &str = "toggleViewPanel";

/// Whether the view is an icon in the bar.
pub(crate) fn view_pinned(mode: TitlebarMode) -> bool {
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    header_pins::view_pinned(settings.object(), &mode.element_slug())
}

pub(crate) fn set_view_pinned_in_settings(view: TitlebarMode, pinned: bool) {
    let mut settings = shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .clone();
    let pins = header_pins::with_view_pin(&settings, &view.element_slug(), pinned);
    settings.insert(header_pins::HEADER_PINS_KEY.to_string(), pins);
    if let Err(error) = shared_settings::write_shared_sidebar_settings_object(settings) {
        log::error!("Header pins: could not save a view: {error:?}");
    }
}

/// What the menu of `tile`'s button is told apart by.
fn trigger(tile: Option<TileId>) -> String {
    format!("island-new-pane:{}", tile.map_or(0, |tile| tile.0))
}

/// A button that stands on the ground, where there is no pane.
pub(super) fn ground_button(
    id: &'static str,
    icon: &'static str,
    name: SharedString,
    scale: f32,
) -> Stateful<Div> {
    div()
        .id(id)
        // The ground it lies on moves the window, and Windows gives the press to that.
        .when(cfg!(target_os = "windows"), |button| button.occlude())
        .role(Role::Button)
        .aria_label(name.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.0 * scale))
        .h(px(30.0 * scale))
        .px(px(10.0 * scale))
        .rounded(px(RADIUS * scale))
        .text_size(px(13.0 * scale))
        .text_color(titlebar_active_text_color())
        .hover(|this| this.bg(titlebar_button_hover_color()))
        .child(titlebar_svg_icon(icon, 15.0 * scale, titlebar_icon_color()))
        .child(name)
}

impl IslandsStage {
    /// The menu of `tile`'s button is open.
    pub(super) fn picks_new_pane(&self, tile: Option<TileId>) -> bool {
        self.open_menu_trigger.as_deref() == Some(trigger(tile).as_str())
    }

    /// `owner` is where the button is, for its menu.
    pub(super) fn new_pane_button(
        &self,
        tile: TileId,
        owner: &MenuOwner,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = HeaderSlot::NewPane;
        let name = ghostex_i18n::tr(slot.label()).to_string().into();
        let tip = titlebar_tooltip_label(slot.label(), HOTKEY);
        button_that_says(
            "new-pane",
            slot.icon(),
            (15.0, BUTTON),
            self.scale,
            name,
            tip,
        )
        .hover(|this| this.bg(titlebar_button_hover_color()))
        .when(self.picks_new_pane(Some(tile)), |this| {
            this.bg(titlebar_button_hover_color())
        })
        .on_click(Self::opens_new_pane(Some(tile), cx))
        .on_prepaint(record_menu_owner(owner))
        .into_any_element()
    }

    /// The same where there is no pane yet.
    pub(super) fn first_pane_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let owner = self.first_pane.clone();
        let slot = HeaderSlot::NewPane;
        let name = SharedString::from(ghostex_i18n::tr(slot.label()).to_string());
        let tip = titlebar_tooltip_label(slot.label(), HOTKEY);
        ground_button("first-pane", slot.icon(), name, self.scale)
            .when(self.picks_new_pane(None), |this| {
                this.bg(titlebar_button_hover_color())
            })
            .tooltip(move |window, cx| titlebar_tooltip(tip.clone(), window, cx))
            .on_click(Self::opens_new_pane(None, cx))
            .on_mouse_down(MouseButton::Right, {
                let owner = owner.clone();
                cx.listener(move |stage, press: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let press = Some(press.position);
                    stage.ask_new_pane_menu(None, owner.get(), press, window, cx);
                })
            })
            .on_prepaint(record_menu_owner(&owner))
            .into_any_element()
    }

    /// A click on the button: an empty pane, beside `tile`. While its menu is open the click only
    /// closes that.
    fn opens_new_pane(
        tile: Option<TileId>,
        cx: &mut Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
        cx.listener(move |stage, event: &ClickEvent, window, cx| {
            cx.stop_propagation();
            let (app, press) = (stage.app.clone(), press_position(event));
            window.defer(cx, move |window, cx| {
                let _ = app.update(cx, |app, cx| {
                    let menu = trigger(tile);
                    if !app.native_sidebar_menu_toggled_shut(&menu, press, window, cx) {
                        app.open_new_pane_beside(tile, cx);
                    }
                });
            });
        })
    }

    /// The menu under `button`, asked for by a right click at `press` or by a key.
    pub(super) fn ask_new_pane_menu(
        &mut self,
        tile: Option<TileId>,
        button: Option<Bounds<Pixels>>,
        press: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tile) = tile {
            self.put_cards_away(DragSource::Tile(tile), cx);
        }
        let app = self.app.clone();
        // What there is to open is asked of the app, which looks at this strip for it.
        window.defer(cx, move |window, cx| {
            let _ = app.update(cx, |app, cx| {
                app.show_new_pane_menu(tile, button, press, window, cx);
            });
        });
    }

    /// The menu of the button of the pane the user is in.
    pub(super) fn new_pane_menu_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tile = self.scene.focused().map(|tile| tile.id);
        let button = match tile {
            Some(tile) => {
                let bars = self.bars.borrow();
                // In a narrow bar it is a row of the three dots.
                let bar = bars.get(&tile);
                bar.and_then(|bar| match bar.slots.contains(&HeaderSlot::NewPane) {
                    true => bar.new_pane.get(),
                    false => bar.more.get(),
                })
            }
            None => self.first_pane.get(),
        };
        self.ask_new_pane_menu(tile, button, None, window, cx);
    }

    /// The pinned views the bar of the pane the user is in has no room for, as rows of its three
    /// dots.
    pub(super) fn view_rows_without_room(&self, tile: TileId) -> Vec<Value> {
        let current = self
            .scene
            .focused()
            .is_some_and(|focused| focused.id == tile);
        let bars = self.bars.borrow();
        let views = self.pinned_views.iter().filter(|_| current);
        let in_bar = |mode| bars.get(&tile).is_some_and(|bar| bar.views.contains(&mode));
        let views = views.filter(|view| !in_bar(view.mode));
        let rows = views.map(|view| {
            let mut row = json!({
                "label": view.name.as_ref(),
                "command": open_view_command(view.mode, tile.0),
                "secondary": {
                    "icon": "pin-filled",
                    "label": "",
                    "ariaLabel": header_pin_label(true, false),
                    "tooltip": header_pin_label(true, false),
                    "hoverOnly": true,
                    "command": pin_view_command(view.mode, tile.0, false),
                },
            });
            put_icon(&mut row, view.mode, view.image.as_ref());
            row
        });
        rows.collect()
    }

    /// A pinned view's icon in the bar of `tile`. A click opens the view, as its row in the menu.
    pub(super) fn pinned_view_button(
        &self,
        tile: TileId,
        view: &PinnedView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mode = view.mode;
        let scale = self.scale;
        let side = px(BUTTON * scale);
        let icon = match &view.image {
            Some(image) => gpui::img(image.clone())
                .size(px(15.0 * scale))
                .into_any_element(),
            None => {
                let icon = pane_choice_icon(mode);
                titlebar_svg_icon(icon, header_icon_size(icon) * scale, titlebar_icon_color())
                    .into_any_element()
            }
        };
        let tip = view.name.clone();
        div()
            .id(SharedString::from(format!("view-{}", mode.element_slug())))
            .role(Role::Button)
            .aria_label(view.name.clone())
            .flex_none()
            .size(side)
            .rounded(px(RADIUS * scale))
            .flex()
            .items_center()
            .justify_center()
            .hover(|this| this.bg(titlebar_button_hover_color()))
            // Pressing a button is not picking up the island.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |stage, press: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let unpin = json!({
                        "label": header_pin_label(true, false),
                        "icon": "pin-outline",
                        "command": pin_view_command(mode, tile.0, false),
                    });
                    stage.show_menu_with(tile, unpin, press.position, window, cx);
                }),
            )
            .on_click(cx.listener(move |stage, _, window, cx| {
                cx.stop_propagation();
                let app = stage.app.clone();
                window.defer(cx, move |window, cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.run_new_pane_menu(&open_view_command(mode, tile.0), window, cx);
                    });
                });
            }))
            .tooltip(move |window, cx| titlebar_tooltip(tip.clone(), window, cx))
            .child(icon)
            .into_any_element()
    }
}

/// A view that is pinned to the bar.
pub(super) struct PinnedView {
    pub(super) mode: TitlebarMode,
    name: SharedString,
    /// The icon an extension brought.
    image: Option<Arc<gpui::Image>>,
}

/// The icon of the view on its row: `image` is what an extension brought.
fn put_icon(row: &mut Value, mode: TitlebarMode, image: Option<&Arc<gpui::Image>>) {
    match image {
        Some(image) => row["imageDataUrl"] = svg_data_url(image).into(),
        None => {
            let icon = pane_choice_icon(mode);
            let icon = icon.strip_prefix("titlebar/").unwrap_or(icon);
            row["icon"] = icon.strip_suffix(".svg").unwrap_or(icon).into();
        }
    }
}

fn open_view_command(mode: TitlebarMode, island: u64) -> Value {
    let mode = mode.element_slug();
    json!({ "type": TYPE, "do": "newPane", "island": island, "mode": mode })
}

fn pin_view_command(mode: TitlebarMode, island: u64, pinned: bool) -> Value {
    let view = mode.element_slug();
    json!({ "type": TYPE, "do": "pinView", "view": view, "pinned": pinned, "island": island })
}

impl GhostexGpuiApp {
    /// The views pinned to the bar that the strip's project can open, in the menu's order.
    pub(super) fn pinned_views(&self) -> Vec<PinnedView> {
        let settings = shared_settings::shared_sidebar_settings_snapshot();
        if !header_pins::any_view_pinned(settings.object()) {
            return Vec::new();
        }
        let choices = self.pane_choices().into_iter();
        let pinned = choices.filter(|choice| choice.is_available && view_pinned(choice.mode));
        let views = pinned.map(|choice| PinnedView {
            mode: choice.mode,
            name: pane_choice_label(choice.mode),
            image: self
                .pane_choice_extension(choice.mode)
                .map(|extension| extension.icon_image.clone()),
        });
        views.collect()
    }

    /// An empty pane beside `tile`, or beside the one the user is in.
    pub(super) fn open_new_pane_beside(&mut self, tile: Option<TileId>, cx: &mut Context<Self>) {
        self.go_to_tile_of_button(tile, cx);
        self.islands_open_new_pane(cx);
    }

    /// The pane whose button was pressed becomes the one the user is in, for what opens comes
    /// beside that.
    fn go_to_tile_of_button(&mut self, tile: Option<TileId>, cx: &mut Context<Self>) {
        if let (Some(tile), Some(stage)) = (tile, self.islands.stage.clone()) {
            stage.update(cx, |stage, cx| stage.act(Action::FocusTile(tile), cx));
            self.islands_reconcile(cx);
        }
    }

    /// Shows the menu under `button`, which is `tile`'s own or its three dots.
    pub(super) fn show_new_pane_menu(
        &mut self,
        tile: Option<TileId>,
        button: Option<Bounds<Pixels>>,
        press: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(button), Some(stage)) = (button, self.islands.stage.clone()) else {
            return;
        };
        let items = json!(self.new_pane_menu_rows(tile));
        self.islands.new_pane_menu = Some(tile);
        let stage = stage.read(cx);
        let room = Bounds::new(stage.origin, stage.size);
        let mut opener = SidebarMenuOpener::below(button)
            .from_button(button)
            .toggled_by(trigger(tile), press);
        if tile.is_some() {
            opener.align = SidebarMenuAlign::Right;
        }
        Self::show_native_menu_in_region(&items, opener, room, window, cx);
    }

    /// Brings the open menu up to date where it stands, after a view was pinned or turned off.
    pub(crate) fn refresh_new_pane_menu(&mut self, cx: &mut Context<Self>) {
        let Some(tile) = self.islands.new_pane_menu else {
            return;
        };
        let menu = self.native_sidebar.menu.as_ref();
        if menu.is_some_and(|menu| menu.opened_by(&trigger(tile))) {
            let rows = self.new_pane_menu_rows(tile);
            self.replace_native_sidebar_menu_rows(rows, cx);
        } else {
            self.islands.new_pane_menu = None;
        }
    }

    /// What the menu's own keys and the pin or x of a row do. Returns whether `command` was that.
    pub(super) fn run_new_pane_menu_part(
        &mut self,
        command: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let view = command["view"].as_str().and_then(TitlebarMode::from_slug);
        match (command["do"].as_str(), view) {
            (Some("pinView"), Some(view)) => {
                self.set_view_pinned(view, command["pinned"] == true, cx);
            }
            (Some("viewOff"), Some(view)) => self.turn_view_off(view, cx),
            _ => return false,
        }
        true
    }

    fn set_view_pinned(&mut self, view: TitlebarMode, pinned: bool, cx: &mut Context<Self>) {
        set_view_pinned_in_settings(view, pinned);
        self.refresh_new_pane_menu(cx);
        cx.notify();
    }

    fn new_pane_menu_rows(&mut self, tile: Option<TileId>) -> Vec<Value> {
        // What a project offers is asked for the strip's, as the picker does.
        let mut rows = self.in_view_scope(Some(&Default::default()), |app| {
            let choices = app.pane_choices().into_iter();
            let rows = choices.map(|view| app.new_pane_menu_row(view, tile.map(|tile| tile.0)));
            rows.collect::<Vec<_>>()
        });
        rows.push(json!({ "separator": true }));
        if tile.is_some() {
            let slot = HeaderSlot::NewPane;
            let pinned = self.header_slot_pinned(slot);
            rows.push(json!({
                // Every other row has a pin of its own, so this one says whose it is.
                "label": if pinned { "Unpin New pane" } else { "Pin New pane" },
                "icon": if pinned { "pin-outline" } else { "pin-filled" },
                "command": pin_command(slot, !pinned),
            }));
        }
        // As Extensions ends the rail's ⋯ (sidebar_rail/menu.rs).
        rows.push(json!({
            "label": "Views",
            "icon": "layout-grid",
            "command": { "type": TYPE, "do": "views" },
        }));
        // No letters, as in the rail's ⋯: a pin and an x stand at the end of each row.
        for row in &mut rows {
            row["noLetters"] = true.into();
        }
        rows
    }

    /// The installed extension a view is of.
    fn pane_choice_extension(&self, mode: TitlebarMode) -> Option<&GpuiInstalledExtension> {
        match mode {
            TitlebarMode::Extension(id) if mode.is_addon_view() => {
                self.extensions_snapshot.installed.get(id.as_str())
            }
            _ => None,
        }
    }

    fn new_pane_menu_row(&self, view: TitlebarModeSwitcherItem, tile: Option<u64>) -> Value {
        let mode = view.mode;
        let mut row = json!({
            "label": pane_choice_label(mode).as_ref(),
            "command": {
                "type": TYPE,
                "do": "newPane",
                "island": tile,
                "mode": mode.element_slug(),
            },
            "disabled": !view.is_available,
        });
        // The button that is all there is in an empty window has no bar.
        if let Some(tile) = tile {
            let pinned = view_pinned(mode);
            let label = header_pin_label(pinned, false);
            row["secondary"] = json!({
                "icon": if pinned { "pin-filled" } else { "pin-outline" },
                "label": "",
                "ariaLabel": label,
                "tooltip": label,
                // What is pinned can be seen without the pointer.
                "hoverOnly": !pinned,
                "command": pin_view_command(mode, tile, !pinned),
            });
        }
        if ViewSwitch::of(mode).is_some() {
            let view = mode.element_slug();
            row["turnOff"] = json!({
                "hint": view_turn_off_hint(mode),
                "command": { "type": TYPE, "do": "viewOff", "view": view },
            });
        }
        if let Some(reason) = view.disabled_reason {
            // Why it is greyed out, as the picker's card says it.
            row["detail"] = reason.into();
            row["twoLineRow"] = true.into();
            row["saysWhy"] = true.into();
        }
        let extension = self.pane_choice_extension(mode);
        put_icon(
            &mut row,
            mode,
            extension.map(|extension| &extension.icon_image),
        );
        row
    }

    /// A row of the menu was picked: its pane opens beside the one whose button it was, or in that
    /// one while it is still empty.
    pub(super) fn run_new_pane_menu(
        &mut self,
        command: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_tile_of_button(command["island"].as_u64().map(TileId), cx);
        let Some(mode) = command["mode"].as_str() else {
            return self.islands_open_new_pane(cx);
        };
        if let Some(pane) = self.focused_island_picker()
            && let Some(mode) = TitlebarMode::from_slug(mode)
        {
            return self.open_view_card(Some(pane.0), mode, window, cx);
        }
        match TitlebarMode::from_slug(mode) {
            Some(TitlebarMode::Agents) => self.gx_store_start_flow_chat(cx),
            // A new one, as in an empty pane; a view that is open already comes to the front.
            Some(TitlebarMode::Terminal) => self.islands_new_terminal(cx),
            // Of the strip's project, as in an empty pane: the page beside it may be of another.
            Some(TitlebarMode::Browser) => {
                let project = self.view_project_id().map(str::to_string);
                self.islands_new_page(project, cx);
            }
            Some(mode) => _ = self.islands_show_view(mode, cx),
            None => {}
        }
    }
}
