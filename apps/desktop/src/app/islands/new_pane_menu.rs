//! New pane: the button in the bar of every pane (bar_buttons.rs), the one in an empty window, and
//! their menu with what to open.
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! User: "i don't like new pane in the sidebar honestly, i want to just make it a small button on the top right of the chat". Its menu is the one they asked for before ("please also have dropdown for it"): what the empty pane's picker offers (`pane_choices` in render/view_picker.rs), in the user's order, now with the empty pane itself first, for a small button has no arrow of its own. With no pane open there is no bar, so the empty window has the button. Supersedes the same day's row of the sidebar with an arrow at its end.

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Point, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::ElementExt as _;

use ghostex_islands_core::{Action, DragSource, TileId};
use serde_json::{Value, json};

use super::bar::{BUTTON, RADIUS, button_that_says};
use super::menu::TYPE;
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;
use crate::app::helpers::titlebar::mode_switcher::view_shown_at_once;
use crate::app::helpers::{
    HeaderSlot, titlebar_active_text_color, titlebar_button_hover_color, titlebar_icon_color,
    titlebar_svg_icon, titlebar_tooltip, titlebar_tooltip_label,
};
use crate::app::model::{TitlebarMode, TitlebarModeSwitcherItem};
use crate::app::native_sidebar::images::svg_data_url;
use crate::app::native_sidebar::menus::{
    MenuOwner, SidebarMenuAlign, SidebarMenuOpener, press_position, record_menu_owner,
};
use crate::app::render::view_picker::{pane_choice_icon, pane_choice_label};

/// What opens an empty pane without the menu.
const HOTKEY: &str = "toggleViewPanel";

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

    pub(super) fn new_pane_button(&self, tile: TileId, cx: &mut Context<Self>) -> AnyElement {
        let owner = MenuOwner::default();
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
        .on_click(Self::opens_new_pane_menu(Some(tile), owner.clone(), cx))
        .on_prepaint(record_menu_owner(&owner))
        .into_any_element()
    }

    /// The same where there is no pane yet.
    pub(super) fn first_pane_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let owner = MenuOwner::default();
        let slot = HeaderSlot::NewPane;
        let name = SharedString::from(ghostex_i18n::tr(slot.label()).to_string());
        let tip = titlebar_tooltip_label(slot.label(), HOTKEY);
        ground_button("first-pane", slot.icon(), name, self.scale)
            .when(self.picks_new_pane(None), |this| {
                this.bg(titlebar_button_hover_color())
            })
            .tooltip(move |window, cx| titlebar_tooltip(tip.clone(), window, cx))
            .on_click(Self::opens_new_pane_menu(None, owner.clone(), cx))
            .on_prepaint(record_menu_owner(&owner))
            .into_any_element()
    }

    fn opens_new_pane_menu(
        tile: Option<TileId>,
        button: MenuOwner,
        cx: &mut Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
        cx.listener(move |stage, event: &ClickEvent, window, cx| {
            cx.stop_propagation();
            if let Some(tile) = tile {
                stage.put_cards_away(DragSource::Tile(tile), cx);
            }
            let (app, button, press) = (stage.app.clone(), button.get(), press_position(event));
            // What there is to open is asked of the app, which looks at this strip for it.
            window.defer(cx, move |window, cx| {
                let _ = app.update(cx, |app, cx| {
                    app.show_new_pane_menu(tile, button, press, window, cx);
                });
            });
        })
    }
}

impl GhostexGpuiApp {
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

    fn new_pane_menu_rows(&mut self, tile: Option<TileId>) -> Vec<Value> {
        let tile = tile.map(|tile| tile.0);
        let icon = HeaderSlot::NewPane.icon();
        let mut rows = vec![json!({
            "label": "Empty pane",
            "icon": icon.trim_start_matches("titlebar/").trim_end_matches(".svg"),
            "command": { "type": TYPE, "do": "newPane", "island": tile },
        })];
        // What a project offers is asked for the strip's, as the picker does.
        let views = self.in_view_scope(Some(&Default::default()), |app| {
            let choices = app.pane_choices().into_iter();
            let (views, more): (Vec<_>, Vec<_>) =
                choices.partition(|choice| view_shown_at_once(choice.mode));
            let row = |view| app.new_pane_menu_row(view, tile);
            let mut rows: Vec<Value> = views.into_iter().map(row).collect();
            if !more.is_empty() {
                let more: Vec<Value> = more.into_iter().map(row).collect();
                rows.push(json!({
                    "label": "More views",
                    "icon": "dots",
                    "presentation": "beside",
                    "children": more,
                }));
            }
            rows
        });
        if !views.is_empty() {
            rows.push(json!({ "separator": true }));
        }
        rows.extend(views);
        rows
    }

    fn new_pane_menu_row(&self, view: TitlebarModeSwitcherItem, tile: Option<u64>) -> Value {
        let mode = view.mode;
        let does = json!({
            "type": TYPE,
            "do": "newPane",
            "island": tile,
            "mode": mode.element_slug(),
        });
        let mut row = json!({
            "label": pane_choice_label(mode).as_ref(),
            "command": does,
            "disabled": !view.is_available,
        });
        if let Some(reason) = view.disabled_reason {
            // Why it is greyed out, as the picker's card says it.
            row["detail"] = reason.into();
            row["twoLineRow"] = true.into();
            row["saysWhy"] = true.into();
        }
        let installed = &self.extensions_snapshot.installed;
        let extension = match mode {
            TitlebarMode::Extension(id) if mode.is_addon_view() => installed.get(id.as_str()),
            _ => None,
        };
        match extension {
            Some(extension) => row["imageDataUrl"] = svg_data_url(&extension.icon_image).into(),
            None => {
                let icon = pane_choice_icon(mode);
                let icon = icon.strip_prefix("titlebar/").unwrap_or(icon);
                row["icon"] = icon.strip_suffix(".svg").unwrap_or(icon).into();
            }
        }
        row
    }

    /// A row of the menu was picked: its pane opens beside the one whose button it was.
    pub(super) fn run_new_pane_menu(&mut self, command: &Value, cx: &mut Context<Self>) {
        if let (Some(tile), Some(stage)) = (command["island"].as_u64(), self.islands.stage.clone())
        {
            stage.update(cx, |stage, cx| {
                stage.act(Action::FocusTile(TileId(tile)), cx)
            });
            self.islands_reconcile(cx);
        }
        let Some(mode) = command["mode"].as_str() else {
            return self.islands_open_new_pane(cx);
        };
        match TitlebarMode::from_slug(mode) {
            Some(TitlebarMode::Agents) => self.gx_store_start_flow_chat(cx),
            // A new one, as in an empty pane; a view that is open already comes to the front.
            Some(TitlebarMode::Terminal) => self.islands_new_terminal(cx),
            Some(mode) => _ = self.islands_show_view(mode, cx),
            None => {}
        }
    }
}
