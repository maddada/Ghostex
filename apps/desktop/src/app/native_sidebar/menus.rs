mod panels;
mod row_hint;
pub(super) mod space_rows;
mod tools;
mod turn_off;

use super::{
    actions::NativeSidebarAction,
    images, menu_state,
    menu_state::{
        SIDEBAR_MENU_ARM_TIMEOUT, SidebarMenuPanel, SidebarMenuPlacement, SidebarMenuState,
    },
    workspace_tile,
};
use crate::{
    GhostexGpuiApp,
    app::helpers::{
        menu_letters::{
            hotkey_waits_for_pointer, menu_key_cell, menu_key_under_pin, menu_row_key,
            menu_tile_letter, picked_menu_letter, types_a_character,
        },
        *,
    },
};
use ghostex_gx_core::confirm_in_place::{CONFIRMED_IN_PLACE, ConfirmPress};
use gpui::{
    AnyElement, Bounds, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point,
    StatefulInteractiveElement, Styled, Window, deferred, div, px,
};
use gpui_component::Root;
use serde_json::Value;

pub(crate) use super::menu_state::{SidebarMenuAlign, menu_left_at_button};
#[cfg(not(ghostex_web))]
pub(crate) use turn_off::{turn_off_name, turn_off_x};

/// The gap between a sidebar row or button and the menu hung from it.
pub(crate) const SIDEBAR_MENU_OWNER_GAP: f32 = 3.0;

/// The sidebar menu button's trigger id.
pub(crate) const SIDEBAR_MORE_TRIGGER: &str = "sidebar-more";

/// What a sidebar menu hangs from, and the button that toggles it.
pub(crate) struct SidebarMenuOpener {
    /// The row or button the menu opens from; it stays uncovered.
    pub(crate) owner: Bounds<Pixels>,
    /// What the menu lines up with across: the owner, or the button inside it that opened the menu.
    pub(crate) from: Bounds<Pixels>,
    /// Which part of the menu lines up with the same part of `from`.
    pub(crate) align: SidebarMenuAlign,
    /// The gap to the owner, unscaled.
    pub(crate) gap: f32,
    /// A button that opened the menu, by a stable id, so pressing it again closes the menu.
    /// `None` for a menu that a row's right-click opened.
    pub(crate) trigger: Option<String>,
    /// Where the press that opened it went down (`press_position`), to tell the press that
    /// dismissed an open menu from a new one.
    pub(crate) press: Option<Point<Pixels>>,
    /// Makes it a dropdown no taller than this (unscaled), always below the owner, its rows
    /// scrolling inside it.
    pub(crate) max_height: Option<f32>,
}

impl SidebarMenuOpener {
    /// A menu hung `SIDEBAR_MENU_OWNER_GAP` below `owner`, left-aligned with it.
    pub(crate) fn below(owner: Bounds<Pixels>) -> Self {
        Self {
            owner,
            from: owner,
            align: SidebarMenuAlign::Left,
            gap: SIDEBAR_MENU_OWNER_GAP,
            trigger: None,
            press: None,
            max_height: None,
        }
    }

    /// The same, centred on the owner: a row's own menu.
    pub(crate) fn centered(mut self) -> Self {
        self.align = SidebarMenuAlign::Center;
        self.from = self.owner;
        self
    }

    /// The same, lined up with `button`, a button inside the owner: its left edge on the button's,
    /// or its right edge when the button sits in the owner's right half.
    pub(crate) fn from_button(mut self, button: Bounds<Pixels>) -> Self {
        self.align = if button.center().x > self.owner.center().x {
            SidebarMenuAlign::Right
        } else {
            SidebarMenuAlign::Left
        };
        self.from = button;
        self
    }

    /// The same, toggled by the button `trigger`, opened by the press at `press`.
    pub(crate) fn toggled_by(
        mut self,
        trigger: impl Into<String>,
        press: Option<Point<Pixels>>,
    ) -> Self {
        self.trigger = Some(trigger.into());
        self.press = press;
        self
    }

    /// The same, as a dropdown capped at `max_height` (unscaled).
    pub(crate) fn capped(mut self, max_height: f32) -> Self {
        self.max_height = Some(max_height);
        self
    }
}

/// Where a row or button that opens a menu was last painted, for the menu to hang from.
pub(crate) type MenuOwner = std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>;

/// An `on_prepaint` callback that records the element's bounds into `owner`.
pub(crate) fn record_menu_owner(
    owner: &MenuOwner,
) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut gpui::App) + 'static {
    let owner = owner.clone();
    move |bounds, _, _| owner.set(Some(bounds))
}

/// Where the press behind a click went down, `None` for a keyboard click.
pub(crate) fn press_position(event: &gpui::ClickEvent) -> Option<Point<Pixels>> {
    match event {
        gpui::ClickEvent::Mouse(event) => Some(event.down.position),
        gpui::ClickEvent::Touch(event) => Some(event.position),
        gpui::ClickEvent::Keyboard(_) => None,
    }
}

// CDXC:Sidebar 2026-12-21 DECISION: Clicking the button that opened a rail or sidebar
// menu closes it. Match the down position even when the pointer moves before release.
// Keyboard activation has no press and a different button must still open its menu.
fn dismissed_by_same_press(
    dismissed: Option<&(String, Point<Pixels>)>,
    trigger: &str,
    press: Option<Point<Pixels>>,
) -> bool {
    dismissed.is_some_and(|(id, at)| id == trigger && Some(*at) == press)
}

#[test]
fn rail_menu_only_swallows_the_click_that_closed_it() {
    let down = Point::new(px(20.0), px(180.0));
    let dismissed = ("rail:remoteScreen".to_owned(), down);
    let closes = |trigger: &str, press| dismissed_by_same_press(Some(&dismissed), trigger, press);
    assert!(closes("rail:remoteScreen", Some(down)));
    assert!(!closes("rail-more", Some(down)));
    assert!(!closes("rail:remoteScreen", None));
    assert!(!closes("rail:remoteScreen", Some(Point::default())));
    assert!(!dismissed_by_same_press(
        None,
        "rail:remoteScreen",
        Some(down)
    ));
}

/// Writes the shortcut of each row that names one beside it.
pub(super) fn label_menu_hotkeys(items: &mut Value) {
    for row in items.as_array_mut().into_iter().flatten() {
        if row.get("keyLabel").is_none()
            && let Some(hotkey) = row["hotkey"].as_str()
            && let Some(label) = crate::app::hotkeys::gpui_configured_hotkey_label(hotkey)
                .filter(|label| !label.is_empty())
        {
            row["keyLabel"] = Value::from(label);
        }
    }
}

impl GhostexGpuiApp {
    /// Whether this click on the button `trigger` closes the menu it opened, or already did as it
    /// went down at `press`. An empty `trigger` is no button's.
    pub(crate) fn native_sidebar_menu_toggled_shut(
        &mut self,
        trigger: &str,
        press: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let dismissed = self.native_sidebar.menu_dismissed_by_press.take();
        if trigger.is_empty() {
            return false;
        }
        let menu = self.native_sidebar.menu.as_ref();
        if menu.is_some_and(|menu| menu.opened_by(trigger)) {
            self.close_native_sidebar_menu(window, cx);
            return true;
        }
        dismissed_by_same_press(dismissed.as_ref(), trigger, press)
    }

    pub(crate) fn show_native_sidebar_menu(
        items: &Value,
        position: Point<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        Self::show_native_pointer_menu(items, position, scale, None, window, cx);
    }

    pub(crate) fn show_native_pointer_menu(
        items: &Value,
        position: Point<Pixels>,
        scale: f32,
        region: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        Self::open_native_sidebar_menu(
            items,
            position,
            SidebarMenuPlacement::Pointer,
            None,
            None,
            scale,
            region,
            false,
            window,
            cx,
        );
    }

    /// CDXC:Sidebar 2026-12-25 DECISION:
    /// User: "the context menu isn't aligned centered with the item in the sidebar pls fix". A sidebar row's own menu (its right-click, its ⋯ and the hotkey that opens it) is centred on the row, and its submenus on the same middle; it moves only as far as staying inside the sidebar takes. This supersedes the part of the 2026-10-13 rule below that put a right-click's left edge at the pointer. A button with a menu of its own (a tag, the new-agent chevron) still lines up with that button, and a right-click on the list's empty space still opens at the pointer.
    /// CDXC:Sidebar 2026-10-13 DECISION:
    /// User: "make the context menus that appear below the session card not appear aligned to the left always, should be related to where the button that spawned them or the right click that i did is". A menu opened from a sidebar row, such as a session card's tag menu or the project header's new-agent menu, still opens 3px below that row, never covering it, and above it only when there is no room below; the workspace menu likewise opens above its button, 3px away. Across, a button's menu lines up with that button (its right edge on the button's when the button sits in the row's right half), switching sides or shifting to stay inside the sidebar. The sidebar menu button keeps its 2026-09-21 right-aligned drop. This supersedes the 2026-10-11 rule that left-aligned every such menu with its row.
    /// CDXC:Sidebar 2026-10-11 DECISION:
    /// User: clicking the button that opened a menu while it is open closes it, "as should happen for all menus like this in the app". The outside press dismisses the menu first and records the trigger and where the press went down; the click that same press then makes on the trigger (`press_position`) is the closing half and opens nothing. This supersedes the 2026-09-21 250ms rule that did this for the sidebar menu button alone.
    pub(crate) fn show_native_sidebar_menu_from(
        items: &Value,
        opener: SidebarMenuOpener,
        scale: f32,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let placement = SidebarMenuPlacement::Attached {
            owner: opener.owner,
            from: opener.from,
            align: opener.align,
            gap: px(opener.gap * scale),
        };
        let anchor = Point::new(opener.owner.left(), opener.owner.bottom());
        let toggle = opener.trigger.map(|trigger| (trigger, opener.press));
        let max_height = opener.max_height.map(|height| px(height * scale));
        Self::open_native_sidebar_menu(
            items, anchor, placement, toggle, max_height, scale, None, false, window, cx,
        );
    }

    /// A menu of the rail's (app/sidebar_rail/: ⋯, Remote screen, a pinned icon's right-click), hung beside
    /// `button`, `SIDEBAR_MENU_OWNER_GAP` to its right with its first row level with it (left of
    /// it without room on the right), with the whole window to sit in. The rail draws it (`render_native_rail_menu`), not the sidebar, so it
    /// shows whether or not the sidebar is drawn.
    pub(crate) fn show_native_rail_menu(
        items: &Value,
        button: Bounds<Pixels>,
        toggle: Option<(String, Option<Point<Pixels>>)>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let room = Bounds {
            origin: Point::default(),
            size: window.viewport_size(),
        };
        let placement = SidebarMenuPlacement::Beside {
            parent: button,
            row: button,
            room,
            gap: px(SIDEBAR_MENU_OWNER_GAP),
        };
        Self::open_native_sidebar_menu(
            items,
            Point::new(button.left(), button.bottom()),
            placement,
            toggle,
            None,
            1.0,
            Some(room),
            true,
            window,
            cx,
        );
    }

    /// The sidebar's menu (same rows, frosted host and dismissal) hung from a button outside the
    /// sidebar: `region` is the area it must stay inside (the Beads view's side panel menus).
    pub(crate) fn show_native_menu_in_region(
        items: &Value,
        opener: SidebarMenuOpener,
        region: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let placement = SidebarMenuPlacement::Attached {
            owner: opener.owner,
            from: opener.from,
            align: opener.align,
            gap: px(opener.gap),
        };
        let anchor = Point::new(opener.owner.left(), opener.owner.bottom());
        let toggle = opener.trigger.map(|trigger| (trigger, opener.press));
        Self::open_native_sidebar_menu(
            items,
            anchor,
            placement,
            toggle,
            opener.max_height.map(px),
            1.0,
            Some(region),
            false,
            window,
            cx,
        );
    }

    /// CDXC:Sidebar 2026-09-21 DECISION:
    /// User: the sidebar menu drops down from its trigger button rather than opening where the pointer was: its right edge lines up with the button's right edge, and it sits below the button with a gap (4px since 2026-09-25, `HEADER_MENU_TRIGGER_GAP`). Clicking the button again closes it.
    /// The More menu as it opens now: the rows that have another place on screen or are switched off
    /// are left out.
    ///
    /// CDXC:Sidebar 2026-11-11 DECISION:
    /// User (main menu page, Q2502), of a button in the top row beside the menu: the menu has its row only while the sidebar is too narrow for that button. Since 2026-12-30 the button is Collapse All, no longer Add Project (fold_all.rs; `fold_all_in_row` is the top row's own answer, `top_row_fit`). A row that opens one of the app's panels (Ask Ghostex AI; Extensions, Dev servers and Resources moved to the rail's ⋯ on 2026-12-19) is listed only while that panel is offered (its Settings switch: titlebar/menu_panels.rs), as they were in the three-dots menu; the menu itself is built without those switches, so they are asked here, when it opens.
    /// The Commands row carries its hotkey (`commands_shortcut`, as the settings have it now) as
    /// its hint.
    pub(crate) fn native_sidebar_more_menu_now(
        &self,
        items: &Value,
        fold_all_in_row: bool,
        commands_shortcut: Option<&str>,
        cx: &gpui::App,
    ) -> Value {
        let mut items = items.clone();
        label_menu_hotkeys(&mut items);
        if let Some(rows) = items.as_array_mut() {
            if let Some(shortcut) = commands_shortcut.filter(|shortcut| !shortcut.is_empty())
                && let Some(row) = rows.iter_mut().find(|row| {
                    row["command"]["type"] == "sidebarAction"
                        && row["command"]["action"] == ghostex_gx_core::COMMANDS_ACTION
                })
            {
                row["keyLabel"] = Value::from(shortcut);
            }
            // A row the rail reaches (pinned or under its ⋯) is the rail's
            // (CDXC:Sidebar 2026-11-27 DECISION on gx-core `more_menu_row_rail_key`).
            let not_on_rail = |row: &Value| {
                ghostex_gx_core::more_menu_row_rail_key(row).is_none_or(|key| {
                    // A page in a browser has neither page, so it offers no row for them.
                    #[cfg(ghostex_web)]
                    if matches!(key, "agentsHub" | "allAutomations") {
                        return false;
                    }
                    // Turned off from ⋯, it does not come back in this menu.
                    !crate::app::sidebar_rail::rail_item_off(key)
                        && !self.sidebar_rail_item_state(key, cx).available
                })
            };
            rows.retain(not_on_rail);
            // Not while the row at the sidebar's bottom says the same (check_out_flow.rs).
            #[cfg(not(ghostex_web))]
            rows.retain(|row| {
                row["command"]["action"] != ghostex_gx_core::CHECK_OUT_FLOW_ACTION
                    || (self.may_check_out_flow() && super::check_out_flow::hidden())
            });
            let offered = |row: &Value| {
                let message = &row["command"]["message"];
                not_on_rail(row)
                    && (message["type"] != ghostex_gx_core::MENU_PANEL_MESSAGE_TYPE
                        || message["panel"]
                            .as_str()
                            .is_some_and(|panel| self.sidebar_menu_panel_offered(panel)))
            };
            self.settle_collapse_all_menu_row(rows, fold_all_in_row);
            for row in rows.iter_mut() {
                if let Some(children) = row.get_mut("children").and_then(Value::as_array_mut) {
                    let listed = children.len();
                    children.retain(offered);
                    if children.len() != listed {
                        trim_menu_separators(children);
                    }
                }
            }
            // A submenu every row of which is switched off has nothing to open.
            rows.retain(|row| {
                row.get("children")
                    .and_then(Value::as_array)
                    .is_none_or(|children| !children.is_empty())
            });
            trim_menu_separators(rows);
        }
        // CDXC:Sidebar 2026-11-22 DECISION:
        // User: "Don't show links here, only in the 3 dots in the rail." Custom links and Add link…
        // live only in the rail's ⋯ menu (app/sidebar_rail/menu.rs), never in the ☰ main menu.
        items
    }

    pub(crate) fn toggle_native_sidebar_more_menu(
        items: &Value,
        trigger: Bounds<Pixels>,
        press: Point<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        Self::show_native_sidebar_menu_from(
            items,
            SidebarMenuOpener {
                owner: trigger,
                from: trigger,
                align: SidebarMenuAlign::Right,
                gap: crate::app::consts::HEADER_MENU_TRIGGER_GAP,
                trigger: None,
                press: None,
                max_height: None,
            }
            .toggled_by(SIDEBAR_MORE_TRIGGER, Some(press)),
            scale,
            window,
            cx,
        );
    }

    /// A row's right-click menu: hung below the row (`owner`) and centred on it when it was
    /// painted; else where the pointer is.
    pub(crate) fn show_native_sidebar_context_menu(
        items: &Value,
        owner: Option<Bounds<Pixels>>,
        pointer: Point<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        match owner {
            Some(owner) => Self::show_native_sidebar_menu_from(
                items,
                SidebarMenuOpener::below(owner).centered(),
                scale,
                window,
                cx,
            ),
            None => Self::show_native_sidebar_menu(items, pointer, scale, window, cx),
        }
    }

    /// A menu hung below `owner` when it was painted, else where the pointer is: centred on it, a
    /// row's own menu, or lined up with `button`, the button inside the row that has this menu to
    /// itself (or the owner again, when that is a button). `trigger` names the button that toggles
    /// it and the press that opened it.
    pub(crate) fn show_native_sidebar_menu_hung(
        items: &Value,
        owner: Option<Bounds<Pixels>>,
        button: Option<Bounds<Pixels>>,
        trigger: Option<(String, Option<Point<Pixels>>)>,
        fallback: Point<Pixels>,
        scale: f32,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        match owner {
            Some(owner) => {
                let mut opener = SidebarMenuOpener::below(owner);
                opener = match button {
                    Some(button) => opener.from_button(button),
                    None => opener.centered(),
                };
                if let Some((trigger, press)) = trigger {
                    opener = opener.toggled_by(trigger, press);
                }
                Self::show_native_sidebar_menu_from(items, opener, scale, window, cx);
            }
            None => Self::open_native_sidebar_menu(
                items,
                fallback,
                SidebarMenuPlacement::Pointer,
                trigger,
                None,
                scale,
                None,
                false,
                window,
                cx,
            ),
        }
    }

    /// Closes the menu for a press outside it, remembering which button opened it and where the
    /// press went down, so that press's click on the same button does not open it again.
    pub(crate) fn dismiss_native_sidebar_menu_by_press(
        &mut self,
        press: Point<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // The sidebar root and the menu's layer both see one outside press; only the first, which
        // still finds the menu open, records it.
        if let Some(menu) = &self.native_sidebar.menu {
            self.native_sidebar.menu_dismissed_by_press =
                menu.trigger.clone().map(|trigger| (trigger, press));
        }
        self.close_native_sidebar_menu(window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn open_native_sidebar_menu(
        items: &Value,
        position: Point<Pixels>,
        placement: SidebarMenuPlacement,
        toggle: Option<(String, Option<Point<Pixels>>)>,
        max_height: Option<Pixels>,
        scale: f32,
        region: Option<Bounds<Pixels>>,
        rail: bool,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let Some(mut items) = items.as_array().filter(|items| !items.is_empty()).cloned() else {
            return;
        };
        let app = window.root::<Root>().flatten().and_then(|root| {
            root.read(cx)
                .view()
                .clone()
                .downcast::<GhostexGpuiApp>()
                .ok()
        });
        // A menu opened from the floating panel belongs to the same app entity; the panel's own
        // window root is what the lookup above cannot see. Every platform floats now, so this is
        // no longer a macOS-only branch.
        let app = app.or_else(|| {
            window
                .root::<Root>()
                .flatten()
                .and_then(|root| {
                    root.read(cx)
                        .view()
                        .clone()
                        .downcast::<crate::app::floating_reveal::window::FloatingRevealWindow>()
                        .ok()
                })
                .and_then(|view| view.read(cx).app.upgrade())
        });
        let Some(app) = app else {
            return;
        };
        // A button that names no trigger is known by its rows, so its second click closes the menu
        // too (window/menu_press.rs). A right click opens the menu again at the pointer.
        let toggle = toggle.or_else(|| {
            use crate::app::window::menu_press::{left_press, press_position};
            left_press().then(|| {
                let rows = Value::Array(items.clone());
                (format!("rows:{rows}"), press_position())
            })
        });
        let source = window.window_handle();
        cx.defer(move |cx| {
            let _ = source.update(cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    #[cfg(not(ghostex_web))]
                    if app.close_titlebar_popup_of_pressed_button(window, cx) {
                        return;
                    }
                    let (trigger, press) = toggle
                        .as_ref()
                        .map_or(("", None), |(trigger, press)| (trigger.as_str(), *press));
                    if app.native_sidebar_menu_toggled_shut(trigger, press, window, cx) {
                        return;
                    }
                    let previous_focus = window.focused(cx);
                    let focus = cx.focus_handle();
                    focus.focus(window, cx);
                    if items
                        .first()
                        .is_some_and(|item| item["onOpen"]["type"] == "sessionMenu")
                    {
                        app.native_sidebar.next_menu_request += 1;
                        let owner =
                            format!("session-menu:{}", app.native_sidebar.next_menu_request);
                        items[0]["menuOwner"] = Value::String(owner.clone());
                        items[0]["onOpen"]["ownerId"] = Value::String(owner);
                    }
                    let account_panel = items
                        .first()
                        .and_then(|item| item["menuOwner"].as_str())
                        .map(|owner| (owner.to_owned(), 0));
                    let on_open = items.first().and_then(|item| item.get("onOpen")).cloned();
                    let mut panel = SidebarMenuPanel {
                        placement,
                        max_height,
                        ..SidebarMenuPanel::new(items, position).with_requested_search()
                    };
                    panel.whole_rows = panel.button_width().is_some()
                        || toggle
                            .as_ref()
                            .is_some_and(|(trigger, _)| trigger == SIDEBAR_MORE_TRIGGER);
                    let text_system = window.text_system().clone();
                    panel.measure = Some(std::rc::Rc::new(move |text, size| {
                        super::link_chips::ui_text_width(&text_system, text, size)
                    }));
                    app.native_sidebar.menu = Some(SidebarMenuState {
                        window: source,
                        account_panel,
                        panels: vec![panel],
                        focus,
                        previous_focus,
                        trigger: toggle.map(|(trigger, _)| trigger),
                        scale,
                        // CDXC:Tooltips 2026-10-17 DECISION: User (2026-09-15): no tooltip may show while a context menu is open; the suppression is held for as long as the menu is. The one exception, the user's choice on 2026-10-17 ("real tooltip"): the (i) beside New Orchestrator… shows its benefits as a real tooltip while the menu is open, so the suppression is lifted only while the pointer is on that (i) (`set_native_sidebar_menu_info_hover` in agent_launcher_menu.rs). A row's own hint is the other (CDXC:Tooltips 2026-12-26 in menus/row_hint.rs). Every other tooltip stays hidden while a menu is open.
                        tooltips: Some(Root::suppress_tooltips(window, cx)),
                        hinted: None,
                        hovered: None,
                        region,
                        rail,
                        opened_at: web_time::Instant::now(),
                    });
                    app.fit_native_sidebar_menu_tiles();
                    // The page never floats the sidebar, so it has nothing to hold.
                    #[cfg(not(ghostex_web))]
                    if rail {
                        app.hold_sidebar_rail_reveal_for_menu(cx);
                    }
                    #[cfg(not(ghostex_web))]
                    app.gx_store_poll_menu_host(true, cx);
                    if let Some(command) = on_open {
                        app.dispatch_native_sidebar_ui(command, cx);
                    }
                    cx.notify();
                })
            });
        });
    }

    /// Where a submenu may open beside its menu, in the menu's window `window`
    /// (`SidebarMenuPlacement::Beside` says why): the whole window while each panel is drawn in a
    /// frosted host window of its own and in the web page, otherwise the sidebar alone.
    ///
    /// CDXC:ContextMenus 2026-11-14 DECISION:
    /// User (Omarchy audit Q11, "open beside their menu (whole window) whenever no Browser/Files/Kanban page is showing"): where the panels are drawn in the main window (Linux), a submenu has the whole window too while no native page view covers any of it (`Window::native_occlusions`), so Tools, Help and Ghostex open beside the sidebar menu instead of on top of it; with a page showing it keeps to the sidebar as before.
    fn native_sidebar_submenu_room(&self, window: &Window) -> Bounds<Pixels> {
        use crate::app::window::frosted_host::frosted_hosting_active;
        if frosted_hosting_active()
            || cfg!(ghostex_web)
            || (cfg!(target_os = "linux") && window.native_occlusions().is_empty())
        {
            Bounds {
                origin: Point::default(),
                size: window.viewport_size(),
            }
        } else {
            // A menu of another area has that area, which nothing native covers.
            let menu = self.native_sidebar.menu.as_ref();
            menu.and_then(|menu| menu.region)
                .unwrap_or(self.native_sidebar.bounds)
        }
    }

    /// Whether the pointer is on the open menu, where the menu's own window draws it.
    #[cfg(target_os = "macos")]
    pub(crate) fn pointer_on_native_sidebar_menu(&self, cx: &mut gpui::Context<Self>) -> bool {
        let Some(menu) = &self.native_sidebar.menu else {
            return false;
        };
        let pointer = menu
            .window
            .update(cx, |_, window, _| window.mouse_position());
        let area = menu.region.unwrap_or(self.native_sidebar.bounds);
        pointer.is_ok_and(|pointer| {
            menu.panels.iter().enumerate().any(|(index, panel)| {
                let place = panel.bounds(area, menu.scale, index > 0);
                place.contains(&pointer)
            })
        })
    }

    pub(crate) fn dismiss_native_sidebar_menu(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(menu) = self.native_sidebar.menu.take() {
            cx.defer(move |cx| {
                let _ = menu.window.update(cx, |_, window, cx| {
                    if menu.hinted.is_some() {
                        Root::hide_tooltip(window, cx);
                    }
                    if let Some(focus) = menu.previous_focus {
                        focus.focus(window, cx);
                    }
                });
            });
            cx.notify();
        }
    }

    pub(crate) fn close_native_sidebar_menu(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(menu) = self.native_sidebar.menu.take() {
            if menu.hinted.is_some() {
                Root::hide_tooltip(window, cx);
            }
            if let Some(focus) = menu.previous_focus {
                focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    /// CDXC:Sidebar 2026-10-31 DECISION:
    /// User: "click on a button on the right side twice to remove a project", then, of the first version: "should be when i hover on the project, not shown always", "more on the right", "never show [a word], it should always just be a red bg x icon button (same button but with red bg)". A row's `secondary` with `confirm` takes two clicks. It shows only on the row the pointer is over, the row the keyboard is on and an armed row, in the column where other rows have their tick; a ticked row's tick gives way to it there. The first click arms it: the same button in the same place, on a red fill. The second runs it, and the row leaves. It stands down after `SIDEBAR_MENU_ARM_TIMEOUT`, when the pointer leaves the row, when the keyboard moves or the query changes, and when the menu closes. With the keyboard, Right arms and Right again runs; Left or Escape stands it down.
    pub(super) fn activate_native_sidebar_menu_secondary(
        &mut self,
        panel_index: usize,
        item_index: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        let arming = self.native_sidebar.next_menu_request + 1;
        let Some(panel) = self
            .native_sidebar
            .menu
            .as_mut()
            .and_then(|menu| menu.panels.get_mut(panel_index))
        else {
            return;
        };
        let Some(item) = panel.items.get(item_index).cloned() else {
            return;
        };
        let Some(command) = item["secondary"].get("command").cloned() else {
            return;
        };
        match panel.press_confirm_secondary(&item, arming) {
            Some(ConfirmPress::Arm) => {
                self.native_sidebar.next_menu_request = arming;
                self.disarm_native_sidebar_menu_row_later(panel_index, arming, cx);
                cx.notify();
                return;
            }
            Some(ConfirmPress::Ignore) => return,
            Some(ConfirmPress::Run) | None => {}
        }
        panel.drop_confirmed_row(&item);
        self.dispatch_native_sidebar_ui(command, cx);
        cx.notify();
    }

    /// A row's own menu (its `rowMenu`: the Unified filter dropdown's ⋯ and right-click), opened
    /// as a panel beside the row, under it or above it when there is no room, with the dropdown
    /// still open under it. `pointer_x` is a right-click's: the menu's left edge goes there; the ⋯
    /// lines its right edge up with the row's. The ⋯ pressed again closes it.
    fn open_native_sidebar_row_menu(
        &mut self,
        panel_index: usize,
        item_index: usize,
        row: Bounds<Pixels>,
        pointer_x: Option<Pixels>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(row_menu) = self
            .native_sidebar
            .menu
            .as_ref()
            .and_then(|menu| menu.panels.get(panel_index))
            .and_then(|panel| panel.items.get(item_index))
            .and_then(|item| item.get("rowMenu"))
            .cloned()
        else {
            return;
        };
        // A link row's Edit… and Remove (packages/gx-core/src/custom_links.rs), else the Unified
        // filter's rows.
        let items = ghostex_gx_core::custom_links::custom_link_row_menu(&row_menu)
            .or_else(|| self.unified_filter_row_menu(&row_menu))
            .and_then(|items| items.as_array().cloned())
            .filter(|items| !items.is_empty());
        let Some(menu) = self.native_sidebar.menu.as_mut() else {
            return;
        };
        if pointer_x.is_none() && menus_open_beside(&menu.panels, panel_index, item_index) {
            close_child_panel(menu, panel_index, item_index);
            cx.notify();
            return;
        }
        let Some(mut items) = items else {
            return;
        };
        truncate_panels(menu, panel_index + 1);
        let scale = menu.scale;
        let Some(panel) = menu.panels.get_mut(panel_index) else {
            return;
        };
        // A menu without letters opens one without them.
        if panel.items[item_index]["noLetters"] == true {
            for item in &mut items {
                item["noLetters"] = Value::Bool(true);
            }
        }
        panel.child_item = Some(item_index);
        panel.armed = None;
        let from = match pointer_x {
            Some(x) => Bounds {
                origin: Point::new(x, row.top()),
                size: gpui::size(px(0.0), row.size.height),
            },
            None => row,
        };
        let on_open = items.first().and_then(|item| item.get("onOpen")).cloned();
        menu.push_panel(SidebarMenuPanel {
            placement: SidebarMenuPlacement::Attached {
                owner: row,
                from,
                align: if pointer_x.is_none() {
                    SidebarMenuAlign::Right
                } else {
                    SidebarMenuAlign::Left
                },
                gap: px(SIDEBAR_MENU_OWNER_GAP * scale),
            },
            ..SidebarMenuPanel::new(items, Point::new(row.left(), row.bottom()))
        });
        if let Some(command) = on_open {
            self.dispatch_native_sidebar_ui(command, cx);
        }
        cx.notify();
    }

    /// Stands the row armed by `arming` down once `SIDEBAR_MENU_ARM_TIMEOUT` has passed, unless a
    /// later arming took its place.
    fn disarm_native_sidebar_menu_row_later(
        &mut self,
        panel_index: usize,
        arming: u64,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |app, cx| {
            cx.background_executor()
                .timer(SIDEBAR_MENU_ARM_TIMEOUT)
                .await;
            let _ = app.update(cx, |app, cx| {
                app.disarm_native_sidebar_menu_row(panel_index, Some(arming), cx);
            });
        })
        .detach();
    }

    /// Stands an armed row down. `only` keeps a later arming armed, for an earlier one's timer.
    fn disarm_native_sidebar_menu_row(
        &mut self,
        panel_index: usize,
        only: Option<u64>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(panel) = self
            .native_sidebar
            .menu
            .as_mut()
            .and_then(|menu| menu.panels.get_mut(panel_index))
        else {
            return;
        };
        let due = panel
            .armed
            .as_ref()
            .is_some_and(|(_, arming)| only.is_none_or(|only| only == *arming));
        if due {
            panel.armed = None;
            cx.notify();
        }
    }

    /// CDXC:DesignSystem 2026-09-15 DECISION:
    /// User: Switch Account and other submenus must stay open when the pointer crosses another menu item so their contents remain easy to reach. Submenus open on a click here, never on hover, so passing over another row leaves them open.
    /// CDXC:ContextMenus 2026-09-19 DECISION:
    /// User: "please do the same for all context menus that have sub menus in the gpui app. when i
    /// click on the menu item that opens the sub menu again then close the sub menu if it's open.
    /// example in the sidebar's context menu there's a few like park and tag etc". Every sidebar
    /// menu, submenu, and flyout goes through this one activation, so the toggle lives here rather
    /// than in the per-menu builders. `toggle` is set by pointer clicks only: the keyboard's
    /// Enter/Space/Right must keep opening a submenu, and Left keeps closing it, so those callers
    /// pass `false` and a repeated Right leaves the open submenu alone. `child_item` records which
    /// row owns the panel stacked above, because `selected` also moves with the arrow keys and
    /// cannot say whether a submenu is open.
    pub(super) fn activate_native_sidebar_menu_item(
        &mut self,
        panel_index: usize,
        item_index: usize,
        row_bounds: Bounds<Pixels>,
        toggle: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // A row clicked in the frosted host window acts in the window the menu belongs to: its
        // actions open dialogs and move focus there, not in the host.
        if let Some(source) = self.native_sidebar.menu.as_ref().map(|menu| menu.window)
            && source != window.window_handle()
        {
            let app = cx.entity();
            cx.defer(move |cx| {
                let _ = source.update(cx, |_, window, cx| {
                    app.update(cx, |app, cx| {
                        app.activate_native_sidebar_menu_item(
                            panel_index,
                            item_index,
                            row_bounds,
                            toggle,
                            window,
                            cx,
                        );
                    });
                });
            });
            return;
        }
        let custom = self
            .native_sidebar
            .menu
            .as_ref()
            .and_then(|menu| menu.panels.get(panel_index)?.items.get(item_index))
            .filter(|item| item["custom"] == true)
            .map(|item| item["command"].clone());
        if let Some(command) = custom {
            self.open_native_sidebar_snooze_picker(panel_index, command, window, cx);
            return;
        }
        let menu = self.native_sidebar.menu.as_ref();
        let sidebar = menu
            .and_then(|menu| menu.region)
            .unwrap_or(self.native_sidebar.bounds);
        let submenu_room = self.native_sidebar_submenu_room(window);
        let arming = self.native_sidebar.next_menu_request + 1;
        let Some(menu) = self.native_sidebar.menu.as_mut() else {
            return;
        };
        let scale = menu.scale;
        let child_open = menu.panels.len() > panel_index + 1;
        let Some(panel) = menu.panels.get_mut(panel_index) else {
            return;
        };
        let Some(item) = panel.items.get(item_index).cloned() else {
            return;
        };
        if item["disabled"] == true || item["heading"] == true {
            return;
        }
        // A row that confirms in place (gx-core confirm_in_place.rs): the first click arms it and
        // the menu stays open; a second under 200 ms counts for nothing. Any other row's click
        // stands an armed row down. With Confirm before closing a session set to Never, a Close
        // row runs on its first press (gx-core `menu_row_asks_first`).
        let asks_first = ghostex_gx_core::menu_row_asks_first(
            &item["command"],
            crate::app::gx_store::close_confirm_mode(),
        );
        let press = if asks_first {
            panel.press_confirm_row(&item, arming)
        } else {
            None
        };
        match press {
            Some(ConfirmPress::Arm) => {
                self.native_sidebar.next_menu_request = arming;
                self.disarm_native_sidebar_menu_row_later(panel_index, arming, cx);
                cx.notify();
                return;
            }
            Some(ConfirmPress::Ignore) => return,
            Some(ConfirmPress::Run) | None => panel.armed = None,
        }
        // This row already owns the submenu on screen, so a click on it is a request to shut it.
        let owns_open_child = child_open && panel.child_item == Some(item_index);
        if item["back"] == true {
            panel.close_page();
        } else if let Some(children) = item["children"].as_array() {
            if item["presentation"] == "page" {
                panel.open_page(children.clone());
                truncate_panels(menu, panel_index + 1);
            } else if owns_open_child {
                if toggle {
                    close_child_panel(menu, panel_index, item_index);
                }
            } else {
                panel.selected = Some(item_index);
                panel.child_item = Some(item_index);
                // A submenu that opens beside its menu (the sidebar menu's Tools, Help, Ghostex and
                // Keep Awake) hangs from this panel's side, level with the row.
                let placement = if item["presentation"] == "beside" {
                    SidebarMenuPlacement::Beside {
                        parent: panel.bounds(sidebar, scale, panel_index > 0),
                        row: row_bounds,
                        room: submenu_room,
                        gap: px(SIDEBAR_MENU_OWNER_GAP * scale),
                    }
                } else {
                    SidebarMenuPlacement::Pointer
                };
                let center_x = panel.row_center();
                truncate_panels(menu, panel_index + 1);
                let mut child = SidebarMenuPanel {
                    placement,
                    center_x,
                    ..SidebarMenuPanel::new(
                        children.clone(),
                        Point::new(row_bounds.left(), row_bounds.bottom() + px(4.0 * scale)),
                    )
                    .with_requested_search()
                };
                if child.search.is_some() {
                    child.max_height =
                        Some(px(super::computers_line::COMPUTERS_MENU_HEIGHT * scale));
                }
                // Opened with the keyboard (Right, Enter or Space), the cursor moves into it, on
                // its first row; Left comes back out.
                if !toggle {
                    child.select_first_row();
                }
                let playbook_prefetch_sid = children
                    .iter()
                    .find(|row| {
                        row["command"]["type"] == "coordinatorSessionAction"
                            && matches!(
                                row["command"]["action"].as_str(),
                                Some("viewPlaybook" | "playbookOverrides")
                            )
                    })
                    .and_then(|row| row["command"]["sessionId"].as_str())
                    .map(str::to_owned);
                menu.push_panel(child);
                if let Some(sid) = playbook_prefetch_sid {
                    self.gx_store_prefetch_coordinator_playbook_for_row(&sid, cx);
                }
            }
        } else if let Some(command) = item.get("command") {
            if command["type"] == "sessionAccounts" && command["action"] == "load" {
                if owns_open_child {
                    // The accounts flyout is already up; this click only takes it back down.
                    if toggle {
                        close_child_panel(menu, panel_index, item_index);
                        cx.notify();
                    }
                    return;
                }
                panel.selected = Some(item_index);
                panel.child_item = Some(item_index);
                let center_x = panel.row_center();
                truncate_panels(menu, panel_index + 1);
                menu.account_panel = command["sessionId"]
                    .as_str()
                    .map(|id| (id.to_owned(), panel_index + 1));
                menu.push_panel(SidebarMenuPanel {
                    center_x,
                    ..SidebarMenuPanel::new(
                        vec![serde_json::json!({"label": "Loading accounts…", "disabled": true})],
                        Point::new(
                            row_bounds.left(),
                            row_bounds.bottom() + px(4.0 * menu.scale),
                        ),
                    )
                });
            }
            // Confirmed in its row: a busy close does not ask its dialog as well.
            let mut command = command.clone();
            if item["confirm"] == true {
                command[CONFIRMED_IN_PLACE] = true.into();
            }
            let action = NativeSidebarAction { command };
            if item["keepOpen"] != true {
                self.close_native_sidebar_menu(window, cx);
            }
            self.handle_native_sidebar_action(&action, window, cx);
        }
        cx.notify();
    }

    /// Snooze's Custom…: its picker takes the place of the panel's rows (window/snooze_picker.rs).
    /// A picked end runs `command` with it; Back puts the rows back.
    fn open_native_sidebar_snooze_picker(
        &mut self,
        panel_index: usize,
        command: Value,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        use crate::app::window::snooze_picker::{SnoozePicker, SnoozePickerLook};
        use gpui::AppContext as _;
        let Some(scale) = self.native_sidebar.menu.as_ref().map(|menu| menu.scale) else {
            return;
        };
        let foreground = titlebar_popup_menu_foreground();
        let look = SnoozePickerLook {
            foreground,
            muted: foreground.opacity(0.62),
            hover: titlebar_popup_menu_hover_color(),
            border: titlebar_popup_menu_border_color(),
            light: chrome_uses_light_appearance(),
            scale,
        };
        let app = cx.weak_entity();
        let answer = std::rc::Rc::new(
            move |end: Option<i64>, window: &mut Window, cx: &mut gpui::App| {
                let command = command.clone();
                let _ = app.update(cx, |app, cx| match end {
                    Some(end) => {
                        app.close_native_sidebar_menu(window, cx);
                        let command = ghostex_gx_protocol::snooze::with_custom_end(&command, end);
                        app.handle_native_sidebar_action(
                            &NativeSidebarAction { command },
                            window,
                            cx,
                        );
                    }
                    None => {
                        let Some(menu) = app.native_sidebar.menu.as_mut() else {
                            return;
                        };
                        if let Some(panel) = menu.panels.get_mut(panel_index)
                            && panel.picker.take().is_some()
                            && let Some(rows) = panel.pages.pop()
                        {
                            panel.replace_items(rows);
                            panel.selected =
                                panel.items.iter().position(|item| item["custom"] == true);
                        }
                        menu.focus.focus(window, cx);
                        cx.notify();
                    }
                });
            },
        );
        let picker = cx.new(|cx| SnoozePicker::new(look, answer, window, cx));
        let Some(menu) = self.native_sidebar.menu.as_mut() else {
            return;
        };
        truncate_panels(menu, panel_index + 1);
        if let Some(panel) = menu.panels.get_mut(panel_index) {
            panel.pages.push(panel.items.clone());
            panel.replace_items(vec![Value::Null]);
            panel.picker = Some(picker);
        }
        cx.notify();
    }

    /// A click on one of a quick row's buttons, on an icon button above the rows (`tools`) or on a
    /// row's Only: it runs that button's command and closes the menu,
    /// as a click on a row with a command does.
    fn activate_native_sidebar_menu_quick(
        &mut self,
        panel_index: usize,
        item_index: usize,
        button_index: usize,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Clicked in the frosted host window, it acts in the window the menu belongs to.
        if let Some(source) = self.native_sidebar.menu.as_ref().map(|menu| menu.window)
            && source != window.window_handle()
        {
            let app = cx.entity();
            cx.defer(move |cx| {
                let _ = source.update(cx, |_, window, cx| {
                    app.update(cx, |app, cx| {
                        app.activate_native_sidebar_menu_quick(
                            panel_index,
                            item_index,
                            button_index,
                            window,
                            cx,
                        );
                    });
                });
            });
            return;
        }
        let Some(button) = self
            .native_sidebar
            .menu
            .as_ref()
            .and_then(|menu| menu.panels.get(panel_index))
            .and_then(|panel| panel.items.get(item_index))
            .and_then(|item| {
                let named = |row: &'static str| item[row].get(button_index);
                named("quick")
                    .or_else(|| named("tools"))
                    .or_else(|| item.get("only"))
            })
            .cloned()
        else {
            return;
        };
        if button["disabled"] == true {
            return;
        }
        let Some(command) = button.get("command").cloned() else {
            return;
        };
        if button["keepOpen"] != true {
            self.close_native_sidebar_menu(window, cx);
        }
        self.handle_native_sidebar_action(&NativeSidebarAction { command }, window, cx);
        cx.notify();
    }

    pub(crate) fn render_native_sidebar_menu(
        &self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if self
            .native_sidebar
            .menu
            .as_ref()
            .is_some_and(|menu| menu.region.is_some())
        {
            // A menu that belongs to another area is drawn there (`render_native_region_menu`).
            return None;
        }
        self.render_native_menu_layers(self.native_sidebar.bounds, window, cx)
    }

    /// A menu opened for another area of the window (the Beads view's menus,
    /// `SidebarMenuState::region`): the same rows, frosted host and dismissal, drawn by that area
    /// so it shows whether or not the sidebar is drawn. `None` for the sidebar's own menus.
    pub(crate) fn render_native_region_menu(
        &self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let region = match self.native_sidebar.menu.as_ref() {
            Some(menu) if menu.rail => return None,
            Some(menu) => menu.region?,
            None => {
                // Closed: take down the frosted hosts it used, sidebar drawn or not.
                hide_sidebar_menu_hosts(0, window.window_handle(), cx);
                return None;
            }
        };
        self.render_native_menu_layers(region, window, cx)
    }

    /// A menu of the rail's (`show_native_rail_menu`), drawn by the rail: `frame` is the rail's
    /// own frame, where the element that draws it sits. `None` for any other menu.
    pub(crate) fn render_native_rail_menu(
        &self,
        frame: Bounds<Pixels>,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !self
            .native_sidebar
            .menu
            .as_ref()
            .is_some_and(|menu| menu.rail)
        {
            return None;
        }
        self.render_native_menu_layers(frame, window, cx)
    }

    /// The menu's layers, placed from `frame`'s origin (the element that draws them).
    fn render_native_menu_layers(
        &self,
        frame: Bounds<Pixels>,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        use crate::app::window::frosted_host::{
            FrostedHostKind, SIDEBAR_MENU_HOST_LEVELS, frosted_hosting_active, show_frosted_host,
        };
        let Some(menu) = self.native_sidebar.menu.as_ref() else {
            hide_sidebar_menu_hosts(0, window.window_handle(), cx);
            return None;
        };
        let sidebar = frame;
        let hosted = frosted_hosting_active();
        let (panels, union) = self.native_sidebar_menu_panels(hosted, None, cx)?;
        let layers = div()
            .id("native-sidebar-menu-layers")
            .absolute()
            .left(union.left() - sidebar.left())
            .top(union.top() - sidebar.top())
            .w(union.size.width)
            .h(union.size.height)
            .track_focus(&menu.focus)
            .on_mouse_down_out(
                cx.listener(|app, event: &gpui::MouseDownEvent, window, cx| {
                    let position = window.mouse_position();
                    if app
                        .native_sidebar
                        .more_button_bounds
                        .get()
                        .is_some_and(|bounds| {
                            bounds.contains(&position) || bounds.contains(&event.position)
                        })
                    {
                        return;
                    }
                    app.dismiss_native_sidebar_menu_by_press(event.position, window, cx);
                }),
            )
            // A submenu beside its menu makes this frame an L: a press in the corner neither panel
            // covers is a press outside the menu. The panels take their own presses, so only those
            // reach here.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, event: &gpui::MouseDownEvent, window, cx| {
                    app.dismiss_native_sidebar_menu_by_press(event.position, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|app, event: &gpui::MouseDownEvent, window, cx| {
                    app.dismiss_native_sidebar_menu_by_press(event.position, window, cx);
                }),
            )
            .on_key_down(cx.listener(Self::native_sidebar_menu_key_down));
        if hosted {
            // The panels draw in the frosted host above the sidebar; this window keeps only the
            // menu's keyboard focus and its click-outside dismissal. It still owns the menu's
            // frame: as the key window it goes on getting pointer moves under the host, and the
            // rows beneath must not light up there (the same frame its panels occluded unhosted).
            // CDXC:Sidebar 2026-09-25 DECISION: User approved ("Yes, keep it") this occluding region: while a hosted sidebar menu is open, the main window's area under it takes no hover or clicks, so only the menu reacts, as before menus were frosted.
            let layers = layers.occlude();
            // One window per panel, so a submenu stacked over its parent blurs the parent the way
            // a header dropdown blurs whatever is under it.
            let sidebar = menu.region.unwrap_or(self.native_sidebar.bounds);
            let scale = menu.scale;
            let count = menu.panels.len().min(usize::from(SIDEBAR_MENU_HOST_LEVELS));
            for (index, panel) in menu.panels.iter().take(count).enumerate() {
                let app = cx.entity();
                show_frosted_host(
                    FrostedHostKind::SidebarMenu(index as u8),
                    menu.window,
                    panel.bounds(sidebar, scale, index > 0),
                    None,
                    std::rc::Rc::new(move |_, cx| {
                        app.update(cx, |app, cx| {
                            app.native_sidebar_menu_panels(true, Some(index), cx)
                                .map(|(panel, _)| panel.into_any_element())
                                .unwrap_or_else(|| div().into_any_element())
                        })
                    }),
                    Some(cx.entity()),
                    cx,
                );
            }
            hide_sidebar_menu_hosts(count, menu.window, cx);
            return Some(deferred(layers).with_priority(20).into_any_element());
        }
        hide_sidebar_menu_hosts(0, menu.window, cx);
        Some(
            deferred(
                layers
                    .child(panels)
                    .child(crate::app::element::page_cover()),
            )
            .with_priority(20)
            .into_any_element(),
        )
    }

    fn native_sidebar_menu_key_down(
        app: &mut Self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let Some(menu) = app.native_sidebar.menu.as_mut() else {
            return;
        };
        // The Custom… picker reads its own keys (window/snooze_picker.rs).
        if menu
            .panels
            .last()
            .is_some_and(|panel| panel.picker.is_some())
        {
            return;
        }
        // A searchable menu types what isn't a movement key, a space included (`SidebarMenuSearch`).
        if let Some(panel) = menu.panels.last_mut()
            && panel.search_key(&event.keystroke)
        {
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let searching = menu
            .panels
            .last()
            .is_some_and(|panel| panel.search.is_some());
        // An armed button stands down before Escape closes anything, and as the keyboard moves.
        if let Some(panel) = menu.panels.last_mut()
            && panel.armed.is_some()
            && matches!(key, "escape" | "left" | "up" | "down" | "home" | "end")
        {
            panel.armed = None;
            if matches!(key, "escape" | "left") {
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // An action's letter does what a click on it does. Other keys that type
        // something are the menu's too, so they never reach what is behind it. Space picks the
        // selected row, below.
        let key = if key != "space" && types_a_character(&event.keystroke) {
            let panel_index = menu.panels.len() - 1;
            let panel = &mut menu.panels[panel_index];
            let pick = picked_menu_letter(event)
                .and_then(|letter| panel.letters().picks(letter))
                .filter(|(index, _)| !panel.row_confirm_is_armed(&panel.items[*index]));
            match pick {
                Some((index, None)) => {
                    panel.selected = Some(index);
                    // A row that asks "Are you sure?" is seen asking.
                    panel.scroll.scroll_to_item(index);
                    "enter"
                }
                pick => {
                    if let Some((index, Some(tile))) = pick {
                        app.activate_native_sidebar_menu_quick(
                            panel_index,
                            index,
                            tile,
                            window,
                            cx,
                        );
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
            }
        } else {
            key
        };
        let Some(menu) = app.native_sidebar.menu.as_mut() else {
            return;
        };
        // On the icon buttons Left and Right move along them. On a row with an Only, Right runs it.
        let panel_index = menu.panels.len() - 1;
        let panel = &mut menu.panels[panel_index];
        if let Some(index) = panel.selected {
            let has =
                |part: &str| (panel.items.get(index)).is_some_and(|item| item.get(part).is_some());
            let tools = has("tools");
            let only = key == "right" && has("only");
            let (run, tool) = match key {
                "left" | "right" if tools => {
                    panel.move_tool(Some(key == "right"));
                    (false, 0)
                }
                "enter" | "space" if tools => (true, panel.tool),
                _ => (only, 0),
            };
            if run {
                app.activate_native_sidebar_menu_quick(panel_index, index, tool, window, cx);
            }
            if run || tools && matches!(key, "left" | "right") {
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        let Some(menu) = app.native_sidebar.menu.as_mut() else {
            return;
        };
        // The agent account page returns on Escape or Left, like the React launcher.
        let back = menu
            .panels
            .last()
            .and_then(|panel| panel.items.first())
            .and_then(|item| item.get("command"))
            .filter(|command| command["type"] == "agentAccounts" && command["action"] == "root")
            .cloned();
        match key {
            "escape" => {
                // A project list goes back to the menu it opened from.
                let project_list = (menu.panels.last_mut()).filter(|panel| panel.is_search_page());
                if let Some(panel) = project_list {
                    panel.close_page();
                } else if let Some(command) = back {
                    app.dispatch_native_sidebar_ui(command, cx);
                } else {
                    app.close_native_sidebar_menu(window, cx);
                }
            }
            // In a typed text it is no way back.
            "left"
                if menu
                    .panels
                    .last()
                    .is_some_and(|panel| panel.is_typed_into()) => {}
            "left" => {
                let page = menu.panels.last_mut();
                if page.is_some_and(SidebarMenuPanel::close_page) {
                    // Back to the menu the page stands in.
                } else if menu.panels.len() > 1 {
                    let len = menu.panels.len() - 1;
                    truncate_panels(menu, len);
                    // The parent row keeps the keyboard cursor but no longer owns a panel,
                    // so Right reopens the submenu instead of finding it already open.
                    if let Some(panel) = menu.panels.last_mut() {
                        panel.child_item = None;
                    }
                } else if let Some(command) = back {
                    app.dispatch_native_sidebar_ui(command, cx);
                }
            }
            "up" | "down" | "home" | "end" => {
                if let Some(panel) = menu.panels.last_mut() {
                    panel.move_selection(key);
                }
            }
            // The row's x (menus/turn_off.rs): Delete turns it red and Enter answers, so a key held
            // down never turns things off one after another.
            "delete" | "backspace" => {
                let panel_index = menu.panels.len() - 1;
                if let Some(index) = menu.panels[panel_index].selected {
                    app.press_native_sidebar_menu_turn_off(panel_index, index, true, window, cx);
                }
            }
            "enter" | "space" | "right" => {
                let panel_index = menu.panels.len() - 1;
                let panel = &menu.panels[panel_index];
                if key == "enter"
                    && let Some(index) = panel.selected
                    && panel.turn_off_is_armed(&panel.items[index])
                {
                    app.press_native_sidebar_menu_turn_off(panel_index, index, false, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if let Some(index) = panel.selected {
                    if key == "right" && panel.items[index].get("secondary").is_some() {
                        app.activate_native_sidebar_menu_secondary(panel_index, index, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    // In a search only Enter picks: Right means the button above or nothing.
                    if searching && key == "right" {
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    let bounds = panel.bounds(
                        menu.region.unwrap_or(app.native_sidebar.bounds),
                        menu.scale,
                        panel_index > 0,
                    );
                    let y = panel.items[..index]
                        .iter()
                        .map(|item| panel.item_height(item))
                        .sum::<f32>();
                    let row_bounds = Bounds {
                        origin: Point::new(
                            bounds.left(),
                            bounds.top() + px((6.0 + y) * menu.scale),
                        ),
                        size: gpui::size(
                            bounds.size.width,
                            px(panel.item_height(&panel.items[index]) * menu.scale),
                        ),
                    };
                    app.activate_native_sidebar_menu_item(
                        panel_index,
                        index,
                        row_bounds,
                        false,
                        window,
                        cx,
                    );
                }
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}

/// Takes out the separators that rows left out of a menu leave behind: one at either end, and the
/// second of two in a row.
fn trim_menu_separators(rows: &mut Vec<Value>) {
    let mut after_separator = true;
    rows.retain(|row| {
        let separator = row["separator"] == true;
        let keep = !(separator && after_separator);
        after_separator = separator;
        keep
    });
    if rows.last().is_some_and(|row| row["separator"] == true) {
        rows.pop();
    }
}

/// Whether the row `item_index` of panel `panel_index` has a menu of its own open beside it.
fn menus_open_beside(panels: &[SidebarMenuPanel], panel_index: usize, item_index: usize) -> bool {
    panels.len() > panel_index + 1
        && panels[panel_index].child_item == Some(item_index)
        && panels[panel_index].items[item_index]
            .get("rowMenu")
            .is_some()
}

/// Drops the panel that `item_index` opened on top of `panel_index`, and everything stacked above
/// it, then clears the row's expanded highlight so the parent menu no longer looks open.
fn close_child_panel(menu: &mut SidebarMenuState, panel_index: usize, item_index: usize) {
    if let Some(panel) = menu.panels.get_mut(panel_index) {
        panel.child_item = None;
        if panel.selected == Some(item_index) {
            panel.selected = None;
        }
    }
    truncate_panels(menu, panel_index + 1);
}

/// Every panel stack cut goes through here: an answer still on its way to a panel that is gone
/// (closed, popped with Left, or replaced by another row's submenu at the same index) would
/// otherwise land in whatever panel sits at that index now.
pub(super) fn truncate_panels(menu: &mut SidebarMenuState, len: usize) {
    menu.panels.truncate(len);
    if menu
        .account_panel
        .as_ref()
        .is_some_and(|(_, index)| *index >= len)
    {
        menu.account_panel = None;
    }
}

/// Records the rendered rows' height (plus `chrome`: vertical padding and border) so the panel's next frame fits them exactly.
pub(super) fn measure_menu_panel(
    view: gpui::Entity<GhostexGpuiApp>,
    panel_index: usize,
    chrome: Pixels,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut gpui::App) + 'static {
    move |rows, _, cx| {
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
            return;
        };
        let height = last.bottom() - first.top() + chrome;
        view.update(cx, |app, cx| {
            let Some(panel) = app
                .native_sidebar
                .menu
                .as_mut()
                .and_then(|menu| menu.panels.get_mut(panel_index))
            else {
                return;
            };
            if panel
                .measured_height
                .is_none_or(|measured| (measured - height).abs() > px(0.5))
            {
                panel.measured_height = Some(height);
                // GPUI suppresses invalidation during prepaint. Apply the new
                // bounds on a fresh frame even if the user stops interacting.
                let view = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = view.update(cx, |_, cx| cx.notify());
                });
            }
        });
    }
}

/// Hides the sidebar menu's panel windows from `from` up, but only those sitting over `over`.
///
/// CDXC:Sidebar 2026-10-09 WHY:
/// The panel host windows are shared by every workspace window, while each workspace window has its own sidebar and menu. Hiding them unconditionally let a second window without a menu hide the first window's open menu on each of its frames, and the first window showed it again on its next one, so the menu flickered while two windows were open.
fn hide_sidebar_menu_hosts(from: usize, over: gpui::AnyWindowHandle, cx: &mut gpui::App) {
    use crate::app::window::frosted_host::{
        FrostedHostKind, SIDEBAR_MENU_HOST_LEVELS, hide_frosted_host_over,
    };
    for level in from..usize::from(SIDEBAR_MENU_HOST_LEVELS) {
        hide_frosted_host_over(FrostedHostKind::SidebarMenu(level as u8), over, cx);
    }
}

/// A menu row's text as drawn: translated, then masked while Broadcast mode is on. Every native
/// sidebar menu (session, project, Switch Account, Agent Launcher, Link to, Delete Worktree) draws
/// its label, suffix, detail, quick buttons and (i) note through here; what a row does still uses
/// the item's real data.
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: the rows come from gx-core as data (account names, branch
/// and worktree names, `@owner` suffixes, daemon errors) and were drawn as they came (eleventh
/// review); masking at the one row builder covers every menu, including ones added later.
pub(super) fn menu_text(text: &str) -> String {
    crate::app::screenshot_mode::masked_string(ghostex_i18n::tr(text))
}
