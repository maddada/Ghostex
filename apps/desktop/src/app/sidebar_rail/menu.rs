//! The rail's ⋯ menu and the commands its rows, pins and the rail's own right-click menu send.
//! The menu is the sidebar's context menu (native_sidebar/menus.rs), so it looks and behaves like
//! every other menu and works in the web build too.

use gpui::{Bounds, Pixels, Window};
use serde_json::{Value, json};

use ghostex_gx_core::custom_links::CUSTOM_LINK_COMMAND_TYPE;
use ghostex_gx_core::sidebar_rail::{
    RAIL_COMMAND_TYPE, RAIL_ITEMS, RAIL_KEPT_SETTINGS_KEY, RAIL_MENU_GROUPS, RAIL_MENU_PANELS,
    RailItem, RailKept, RailLayout, RailSection, is_rail_foot_item, is_rail_separator_key,
    rail_extension_pin_id, rail_extension_pin_key, rail_item, rail_layout, rail_link_pin_id,
};

use super::model::{RailDropTarget, sidebar_rail_kept};
use crate::GhostexGpuiApp;

/// The host command type every rail menu row carries.
const SIDEBAR_RAIL_COMMAND_TYPE: &str = RAIL_COMMAND_TYPE;

/// A row's pin (filled while pinned; an unpinned row's shows on hover, "Pin to rail").
fn pin_button(key: &str, pinned: bool) -> Value {
    json!({
        "icon": if pinned { "pin-filled" } else { "pin-outline" },
        "label": "",
        "ariaLabel": if pinned { "Unpin from rail" } else { "Pin to rail" },
        "tooltip": if pinned { "Unpin from rail" } else { "Pin to rail" },
        "hoverOnly": !pinned,
        "command": {
            "type": SIDEBAR_RAIL_COMMAND_TYPE,
            "op": "pin",
            "key": key,
            "pinned": !pinned,
        },
    })
}

/// The menu icon name (titlebar/<name>.svg, native_sidebar/menus.rs) of item `key`, or its agent
/// logo for the logos.
fn menu_icon(key: &str) -> (&'static str, Option<&'static str>) {
    match key {
        "hermes" | "hermesWeb" => ("robot", Some("hermes-agent")),
        "claude" => ("robot", Some("claude")),
        "grok" => ("robot", Some("grok-build")),
        "codexWeb" => ("robot", Some("codex")),
        _ => {
            let path = super::rail_item_icon(key);
            let name = path
                .strip_prefix("titlebar/")
                .and_then(|name| name.strip_suffix(".svg"))
                .unwrap_or("dots");
            (name, None)
        }
    }
}

/// The name and icon of `item` as a menu row.
pub(super) fn item_face_row(item: RailItem) -> Value {
    let (icon, agent_icon) = menu_icon(item.key);
    let mut row = json!({ "label": item.label, "icon": icon });
    // The agents' coloured logos, as the agent launcher draws them.
    if let Some(agent_icon) = agent_icon {
        row["agentIcon"] = json!(agent_icon);
        if let Some(logo) = ghostex_gx_core::colored_agent_logo(agent_icon) {
            row["imageDataUrl"] = json!(logo);
            // The logo stands in for the glyph; a row draws both when it has both.
            if let Some(row) = row.as_object_mut() {
                row.remove("icon");
            }
        }
    }
    row
}

fn command(op: &str, key: &str) -> Value {
    json!({ "type": SIDEBAR_RAIL_COMMAND_TYPE, "op": op, "key": key })
}

fn section_name(section: RailSection) -> &'static str {
    match section {
        RailSection::Top => "top",
        RailSection::Bottom => "bottom",
    }
}

fn section_from_command(command: &Value) -> RailSection {
    match command.get("section").and_then(Value::as_str) {
        Some("bottom") => RailSection::Bottom,
        _ => RailSection::Top,
    }
}

fn add_separator_row(label: &str, section: RailSection) -> Value {
    json!({
        "label": label,
        "icon": "plus",
        "command": {
            "type": SIDEBAR_RAIL_COMMAND_TYPE,
            "op": "addSeparator",
            "section": section_name(section),
        },
        "checked": false,
        "disabled": false,
    })
}

/// The row that tucks an icon away behind the rail's arrow, or keeps it in view (CDXC:Sidebar
/// 2026-12-22 on gx-core `RAIL_KEPT_SETTINGS_KEY`).
fn keep_row(key: &str, kept: bool) -> Value {
    json!({
        "label": if kept { "Tuck away" } else { "Keep in rail" },
        "icon": if kept { "chevron-down" } else { "chevron-up" },
        "command": command(if kept { "tuck" } else { "keep" }, key),
        "checked": false,
        "disabled": false,
    })
}

/// A section's label.
fn heading_row(label: &str) -> Value {
    json!({ "label": label, "heading": true, "checked": false, "disabled": false })
}

fn add_link_row() -> Value {
    json!({
        "label": "Add link…",
        "icon": "plus",
        "command": { "type": CUSTOM_LINK_COMMAND_TYPE, "op": "add" },
        "checked": false,
        "disabled": false,
    })
}

impl GhostexGpuiApp {
    /// CDXC:Sidebar 2026-12-13 DECISION:
    /// The user marked the Layout heading (and Go to and Links, back since 2026-12-19: gx-core `RAIL_MENU_GROUPS`), Add separator at bottom and Remove separators for removal from ⋯. This supersedes the 2026-11-26 bulk removal row. Keep adding at either end from the background menu.
    pub(crate) fn sidebar_rail_more_menu(&self, cx: &gpui::App) -> Value {
        let layout = sidebar_rail_layout_now();
        let mut rows = Vec::new();
        // Theme first, the adding rows last under a line (CDXC:Sidebar 2026-12-19 on gx-core
        // `RAIL_MENU_GROUPS`).
        for group in RAIL_MENU_GROUPS {
            self.push_sidebar_rail_menu_group(&mut rows, group, &layout, cx);
            if group == "General" {
                self.push_sidebar_rail_panel_rows(&mut rows);
            }
        }
        self.push_sidebar_rail_extension_rows(&mut rows, &layout);
        #[cfg(not(ghostex_web))]
        {
            let links: Vec<Value> = crate::app::custom_links::custom_link_menu_rows_now()
                .into_iter()
                .filter_map(|row| with_link_pin(row, &layout))
                .map(|row| {
                    let key = row["rowMenu"]["key"].as_str().unwrap_or_default();
                    let key = ghostex_gx_core::sidebar_rail::rail_link_pin_key(key);
                    self.with_rail_turn_off(row, &key)
                })
                .collect();
            if !links.is_empty() {
                rows.push(heading_row("Links"));
                rows.extend(links);
            }
            if !rows.is_empty() {
                rows.push(json!({ "separator": true }));
            }
            rows.push(heading_row("Add"));
            rows.push(add_link_row());
            rows.push(add_separator_row("Add separator", RailSection::Top));
            // CDXC:Sidebar 2026-12-27 DECISION:
            // User, on the "Turned off (2)" row that listed what the x had turned off: "we don't need "turned off" here it's actually there in settings -> extensions so the button should be "Extensions" which takes you to extensions to enable it". The row under Tools that opens the panel of installed extensions is called Installed extensions since, so no two rows have one name.
            rows.push(json!({ "separator": true }));
            rows.push(json!({
                "label": "Extensions",
                "icon": "puzzle",
                "command": { "type": SIDEBAR_RAIL_COMMAND_TYPE, "op": "extensions" },
                "checked": false,
                "disabled": false,
            }));
        }
        // No letters here (CDXC:ContextMenus 2026-12-27 on `SidebarMenuPanel::letters`).
        for row in &mut rows {
            row["noLetters"] = json!(true);
        }
        Value::Array(rows)
    }

    /// The app's panels (gx-core `RAIL_MENU_PANELS`), each while its Settings switch and the
    /// project offer it (titlebar/menu_panels.rs). None in the web build, which has no panels.
    fn push_sidebar_rail_panel_rows(&self, rows: &mut Vec<Value>) {
        let offered: Vec<_> = RAIL_MENU_PANELS
            .into_iter()
            .filter(|(_, _, panel)| self.sidebar_menu_panel_offered(panel))
            // With nothing installed its panel only leads to Settings, as the menu's last row does.
            .filter(|(_, _, panel)| {
                *panel != ghostex_gx_core::MENU_PANEL_EXTENSIONS
                    || !self.extensions_snapshot.installed.is_empty()
            })
            .collect();
        if offered.is_empty() {
            return;
        }
        rows.push(heading_row("Tools"));
        for (label, icon, panel) in offered {
            let row = json!({
                "label": label,
                "icon": icon,
                "command": command("panel", panel),
                "checked": false,
                "disabled": false,
            });
            #[cfg(not(ghostex_web))]
            let row = self.with_rail_turn_off(
                row,
                &ghostex_gx_core::sidebar_rail_off::rail_panel_key(panel),
            );
            rows.push(row);
        }
    }

    /// One ⋯ menu group: its heading and every item of it that applies here, each with its pin
    /// (none in the web build, which cannot save pins). Nothing when no item applies.
    fn push_sidebar_rail_menu_group(
        &self,
        rows: &mut Vec<Value>,
        group: &str,
        layout: &RailLayout,
        cx: &gpui::App,
    ) {
        // CDXC:Sidebar 2026-11-25 DECISION:
        // User: "if i pin something pls hide it from inside the 3 dots menu for pinned items (hide the header if all are pinned please)". ⋯ lists only what is not on the rail: a pinned item (Settings, Theme and links too) leaves it, and a heading goes when every item under it is pinned. Unpinning, from the icon's right-click menu, puts the row back. An item pinned but not drawn on the rail stays listed, so it can still be reached and unpinned (Main Hub while the Unified sidebar shows its row, `sidebar_rail_main_hub_in_sidebar`). Supersedes the filled pin on pinned rows.
        let main_hub_in_sidebar = self.sidebar_rail_main_hub_in_sidebar();
        // Storage is listed, pinned or not, until it is installed (CDXC:Storage 2026-12-19 on
        // gx-core `RAIL_ITEMS`). Not while its page is open: the row would close it.
        let install_storage = crate::app::native_storage::storage_to_install_here(cx)
            && !self.sidebar_rail_item_state("storage", cx).showing;
        let items: Vec<_> = RAIL_ITEMS
            .iter()
            // The gear is always on the rail (CDXC:Sidebar 2026-12-27 on gx-core `RAIL_FOOT_ITEM`).
            .filter(|item| item.group == group && !is_rail_foot_item(item.key))
            .filter(|item| {
                !layout.contains(item.key)
                    || (item.key == "mainHub" && main_hub_in_sidebar)
                    || (item.key == "storage" && install_storage)
            })
            .filter(|item| {
                self.sidebar_rail_item_state(item.key, cx).available
                    || (item.key == "storage" && install_storage && !super::rail_item_off(item.key))
            })
            .collect();
        if items.is_empty() {
            return;
        }
        rows.push(heading_row(group));
        for item in items {
            let pinned = layout.contains(item.key);
            let mut row = item_face_row(*item);
            row["command"] = command("run", item.key);
            row["checked"] = json!(false);
            row["disabled"] = json!(false);
            row["secondary"] = pin_button(item.key, pinned);
            let to_install = item.key == "storage" && install_storage;
            if to_install {
                // The shared menu draws a suffix as given, so it is translated here.
                row["suffix"] = json!(ghostex_i18n::tr("Install"));
            }
            if cfg!(ghostex_web) || to_install {
                if let Some(row) = row.as_object_mut() {
                    row.remove("secondary");
                }
            }
            #[cfg(not(ghostex_web))]
            let row = self.with_rail_turn_off(row, item.key);
            rows.push(row);
        }
    }

    /// The Extensions group of ⋯: every enabled app-wide extension with a side panel view that is
    /// not on the rail, under its own heading, each with its pin (CDXC:Sidebar 2026-12-10 on gx-core
    /// `RAIL_EXTENSION_PIN_PREFIX`). Nothing when there is none.
    fn push_sidebar_rail_extension_rows(&self, rows: &mut Vec<Value>, layout: &RailLayout) {
        let views: Vec<_> = self
            .sidebar_rail_extension_views()
            .into_iter()
            .filter(|view| !layout.contains(&rail_extension_pin_key(&view.id)))
            .collect();
        #[cfg(not(ghostex_web))]
        let views: Vec<_> = views
            .into_iter()
            .filter(|view| self.rail_extension_on(&view.id, true))
            .collect();
        if views.is_empty() {
            return;
        }
        rows.push(heading_row("Extensions"));
        for view in views {
            let key = rail_extension_pin_key(&view.id);
            let mut row = json!({
                "label": view.title,
                "icon": "puzzle",
                "command": command("run", &key),
                "checked": false,
                "disabled": false,
                "secondary": pin_button(&key, false),
            });
            // The extension's own icon stands in for the glyph, as an agent's logo does.
            if let Some(image) = &view.image {
                row["imageDataUrl"] =
                    json!(crate::app::native_sidebar::images::svg_data_url(image));
                if let Some(row) = row.as_object_mut() {
                    row.remove("icon");
                }
            }
            #[cfg(not(ghostex_web))]
            let row = self.with_rail_turn_off(row, &key);
            rows.push(row);
        }
    }

    /// The right-click menu on empty space in the rail (or on ⋯): lets the user add a separator
    /// to either the top or bottom group, or add a custom link.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn sidebar_rail_background_menu(&self, section: RailSection) -> Value {
        let mut rows = match section {
            RailSection::Top => vec![
                add_separator_row("Add separator", RailSection::Top),
                add_separator_row("Add separator at bottom", RailSection::Bottom),
            ],
            RailSection::Bottom => vec![
                add_separator_row("Add separator", RailSection::Bottom),
                add_separator_row("Add separator at top", RailSection::Top),
            ],
        };
        rows.push(json!({ "separator": true }));
        rows.push(add_link_row());
        Value::Array(rows)
    }

    /// The right-click menu of a rail entry:
    /// - Every pinned one: Keep in rail or Tuck away.
    /// - A separator: Remove, plus Move to top for a bottom separator.
    /// - A pinned link: Edit…, Change icon…, Add separator, Unpin from rail.
    /// - A pinned built-in rail item or extension view: Add separator, Unpin from rail.
    /// - The Settings gear, which is always there: no menu.
    /// - A temporary (unpinned) rail item: Pin to rail, Pin to bottom.
    pub(crate) fn sidebar_rail_item_menu(&self, key: &str) -> Value {
        let layout = sidebar_rail_layout_now();
        let pos = layout.position(key);
        let keep = keep_row(key, sidebar_rail_kept(&layout).contains(key));
        if is_rail_foot_item(key) {
            return json!([]);
        }
        if is_rail_separator_key(key) {
            let mut rows = vec![keep];
            // CDXC:Sidebar 2026-12-13 DECISION:
            // The user marked Move up, Move down, Move to bottom and Add separator. Keep the unmarked Move to top on bottom separators and leave drag reordering available throughout the rail.
            if matches!(pos, Some((RailSection::Bottom, _))) {
                rows.push(json!({
                    "label": "Move to top",
                    "icon": "chevron-up",
                    "command": command("moveToTop", key),
                    "checked": false,
                    "disabled": false,
                }));
            }
            rows.push(json!({ "separator": true }));
            // Asks "Are you sure?" in its own row (gx-core confirm_in_place.rs).
            rows.push(json!({
                "label": "Remove",
                "icon": "trash",
                "danger": true,
                "confirm": true,
                "command": {
                    "type": SIDEBAR_RAIL_COMMAND_TYPE,
                    "op": "pin",
                    "key": key,
                    "pinned": false,
                },
                "checked": false,
                "disabled": false,
            }));
            return Value::Array(rows);
        }
        let mut rows = Vec::new();
        #[cfg(not(ghostex_web))]
        if key == crate::app::hey_ghostex::rail::RAIL_KEY {
            rows = crate::app::hey_ghostex::rail::menu_rows();
        }
        if let Some(id) = rail_link_pin_id(key) {
            rows.push(json!({
                "label": "Edit…",
                "icon": "pencil",
                "command": { "type": CUSTOM_LINK_COMMAND_TYPE, "op": "edit", "id": id },
                "checked": false,
                "disabled": false,
            }));
            rows.push(json!({
                "label": "Change icon…",
                "icon": "sparkles",
                "command": { "type": CUSTOM_LINK_COMMAND_TYPE, "op": "changeIcon", "id": id },
                "checked": false,
                "disabled": false,
            }));
            rows.push(json!({ "separator": true }));
        }
        if pos.is_some() {
            rows.push(keep);
            // CDXC:Sidebar 2026-11-26 DECISION:
            // User (screenshot of a pinned icon's right-click menu): remove Move up, Move down
            // and Move to bottom, keep Add separator; then "Remove from links too". A pinned
            // item's or link's menu has no Move rows (a link keeps Edit… and Change icon…):
            // dragging reorders it.
            rows.push(json!({
                "label": "Add separator",
                "icon": "plus",
                "command": command("addSeparator", key),
                "checked": false,
                "disabled": false,
            }));
            rows.push(json!({ "separator": true }));
            rows.push(json!({
                "label": "Unpin from rail",
                "icon": "pin-outline",
                "command": {
                    "type": SIDEBAR_RAIL_COMMAND_TYPE,
                    "op": "pin",
                    "key": key,
                    "pinned": false,
                },
                "checked": false,
                "disabled": false,
            }));
        } else {
            rows.push(json!({
                "label": "Pin to rail",
                "icon": "pin-filled",
                "command": {
                    "type": SIDEBAR_RAIL_COMMAND_TYPE,
                    "op": "pin",
                    "key": key,
                    "pinned": true,
                    "section": "top",
                },
                "checked": false,
                "disabled": false,
            }));
            rows.push(json!({
                "label": "Pin to bottom",
                "icon": "pin-filled",
                "command": {
                    "type": SIDEBAR_RAIL_COMMAND_TYPE,
                    "op": "pin",
                    "key": key,
                    "pinned": true,
                    "section": "bottom",
                },
                "checked": false,
                "disabled": false,
            }));
        }
        Value::Array(rows)
    }

    /// Opens the ⋯ menu beside its button.
    pub(crate) fn open_sidebar_rail_more_menu(
        &mut self,
        bounds: Option<Bounds<Pixels>>,
        event: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let menu = self.sidebar_rail_more_menu(cx);
        // CDXC:Sidebar 2026-11-21 DECISION:
        // User: "Open the ⋯ menu right next to the rail (a small gap like other popovers), not
        // about 40px away." It opened as a right-click's menu does, centred across the sidebar,
        // so it hangs beside ⋯ now, the sidebar menus' 3pt from it, its first row level with it.
        let button = bounds.unwrap_or_else(|| Bounds {
            origin: event.position(),
            size: Default::default(),
        });
        let press = crate::app::native_sidebar::menus::press_position(event);
        Self::show_native_rail_menu(&menu, button, Some(("rail-more".into(), press)), window, cx);
    }

    /// A rail menu row's command. Returns whether it was one.
    pub(crate) fn run_sidebar_rail_command(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if command.get("type").and_then(Value::as_str) != Some(SIDEBAR_RAIL_COMMAND_TYPE) {
            return false;
        }
        let op = command.get("op").and_then(Value::as_str);
        // Adding a separator works either after a specific pinned `key` (right-click on an item)
        // or at the end of a `section` (from the ⋯ menu or right-clicking empty rail space).
        if op == Some("addSeparator") {
            let layout = sidebar_rail_layout_now();
            let sep_key = layout.next_separator_key();
            let kept = sidebar_rail_kept(&layout);
            // It joins the icon it is added below, or the ones on screen: the opened ones from ⋯
            // behind the arrow, else the ones that stay in view.
            let (next, in_view) = match command.get("key").and_then(Value::as_str) {
                Some(after_key) if layout.contains(after_key) => (
                    layout.insert_after(after_key, &sep_key),
                    kept.contains(after_key),
                ),
                _ => {
                    let section = section_from_command(command);
                    let in_view = !self.sidebar_rail.fold.open;
                    let index = layout.end_index(section, &kept, in_view);
                    (layout.moved_in_section(&sep_key, section, index), in_view)
                }
            };
            self.save_sidebar_rail(&next, &kept.with(&sep_key, in_view), cx);
            self.dismiss_native_sidebar_menu(cx);
            return true;
        }
        if op == Some("removeSeparators") {
            let layout = sidebar_rail_layout_now();
            let next = layout
                .all()
                .iter()
                .filter(|key| is_rail_separator_key(key))
                .fold(layout.clone(), |next, key| next.without(key));
            if next != layout {
                self.save_sidebar_rail_layout(&next, cx);
            }
            self.dismiss_native_sidebar_menu(cx);
            return true;
        }
        // The menu of Toggle sidebar (closed.rs).
        #[cfg(not(ghostex_web))]
        if op == Some("whenClosed") {
            if let Some(choice) = command.get("choice").and_then(Value::as_str) {
                self.set_sidebar_when_closed(choice, cx);
            }
            self.dismiss_native_sidebar_menu(cx);
            return true;
        }
        // A row's x (off.rs).
        #[cfg(not(ghostex_web))]
        if op == Some("turnOff") {
            if let Some(key) = command.get("key").and_then(Value::as_str) {
                self.turn_rail_entry_off(key, cx);
            }
            return true;
        }
        // The menu's last row: Settings > Extensions, at what is turned off when something is.
        #[cfg(not(ghostex_web))]
        if op == Some("extensions") {
            self.dismiss_native_sidebar_menu(cx);
            self.sidebar_rail_picked(cx);
            let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
            let some_off =
                !ghostex_gx_core::sidebar_rail_off::rail_off_keys(settings.object()).is_empty();
            self.defer_in_main_window(cx, move |app, window, cx| {
                if some_off {
                    app.open_gpui_settings_header_buttons(Some(window), cx);
                } else {
                    app.open_gpui_settings_extensions_page(Some(window), cx);
                }
            });
            return true;
        }
        // One of the app's panels, beside ⋯ (`push_sidebar_rail_panel_rows`).
        if op == Some("panel") {
            if let Some(panel) = command.get("key").and_then(Value::as_str) {
                let panel = panel.to_string();
                self.dismiss_native_sidebar_menu(cx);
                self.sidebar_rail_picked(cx);
                self.defer_in_main_window(cx, move |app, window, cx| {
                    app.open_rail_menu_panel(&panel, window, cx);
                });
            }
            return true;
        }
        // A rail item, a pinned link (`link:<id>`), an extension's view (`ext:<id>`), a separator
        // (`sep:<id>`).
        let Some(key) = command
            .get("key")
            .and_then(Value::as_str)
            .filter(|key| {
                rail_item(key).is_some()
                    || rail_link_pin_id(key).is_some()
                    || rail_extension_pin_id(key).is_some()
                    || is_rail_separator_key(key)
            })
            .map(str::to_string)
        else {
            return true;
        };
        match op {
            Some("run") => {
                self.dismiss_native_sidebar_menu(cx);
                self.sidebar_rail_picked(cx);
                self.defer_in_main_window(cx, move |app, window, cx| {
                    if let Some(item) = rail_item(&key) {
                        app.run_sidebar_rail_item(item.key, None, window, cx);
                    } else if let Some(id) = rail_link_pin_id(&key) {
                        app.run_sidebar_rail_link(id, window, cx);
                    } else if let Some(id) = rail_extension_pin_id(&key) {
                        app.run_sidebar_rail_extension(id, window, cx);
                    }
                });
            }
            Some("pin") => {
                let pinned = command.get("pinned").and_then(Value::as_bool) == Some(true);
                let section = section_from_command(command);
                let layout = sidebar_rail_layout_now();
                let next = layout.with_pin(&key, section, pinned);
                #[cfg(not(ghostex_web))]
                if !pinned && is_rail_separator_key(&key) {
                    self.show_rail_pin_undo("Separator removed", &key, &layout, cx);
                }
                let mut kept = sidebar_rail_kept(&layout);
                // A new pin starts behind the arrow, whatever an earlier pin of it was. A removed
                // separator's key is used again for a new one.
                if is_rail_separator_key(&key) || !layout.contains(&key) {
                    kept = kept.with(&key, false);
                }
                self.save_sidebar_rail(&next, &kept, cx);
                // From the ⋯ menu's own hover pin button, refresh its pins in place. From a
                // right-click context menu or a link row's own submenu, close the menu.
                #[cfg(not(ghostex_web))]
                if self.sidebar_rail_more_menu_open() {
                    self.refresh_sidebar_rail_more_menu(cx);
                    return true;
                }
                self.dismiss_native_sidebar_menu(cx);
            }
            Some(op @ ("keep" | "tuck")) => {
                let in_view = op == "keep";
                let layout = sidebar_rail_layout_now();
                let kept = sidebar_rail_kept(&layout);
                self.save_sidebar_rail(
                    &layout.moved_beside_arrow(&key, &kept, in_view),
                    &kept.with(&key, in_view),
                    cx,
                );
                self.dismiss_native_sidebar_menu(cx);
            }
            Some(op @ ("moveUp" | "moveDown")) => {
                let layout = sidebar_rail_layout_now();
                if let Some((section, index)) = layout.position(&key) {
                    let to = if op == "moveUp" {
                        index.saturating_sub(1)
                    } else {
                        index + 1
                    };
                    self.save_sidebar_rail_layout(&layout.moved_in_section(&key, section, to), cx);
                }
                self.dismiss_native_sidebar_menu(cx);
            }
            Some("moveToTop") => {
                let layout = sidebar_rail_layout_now();
                self.save_sidebar_rail_layout(&layout.move_to_section(&key, RailSection::Top), cx);
                self.dismiss_native_sidebar_menu(cx);
            }
            Some("moveToBottom") => {
                let layout = sidebar_rail_layout_now();
                self.save_sidebar_rail_layout(
                    &layout.move_to_section(&key, RailSection::Bottom),
                    cx,
                );
                self.dismiss_native_sidebar_menu(cx);
            }
            _ => {}
        }
        true
    }

    /// The dragged pin `key` dropped at `target` (top or bottom section, before `target.index`).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn move_sidebar_rail_pin(
        &mut self,
        key: &str,
        target: RailDropTarget,
        cx: &mut gpui::Context<Self>,
    ) {
        self.end_sidebar_rail_drag_wait();
        let layout = sidebar_rail_layout_now();
        let moved = layout.dropped(key, target.section, target.index);
        let kept = sidebar_rail_kept(&layout);
        if moved != layout || kept.contains(key) != target.in_view {
            self.save_sidebar_rail(&moved, &kept.with(key, target.in_view), cx);
        }
    }

    /// Saves `layout`, with the icons that stay in view as they are.
    pub(crate) fn save_sidebar_rail_layout(
        &mut self,
        layout: &RailLayout,
        cx: &mut gpui::Context<Self>,
    ) {
        let kept = sidebar_rail_kept(&sidebar_rail_layout_now());
        self.save_sidebar_rail(layout, &kept, cx);
    }

    /// The web build reads this computer's settings but keeps no settings file of its own, so the
    /// page shows the pins without changing them (its ⋯ rows carry no pin).
    #[cfg(ghostex_web)]
    fn save_sidebar_rail(
        &mut self,
        _layout: &RailLayout,
        _kept: &RailKept,
        _cx: &mut gpui::Context<Self>,
    ) {
    }

    /// Both are saved together: until the user chooses, what stays in view follows the pins
    /// (gx-core `rail_kept`), so a change of the pins alone could bring another icon into view.
    #[cfg(not(ghostex_web))]
    pub(crate) fn save_sidebar_rail(
        &mut self,
        layout: &RailLayout,
        kept: &RailKept,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .clone();
        settings.insert(
            ghostex_gx_core::sidebar_rail::RAIL_PINS_SETTINGS_KEY.to_string(),
            layout.to_value(),
        );
        settings.insert(RAIL_KEPT_SETTINGS_KEY.to_string(), kept.to_value());
        if let Err(error) = crate::shared_settings::write_shared_sidebar_settings_object(settings) {
            log::error!("Rail: could not save the pinned icons: {error:?}");
        }
        cx.notify();
    }
}

pub(crate) fn sidebar_rail_layout_now() -> RailLayout {
    rail_layout(crate::shared_settings::shared_sidebar_settings_snapshot().object())
}

/// A link row of the rail's ⋯ menu with its pin, as every rail item has, and Pin to rail / Pin to
/// bottom in its own menu (`rowMenu.pinned`, packages/gx-core/src/custom_links.rs). None for a
/// pinned link: it is on the rail, and leaves ⋯ like any pinned item.
#[cfg(not(ghostex_web))]
fn with_link_pin(mut row: Value, layout: &RailLayout) -> Option<Value> {
    let Some(id) = row["rowMenu"]["key"].as_str().map(str::to_string) else {
        return Some(row);
    };
    let key = ghostex_gx_core::sidebar_rail::rail_link_pin_key(&id);
    if layout.contains(&key) {
        return None;
    }
    row["rowMenu"]["pinned"] = json!(false);
    row["secondary"] = pin_button(&key, false);
    Some(row)
}
