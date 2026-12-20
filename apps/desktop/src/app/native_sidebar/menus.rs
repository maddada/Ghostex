use super::{
    actions::NativeSidebarAction,
    hover_actions::{SESSION_HOVER_BUTTON, SESSION_HOVER_ICON},
    menu_state::{
        QUICK_BUTTON_MIN_WIDTH, SIDEBAR_MENU_ARM_TIMEOUT, SIDEBAR_MENU_SEARCH_HEIGHT,
        SIDEBAR_MENU_SEPARATOR_HEIGHT, SidebarMenuPanel, SidebarMenuPlacement, SidebarMenuState,
    },
};
use crate::app::window::native_modal_kit::modal_typed_filter_field;
use crate::{GhostexGpuiApp, app::helpers::*};
use ghostex_gx_core::confirm_in_place::{CONFIRMED_IN_PLACE, ConfirmPress};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Bounds, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Pixels, Point, StatefulInteractiveElement, Styled, Window, deferred, div, px,
};
use gpui_component::scroll::{Scrollbar, ScrollbarMode};
use gpui_component::{Root, h_flex, v_flex};
use serde_json::Value;

pub(crate) use super::menu_state::menu_left_at_button;

/// The gap between a sidebar row or button and the menu hung from it.
pub(crate) const SIDEBAR_MENU_OWNER_GAP: f32 = 3.0;

/// The sidebar menu button's trigger id.
pub(crate) const SIDEBAR_MORE_TRIGGER: &str = "sidebar-more";

/// The hover group of a menu row whose button shows while the pointer is on it.
const MENU_ROW_GROUP: &str = "native-menu-row";

/// What a sidebar menu hangs from, and the button that toggles it.
pub(crate) struct SidebarMenuOpener {
    /// The row or button the menu opens from; it stays uncovered.
    pub(crate) owner: Bounds<Pixels>,
    /// What the menu lines up with across: the owner, the button inside it that opened the menu,
    /// or a zero-width span at a right-click's pointer.
    pub(crate) from: Bounds<Pixels>,
    /// Line the menu's right edge up with the owner's instead of its left edge.
    pub(crate) align_right: bool,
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
            align_right: false,
            gap: SIDEBAR_MENU_OWNER_GAP,
            trigger: None,
            press: None,
            max_height: None,
        }
    }

    /// The same, lined up with `button`, a button inside the owner: its left edge on the button's,
    /// or its right edge when the button sits in the owner's right half.
    pub(crate) fn from_button(mut self, button: Bounds<Pixels>) -> Self {
        self.align_right = button.center().x > self.owner.center().x;
        self.from = button;
        self
    }

    /// The same, with its left edge at a right-click's pointer (its right edge there when the
    /// sidebar has no room to the pointer's right).
    pub(crate) fn at_pointer(mut self, pointer: Point<Pixels>) -> Self {
        self.align_right = false;
        self.from = Bounds {
            origin: Point::new(pointer.x, self.owner.top()),
            size: gpui::size(px(0.0), self.owner.size.height),
        };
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

impl GhostexGpuiApp {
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

    /// CDXC:Sidebar 2026-10-13 DECISION:
    /// User: "make the context menus that appear below the session card not appear aligned to the left always, should be related to where the button that spawned them or the right click that i did is". A menu opened from a sidebar row, such as a session card's tag menu or the project header's new-agent menu, still opens 3px below that row, never covering it, and above it only when there is no room below; the workspace menu likewise opens above its button, 3px away. Across, a right-click's menu puts its left edge at the pointer, and a button's menu lines up with that button (its right edge on the button's when the button sits in the row's right half), switching sides or shifting to stay inside the sidebar. The sidebar menu button keeps its 2026-09-21 right-aligned drop. This supersedes the 2026-10-11 rule that left-aligned every such menu with its row.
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
            align_right: opener.align_right,
            gap: px(opener.gap * scale),
        };
        let anchor = Point::new(opener.owner.left(), opener.owner.bottom());
        let toggle = opener.trigger.map(|trigger| (trigger, opener.press));
        let max_height = opener.max_height.map(|height| px(height * scale));
        Self::open_native_sidebar_menu(
            items, anchor, placement, toggle, max_height, scale, None, false, window, cx,
        );
    }

    /// A menu of the rail's (app/sidebar_rail/: ⋯, a pinned icon's right-click), hung beside
    /// `button`, `SIDEBAR_MENU_OWNER_GAP` to its right with its first row level with it (left of
    /// it without room on the right), with the whole window to sit in. The rail draws it (`render_native_rail_menu`), not the sidebar, so it
    /// shows whether or not the sidebar is drawn.
    pub(crate) fn show_native_rail_menu(
        items: &Value,
        button: Bounds<Pixels>,
        scale: f32,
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
            gap: px(SIDEBAR_MENU_OWNER_GAP * scale),
        };
        Self::open_native_sidebar_menu(
            items,
            Point::new(button.left(), button.bottom()),
            placement,
            None,
            None,
            scale,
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
            align_right: opener.align_right,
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
    /// The More menu as it opens now: its Collapse All row says what the next press does to the
    /// Unified groups, which fold without the menu being rebuilt, and the rows that have another
    /// place on screen or are switched off are left out.
    ///
    /// CDXC:Sidebar 2026-11-11 DECISION:
    /// User (main menu page, Q2502): Add Project leaves the menu, since its button sits in the top row beside the menu, and comes back as the menu's first row while the sidebar is too narrow for that button (`add_project_in_row` is the top row's own answer, `top_row_fit`). A row that opens one of the app's panels (Ask Ghostex AI; Extensions, Dev servers and Resources moved to the rail's ⋯ on 2026-12-19) is listed only while that panel is offered (its Settings switch: titlebar/menu_panels.rs), as they were in the three-dots menu; the menu itself is built without those switches, so they are asked here, when it opens.
    /// The Commands row carries its hotkey (`commands_shortcut`, as the settings have it now) as
    /// its hint.
    pub(crate) fn native_sidebar_more_menu_now(
        &self,
        items: &Value,
        add_project_in_row: bool,
        commands_shortcut: Option<&str>,
        cx: &gpui::App,
    ) -> Value {
        let mut items = items.clone();
        if let Some(rows) = items.as_array_mut() {
            if let Some(shortcut) = commands_shortcut.filter(|shortcut| !shortcut.is_empty())
                && let Some(row) = rows.iter_mut().find(|row| {
                    row["command"]["type"] == "sidebarAction"
                        && row["command"]["action"] == ghostex_gx_core::COMMANDS_ACTION
                })
            {
                row["suffix"] = Value::from(shortcut);
            }
            for row in rows.iter_mut() {
                if row.get("suffix").is_none()
                    && let Some(hotkey) = row["hotkey"].as_str()
                    && let Some(label) = crate::app::hotkeys::gpui_configured_hotkey_label(hotkey)
                        .filter(|label| !label.is_empty())
                {
                    row["suffix"] = Value::from(label);
                }
            }
            // A row the rail reaches (pinned or under its ⋯) is the rail's
            // (CDXC:Sidebar 2026-11-27 DECISION on gx-core `more_menu_row_rail_key`).
            let not_on_rail = |row: &Value| {
                ghostex_gx_core::more_menu_row_rail_key(row)
                    .is_none_or(|key| !self.sidebar_rail_item_state(key, cx).available)
            };
            rows.retain(not_on_rail);
            let offered = |row: &Value| {
                let message = &row["command"]["message"];
                not_on_rail(row)
                    && (message["type"] != ghostex_gx_core::MENU_PANEL_MESSAGE_TYPE
                        || message["panel"]
                            .as_str()
                            .is_some_and(|panel| self.sidebar_menu_panel_offered(panel)))
            };
            if add_project_in_row {
                rows.retain(|row| {
                    row["command"]["type"] != "sidebarAction"
                        || row["command"]["action"] != ghostex_gx_core::ADD_PROJECT_ACTION
                });
            }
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
        let all_folded = self.native_sidebar.unified.as_ref().is_some_and(|unified| {
            let saved = &self.gx_store.unified_sidebar.saved;
            !unified.groups.is_empty()
                && unified
                    .groups
                    .iter()
                    .all(|group| saved.folded_groups.contains(&group.repo_key))
        });
        if all_folded && let Some(rows) = items.as_array_mut() {
            for row in rows {
                if row["command"]["action"] == ghostex_gx_core::UNIFIED_TOGGLE_GROUPS_ACTION {
                    row["label"] = Value::from("Expand All");
                    row["icon"] = Value::from(ghostex_gx_core::EXPAND_ALL_ICON);
                }
            }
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
                align_right: true,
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

    /// A row's right-click menu: hung below the row (`owner`) when it was painted, its left edge
    /// at the pointer; else where the pointer is.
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
                SidebarMenuOpener::below(owner).at_pointer(pointer),
                scale,
                window,
                cx,
            ),
            None => Self::show_native_sidebar_menu(items, pointer, scale, window, cx),
        }
    }

    /// A menu hung below `owner` (a row or a button) when it was painted, else where the pointer
    /// is; `button` is the button inside the row that opened it, for the menu to line up with,
    /// and `trigger` names the button that toggles it and the press that opened it.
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
                if let Some(button) = button {
                    opener = opener.from_button(button);
                }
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
        let source = window.window_handle();
        cx.defer(move |cx| {
            let _ = source.update(cx, |_, window, cx| {
                app.update(cx, |app, cx| {
                    let dismissed = app.native_sidebar.menu_dismissed_by_press.take();
                    if let Some((trigger, press)) = &toggle {
                        if app
                            .native_sidebar
                            .menu
                            .as_ref()
                            .is_some_and(|menu| menu.opened_by(trigger))
                        {
                            app.close_native_sidebar_menu(window, cx);
                            return;
                        }
                        if press.is_some()
                            && dismissed.as_ref().is_some_and(|(dismissed, at)| {
                                dismissed == trigger && Some(*at) == *press
                            })
                        {
                            return;
                        }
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
                    app.native_sidebar.menu = Some(SidebarMenuState {
                        window: source,
                        account_panel,
                        panels: vec![SidebarMenuPanel {
                            placement,
                            max_height,
                            ..SidebarMenuPanel::new(items, position).with_requested_search()
                        }],
                        focus,
                        previous_focus,
                        trigger: toggle.map(|(trigger, _)| trigger),
                        scale,
                        // CDXC:Tooltips 2026-10-17 DECISION: User (2026-09-15): no tooltip may show while a context menu is open; the suppression is held for as long as the menu is. The one exception, the user's choice on 2026-10-17 ("real tooltip"): the (i) beside New Orchestrator… shows its benefits as a real tooltip while the menu is open, so the suppression is lifted only while the pointer is on that (i) (`set_native_sidebar_menu_info_hover` in agent_launcher_menu.rs). Every other tooltip stays hidden while a menu is open.
                        tooltips: Some(Root::suppress_tooltips(window, cx)),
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
            self.native_sidebar.bounds
        }
    }

    pub(crate) fn dismiss_native_sidebar_menu(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(menu) = self.native_sidebar.menu.take() {
            cx.defer(move |cx| {
                let _ = menu.window.update(cx, |_, window, cx| {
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
        let Some(items) = items else {
            return;
        };
        truncate_panels(menu, panel_index + 1);
        let scale = menu.scale;
        let Some(panel) = menu.panels.get_mut(panel_index) else {
            return;
        };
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
        menu.panels.push(SidebarMenuPanel {
            placement: SidebarMenuPlacement::Attached {
                owner: row,
                from,
                align_right: pointer_x.is_none(),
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
        let sidebar = self.native_sidebar.bounds;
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
            if let Some(items) = panel.pages.pop() {
                panel.replace_items(items);
            }
        } else if let Some(children) = item["children"].as_array() {
            if item["presentation"] == "page" {
                panel.pages.push(panel.items.clone());
                panel.replace_items(
                    std::iter::once(
                        serde_json::json!({"label": "Back", "icon": "chevron-left", "back": true}),
                    )
                    .chain(std::iter::once(serde_json::json!({"separator": true})))
                    .chain(children.clone())
                    .collect(),
                );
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
                truncate_panels(menu, panel_index + 1);
                let mut child = SidebarMenuPanel {
                    placement,
                    ..SidebarMenuPanel::new(
                        children.clone(),
                        Point::new(row_bounds.left(), row_bounds.bottom() + px(4.0 * scale)),
                    )
                };
                // Opened with the keyboard (Right, Enter or Space), the cursor moves into it, on
                // its first row; Left comes back out.
                if !toggle {
                    child.select_first_row();
                }
                menu.panels.push(child);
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
                truncate_panels(menu, panel_index + 1);
                menu.account_panel = command["sessionId"]
                    .as_str()
                    .map(|id| (id.to_owned(), panel_index + 1));
                menu.panels.push(SidebarMenuPanel::new(
                    vec![serde_json::json!({"label": "Loading accounts…", "disabled": true})],
                    Point::new(
                        row_bounds.left(),
                        row_bounds.bottom() + px(4.0 * menu.scale),
                    ),
                ));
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

    /// A click on one of a quick row's buttons: it runs that button's command and closes the menu,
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
            .and_then(|item| item["quick"].get(button_index))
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

    /// The menu's panels, positioned inside the box that holds them all (returned with it, in
    /// window coordinates). `frosted` draws them for a frosted host window, with the thinned fill
    /// over its blur; `only` draws just that panel, at the origin of its own window.
    fn native_sidebar_menu_panels(
        &self,
        frosted: bool,
        only: Option<usize>,
        cx: &mut gpui::Context<Self>,
    ) -> Option<(gpui::Div, Bounds<Pixels>)> {
        let menu = self.native_sidebar.menu.as_ref()?;
        let sidebar = menu.region.unwrap_or(self.native_sidebar.bounds);
        let scale = menu.scale;
        let light = chrome_uses_light_appearance();
        let panels = menu.panels.clone();
        let background = titlebar_popup_menu_background();
        let foreground = titlebar_popup_menu_foreground();
        let hover = titlebar_popup_menu_hover_color();
        let panel_bounds: Vec<_> = panels
            .iter()
            .enumerate()
            .map(|(index, panel)| panel.bounds(sidebar, scale, index > 0))
            .collect();
        let left = panel_bounds
            .iter()
            .map(|bounds| bounds.left())
            .min()
            .unwrap_or(sidebar.left());
        let top = panel_bounds
            .iter()
            .map(|bounds| bounds.top())
            .min()
            .unwrap_or(sidebar.top());
        let right = panel_bounds
            .iter()
            .map(|bounds| bounds.right())
            .max()
            .unwrap_or(left);
        let bottom = panel_bounds
            .iter()
            .map(|bounds| bounds.bottom())
            .max()
            .unwrap_or(top);
        // A panel alone in its frosted host fills the host window where the window can come out
        // taller than the panel (`hosted_menu_fills_window`).
        let fill_window =
            only.is_some() && crate::app::window::frosted_host::hosted_menu_fills_window();
        let mut layers = div()
            .relative()
            .w(right - left)
            .h(bottom - top)
            .when(fill_window, |layers| layers.size_full());
        let view = cx.entity();
        for (panel_index, panel) in panels.iter().enumerate() {
            if only.is_some_and(|only| only != panel_index) {
                continue;
            }
            let bounds = panel.bounds(sidebar, scale, panel_index > 0);
            // A frosted host window starts at its panel's left edge; a pointer in it is measured
            // from there.
            let window_origin_x = if only.is_some() {
                bounds.left()
            } else {
                px(0.0)
            };
            let relative = if only.is_some() {
                Point::default()
            } else {
                bounds.origin - Point::new(left, top)
            };
            if panel.is_agent_launcher() {
                layers = layers.child(self.render_agent_launcher_menu_panel(
                    panel_index,
                    panel,
                    bounds,
                    relative,
                    scale,
                    view.clone(),
                    cx,
                ));
                continue;
            }
            let surface = if frosted {
                popup_menu_surface()
            } else {
                background
            };
            // Inside the window over an art theme the panel shows the blurred artwork under its
            // colour (helpers/floating_glass.rs).
            let backdrop = (!frosted)
                .then(|| {
                    crate::app::helpers::floating_glass_backdrop(
                        gpui::Corners::all(px(
                            crate::app::window::native_modal_kit::UI_RADIUS_PANEL * scale,
                        )),
                        surface,
                        light,
                    )
                })
                .flatten();
            let surface = if backdrop.is_some() {
                gpui::transparent_black()
            } else {
                surface
            };
            let search_height = panel
                .search
                .as_ref()
                .map_or(0.0, |_| SIDEBAR_MENU_SEARCH_HEIGHT);
            let searchable = panel.search.is_some();
            let mut content = v_flex()
                .on_children_prepainted(measure_menu_panel(
                    view.clone(),
                    panel_index,
                    px((12.0 + search_height) * scale + 2.0),
                ))
                .id(format!("native-sidebar-menu-panel-{panel_index}"))
                .map(|content| {
                    if searchable {
                        // Under the field, whose wrapper draws the panel's edge and fill.
                        content.w_full().flex_1().min_h_0()
                    } else if fill_window {
                        content.w(bounds.size.width).h_full()
                    } else {
                        content.w(bounds.size.width).max_h(bounds.size.height)
                    }
                })
                .overflow_y_scroll()
                .track_scroll(&panel.scroll)
                .occlude()
                .p(px(6.0 * scale))
                .when(!searchable, |content| {
                    content
                        .rounded(px(
                            crate::app::window::native_modal_kit::UI_RADIUS_PANEL * scale
                        ))
                        .border_1()
                        .border_color(titlebar_popup_menu_border_color())
                        .bg(surface)
                })
                .text_color(foreground)
                .font_weight(FontWeight::NORMAL)
                .text_size(px(13.0 * scale))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
            let mut offset = 6.0 + search_height;
            for (item_index, item) in panel.items.iter().enumerate() {
                if item["separator"] == true {
                    content = content.child(
                        div()
                            .h(px(13.0 * scale))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .h(px(1.0))
                                    .w_full()
                                    .bg(titlebar_popup_menu_border_color()),
                            ),
                    );
                    offset += SIDEBAR_MENU_SEPARATOR_HEIGHT;
                    continue;
                }
                // CDXC:ContextMenus 2026-11-20 SEE-ALSO: the one session menu's quick row
                // (packages/gx-core/src/sidebar_menu/layout.rs): its tiles side by side, an icon
                // over a small label of up to two lines, each running its own command. The chat
                // box ⋯ draws the same tiles (native_chat/option_menu/render.rs).
                if let Some(buttons) = item["quick"].as_array() {
                    let strip_height = panel.quick_row_height(buttons);
                    let mut strip = h_flex()
                        .w_full()
                        .h(px(strip_height * scale))
                        .flex_shrink_0()
                        .gap(px(4.0 * scale))
                        .pb(px(6.0 * scale));
                    for (button_index, button) in buttons.iter().enumerate() {
                        let label = menu_text(button["label"].as_str().unwrap_or_default());
                        let aria_label = button["ariaLabel"]
                            .as_str()
                            .map_or_else(|| label.clone(), str::to_owned);
                        let icon_path =
                            gpui_sidebar_command_icon_asset_path(button["icon"].as_str());
                        let disabled = button["disabled"] == true;
                        strip = strip.child(
                            v_flex()
                                .id(format!(
                                    "native-menu-quick-{panel_index}-{item_index}-{button_index}"
                                ))
                                .role(gpui::Role::Button)
                                .aria_label(aria_label)
                                .flex_1()
                                .min_w(px(QUICK_BUTTON_MIN_WIDTH * scale))
                                .h_full()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0 * scale))
                                .rounded(px(6.0 * scale))
                                .bg(hover.opacity(0.5))
                                .when(!disabled, |button| button.hover(|button| button.bg(hover)))
                                .when(disabled, |button| button.opacity(0.42))
                                .child(
                                    gpui::svg()
                                        .path(icon_path)
                                        .text_color(foreground)
                                        .size(px(16.0 * scale))
                                        .flex_shrink_0(),
                                )
                                .child(
                                    // Up to two lines: a long name ("Files & Links") wraps
                                    // rather than being cut off (`quick_row_height`).
                                    div()
                                        .max_w_full()
                                        .px(px(4.0 * scale))
                                        .text_center()
                                        .line_clamp(2)
                                        .text_size(px(11.0 * scale))
                                        .line_height(px(14.0 * scale))
                                        .child(label),
                                )
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    cx.stop_propagation();
                                    app.activate_native_sidebar_menu_quick(
                                        panel_index,
                                        item_index,
                                        button_index,
                                        window,
                                        cx,
                                    );
                                })),
                        );
                    }
                    content = content.child(strip);
                    offset += strip_height;
                    continue;
                }
                // An armed row asks in its own place, its icon kept (gx-core confirm_in_place.rs).
                let label = menu_text(if panel.row_confirm_is_armed(item) {
                    ghostex_gx_core::confirm_in_place::CONFIRM_IN_PLACE_LABEL
                } else {
                    item["label"].as_str().unwrap_or_default()
                });
                let icon = item["icon"]
                    .as_str()
                    .map(|icon| gpui_sidebar_command_icon_asset_path(Some(icon)).to_string());
                let icon_color = item["iconColor"]
                    .as_str()
                    .and_then(|color| u32::from_str_radix(color.trim_start_matches('#'), 16).ok())
                    .map(|color| {
                        if !light {
                            return color;
                        }
                        if item["icon"] == "star-filled" {
                            return 0xf6c944;
                        }
                        let channel =
                            |shift| ((color >> shift & 255u32) as f32 * 0.42).round() as u32;
                        channel(16) << 16 | channel(8) << 8 | channel(0)
                    })
                    .map(gpui::rgb)
                    .map(gpui::Hsla::from)
                    .unwrap_or(foreground);
                let image = item["imageDataUrl"].as_str().and_then(|value| {
                    super::images::agent_image(value, item["agentIcon"].as_str(), light)
                });
                let color = item["color"]
                    .as_str()
                    .and_then(|color| u32::from_str_radix(color.trim_start_matches('#'), 16).ok())
                    .map(gpui::rgb);
                // A workspace row draws its icon on a disc of its colour (`badge`), not as a glyph.
                let badge = item["badge"] == true;
                let icon = icon.filter(|_| !badge);
                let disabled = item["disabled"] == true;
                let heading = item["heading"] == true;
                // A menu's main action (a computer tile's Open screen, machines.rs) is filled in
                // the menu's text colour with its words and icon in the menu's own colour.
                let primary = item["primary"] == true;
                let primary_ink = gpui::Hsla {
                    a: 1.0,
                    ..background
                };
                let icon_color = if primary { primary_ink } else { icon_color };
                let selected = panel.selected == Some(item_index);
                // CDXC:Spaces 2026-12-09 WHY: a `current` row (the Space you are in, selectors.rs)
                // rests on the hover fill. The pointer and the keyboard cursor lay a second coat of
                // the same wash on it, so they still show on the tinted row.
                let current = item["current"] == true;
                let active_fill = if current {
                    gpui::Hsla {
                        a: 1.0 - (1.0 - hover.a) * (1.0 - hover.a),
                        ..hover
                    }
                } else {
                    hover
                };
                let confirm = item["secondary"]["confirm"] == true;
                let row_menu = item.get("rowMenu").is_some();
                let row_menu_open = menus_open_beside(&panels, panel_index, item_index);
                let row_height = panel.item_height(item);
                let row_bounds = Bounds {
                    origin: Point::new(bounds.left(), bounds.top() + px(offset * scale)),
                    size: gpui::size(bounds.size.width, px(row_height * scale)),
                };
                // Where the row is now, the list's scroll included, for a menu hung from it.
                let row_on_screen = Bounds {
                    origin: row_bounds.origin + Point::new(px(0.0), panel.scroll.offset().y),
                    size: row_bounds.size,
                };
                // CDXC:Accessibility 2026-11-19 WHY: a row without a role is left out of the
                // accessibility tree, so cua-driver (and VoiceOver) could press only the few rows
                // that had one; the release smoke test drives Move to New Group, Ungroup, Close
                // Group, Snooze, Park and Advanced from here. Headings stay out: they act on nothing.
                let order_value = super::menu_state::order_menu_command(item).is_some();
                let accessible_label = (!heading).then(|| match item["suffix"].as_str() {
                    Some(suffix) => format!("{label} {}", menu_text(suffix)),
                    None => label.clone(),
                });
                content = content.child(
                    h_flex()
                        .id(format!("native-menu-item-{panel_index}-{item_index}"))
                        .when_some(accessible_label, |row, name| {
                            row.role(gpui::Role::MenuItem)
                                .aria_label(name)
                                .on_a11y_action(gpui::AccessibleAction::Click, {
                                    let app = cx.entity().downgrade();
                                    move |_, window, cx| {
                                        let _ = app.update(cx, |app, cx| {
                                            app.activate_native_sidebar_menu_item(
                                                panel_index,
                                                item_index,
                                                row_bounds,
                                                true,
                                                window,
                                                cx,
                                            )
                                        });
                                    }
                                })
                        })
                        .w_full()
                        .min_h(px(row_height * scale))
                        .flex_shrink_0()
                        .px(px(10.0 * scale))
                        .gap(px(8.0 * scale))
                        .rounded(px(6.0 * scale))
                        .when(current, |row| row.bg(hover))
                        .when(selected, |row| row.bg(active_fill))
                        .when(item["callout"] == true, |row| {
                            let amber = gpui::rgb(0xD2A024);
                            row.py(px(8.0 * scale))
                                .bg(gpui::Rgba { a: 0.14, ..amber })
                                .border_1()
                                .border_color(gpui::Rgba { a: 0.45, ..amber })
                        })
                        .when(!disabled && !heading, |row| row.hover(move |row| row.bg(active_fill)))
                        .when(disabled, |row| row.opacity(0.42))
                        .when(heading, |row| row.text_size(px(11.0 * scale)).opacity(0.6))
                        .when(primary, |row| {
                            let fill = foreground;
                            row.bg(fill)
                                .text_color(primary_ink)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .when(selected || current, |row| row.opacity(0.9))
                                .when(!disabled, |row| row.hover(move |row| row.bg(gpui::Hsla { a: 0.88, ..fill })))
                        })
                        .when(item["danger"] == true, |row| {
                            row.text_color(chrome_color(0xff7b72, 0xd32f2f))
                        })
                        .when_some(icon, |row, icon| {
                            row.child(
                                gpui::svg()
                                    .path(icon)
                                    .text_color(icon_color)
                                    .size(px(16.0 * scale))
                                    .flex_shrink_0(),
                            )
                        })
                        .when_some(image, |row, image| {
                            row.child(
                                gpui::img(image)
                                    .size(px(16.0 * scale))
                                    .flex_shrink_0()
                                    // A Space logo keeps its tile's rounded corners (selectors.rs).
                                    .when(item["imageRounded"] == true, |image| {
                                        image.rounded(px(3.0 * scale))
                                    }),
                            )
                        })
                        .when_some(color, |row, color| {
                            if badge {
                                row.child(super::workspace_tile::workspace_badge(
                                    item["icon"].as_str().unwrap_or("home"),
                                    color.into(),
                                    16.0 * scale,
                                ))
                            } else {
                                row.child(div().size(px(14.0 * scale)).rounded_full().bg(color))
                            }
                        })
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .when(order_value, |row| row.w_full().justify_between())
                                        .gap(px(4.0 * scale))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                // A long suffix (Link to's "@owner's untitled
                                                // project") gives way before the label does.
                                                .when(item["suffix"].is_string(), |label| {
                                                    label.flex_shrink_0()
                                                })
                                                .child(label),
                                        )
                                        // A row's small chip ("New" on Import Chats...), in the
                                        // onboarding New chip's look: neutral, never a colour.
                                        .when_some(item["tag"].as_str(), |row, tag| {
                                            let light = crate::app::helpers::chrome_palette::chrome_uses_light_appearance();
                                            row.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(5.0 * scale))
                                                    .py(px(1.0 * scale))
                                                    .rounded(px(4.0 * scale))
                                                    .border_1()
                                                    .border_color(gpui::rgba(if light {
                                                        0x00000024
                                                    } else {
                                                        0xffffff24
                                                    }))
                                                    .bg(gpui::rgba(if light {
                                                        0x0000000a
                                                    } else {
                                                        0xffffff0f
                                                    }))
                                                    .text_size(px(11.0 * scale))
                                                    .child(ghostex_i18n::tr(tag).to_owned()),
                                            )
                                        })
                                        .when_some(item["suffix"].as_str(), |row, suffix| {
                                            row.child(
                                                div()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_ellipsis()
                                                    .opacity(if order_value { 0.8 } else { 0.6 })
                                                    .when(!order_value, |hint| hint.text_size(px(11.0 * scale)))
                                                    .child(menu_text(suffix)),
                                            )
                                        }),
                                )
                                .when_some(
                                    item["detail"].as_str().filter(|detail| !detail.is_empty()),
                                    |column, detail| {
                                        let callout = item["callout"] == true;
                                        column.child(
                                            div()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .when(callout, |note| {
                                                    note.line_clamp(2)
                                                        .text_size(px(11.0 * scale))
                                                        .line_height(px(15.0 * scale))
                                                        .opacity(0.85)
                                                })
                                                .when(!callout, |note| {
                                                    note.whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .text_size(px(11.0 * scale))
                                                        .opacity(0.6)
                                                })
                                                .child(menu_text(detail)),
                                        )
                                    },
                                ),
                        )
                        // A row's (i) (Remove Active projects' way back): its note as a
                        // tooltip on the icon alone, never a second line under the label.
                        .when_some(
                            item["info"]
                                .as_str()
                                .map(menu_text),
                            |row, info| {
                                row.child(self.native_sidebar_menu_info_button(
                                    format!("native-menu-info-{panel_index}-{item_index}"),
                                    info,
                                    foreground.opacity(0.55),
                                    hover,
                                    scale,
                                    cx,
                                ))
                            },
                        )
                        .when(item["supportsChat"] == true, |row| {
                            row.child(
                                gpui::svg()
                                    .path("titlebar/message-circle.svg")
                                    .size(px(14.0 * scale))
                                    .text_color(foreground.opacity(0.5)),
                            )
                        })
                        // A row's start button (the Unified filter's project rows): shown on the
                        // hovered or keyboard row, it closes the menu and runs its command.
                        .when_some(item.get("rowAction").cloned(), |row, action| {
                            let revealed = selected || row_menu_open;
                            let icon_path =
                                gpui_sidebar_command_icon_asset_path(action["icon"].as_str());
                            row.group(MENU_ROW_GROUP).child(
                                div()
                                    .id(format!("native-menu-action-{panel_index}-{item_index}"))
                                    .role(gpui::Role::Button)
                                    .aria_label(
                                        action["ariaLabel"].as_str().unwrap_or_default().to_owned(),
                                    )
                                    .flex_shrink_0()
                                    .size(px(SESSION_HOVER_BUTTON * scale))
                                    .mr(px(-6.0 * scale))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0 * scale))
                                    .hover(|button| button.bg(hover))
                                    .when(!revealed, |button| button.opacity(0.0))
                                    .group_hover(MENU_ROW_GROUP, |button| button.opacity(1.0))
                                    .child(
                                        gpui::svg()
                                            .path(icon_path)
                                            .size(px(SESSION_HOVER_ICON * scale))
                                            .text_color(foreground.opacity(0.55)),
                                    )
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(command) = action.get("command").cloned() {
                                            app.dismiss_native_sidebar_menu(cx);
                                            app.dispatch_native_sidebar_ui(command, cx);
                                        }
                                    })),
                            )
                        })
                        .when(row_menu, |row| {
                            let revealed = selected || row_menu_open;
                            row.child(
                                div()
                                    .id(format!("native-menu-more-{panel_index}-{item_index}"))
                                    .role(gpui::Role::Button)
                                    .aria_label(format!(
                                        "More for {}",
                                        item["rowMenu"]["label"].as_str().unwrap_or_default()
                                    ))
                                    .flex_shrink_0()
                                    .size(px(SESSION_HOVER_BUTTON * scale))
                                    // Beside the X as a session row's hover buttons sit together.
                                    .mr(px(-6.0 * scale))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0 * scale))
                                    .when(row_menu_open, |button| button.bg(hover))
                                    .hover(|button| button.bg(hover))
                                    .when(!revealed, |button| button.opacity(0.0))
                                    .group_hover(MENU_ROW_GROUP, |button| button.opacity(1.0))
                                    .child(
                                        gpui::svg()
                                            .path("titlebar/dots.svg")
                                            .size(px(SESSION_HOVER_ICON * scale))
                                            .text_color(foreground.opacity(0.55)),
                                    )
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.stop_propagation();
                                        app.open_native_sidebar_row_menu(
                                            panel_index,
                                            item_index,
                                            row_on_screen,
                                            None,
                                            cx,
                                        );
                                    })),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |app, event: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    app.open_native_sidebar_row_menu(
                                        panel_index,
                                        item_index,
                                        row_on_screen,
                                        Some(event.position.x + window_origin_x),
                                        cx,
                                    );
                                }),
                            )
                        })
                        .when_some(item.get("secondary"), |row, secondary| {
                            let label = menu_text(secondary["label"].as_str().unwrap_or_default());
                            let icon_only = label.is_empty();
                            let icon_path =
                                gpui_sidebar_command_icon_asset_path(secondary["icon"].as_str());
                            let armed = panel.row_is_armed(item);
                            // A button only the row under the pointer or the keyboard shows (the
                            // rail's ⋯ menu pins an unpinned row with it, app/sidebar_rail/menu.rs).
                            let hover_only = secondary["hoverOnly"] == true && !selected;
                            // Painted over its column rather than added and removed, so no row
                            // changes size as it appears.
                            let revealed = !confirm || armed || selected || row_menu_open;
                            let overlay = || {
                                div()
                                    .absolute()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                            };
                            row.child(
                                h_flex()
                                    .id(format!("native-menu-secondary-{panel_index}-{item_index}"))
                                    .role(gpui::Role::Button)
                                    .when_some(secondary["ariaLabel"].as_str(), |button, name| {
                                        button.aria_label(if armed {
                                            format!("Click again: {name}")
                                        } else {
                                            name.to_owned()
                                        })
                                    })
                                    .relative()
                                    .flex_shrink_0()
                                    .rounded(px(4.0 * scale))
                                    .hover(|button| button.bg(hover))
                                    .map(|button| {
                                        // A two-click button is a session row's hover button, its
                                        // icon centred on the tick's column: half the difference
                                        // between it and the 14px tick hangs past the row's padding.
                                        if confirm {
                                            button
                                                .size(px(SESSION_HOVER_BUTTON * scale))
                                                .justify_center()
                                                .mr(px((14.0 - SESSION_HOVER_BUTTON) / 2.0 * scale))
                                        } else {
                                            button.h(px(28.0 * scale))
                                        }
                                    })
                                    // An icon-only button (the workspace menu's new-window button)
                                    // is a square whose icon centre lines up with the checkmark
                                    // other rows show at the same right edge (14px wide, flush).
                                    .when(icon_only && !confirm, |button| {
                                        button
                                            .w(px(22.0 * scale))
                                            .justify_center()
                                            .mr(px(-4.0 * scale))
                                    })
                                    .when(!icon_only, |button| {
                                        button.px(px(5.0 * scale)).gap(px(3.0 * scale))
                                    })
                                    .when(armed, |button| {
                                        let red = gpui::rgb(0xdc2626);
                                        button.bg(red).hover(move |button| button.bg(red))
                                    })
                                    .map(|button| {
                                        let icon_size =
                                            if confirm { SESSION_HOVER_ICON } else { 14.0 };
                                        let icon =
                                            gpui::svg().path(icon_path).size(px(icon_size * scale));
                                        if confirm {
                                            button
                                                .when(item["checked"] == true, |button| {
                                                    button.child(
                                                        overlay()
                                                            .when(revealed, |tick| {
                                                                tick.opacity(0.0)
                                                            })
                                                            .group_hover(MENU_ROW_GROUP, |tick| {
                                                                tick.opacity(0.0)
                                                            })
                                                            .child(titlebar_svg_icon(
                                                                "titlebar/check.svg",
                                                                14.0 * scale,
                                                                foreground,
                                                            )),
                                                    )
                                                })
                                                .child(
                                                    overlay()
                                                        .when(!revealed, |mark| mark.opacity(0.0))
                                                        .group_hover(MENU_ROW_GROUP, |mark| {
                                                            mark.opacity(1.0)
                                                        })
                                                        .child(icon.text_color(if armed {
                                                            gpui::white()
                                                        } else {
                                                            foreground.opacity(0.55)
                                                        })),
                                                )
                                        } else {
                                            button.child(icon.text_color(foreground))
                                        }
                                    })
                                    .when(!icon_only, |button| button.child(label))
                                    .when(hover_only, |button| {
                                        button.opacity(0.0).group_hover(MENU_ROW_GROUP, |button| {
                                            button.opacity(1.0)
                                        })
                                    })
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.stop_propagation();
                                        app.activate_native_sidebar_menu_secondary(
                                            panel_index,
                                            item_index,
                                            cx,
                                        );
                                    })),
                            )
                        })
                        // A button that takes two clicks stands down as the pointer leaves, and
                        // shows while the pointer is on its row.
                        .when(row_menu && !confirm, |row| row.group(MENU_ROW_GROUP))
                        // CDXC:Sidebar 2026-11-21 WHY:
                        // User: hovering a rail ⋯ row should show an outline pin at its right; the
                        // click target worked but the icon stayed invisible, because its row was no
                        // hover group (only rows with a row menu or a two-click button were), so
                        // the button's group hover never fired. A hover-only button's row is one.
                        .when(
                            item["secondary"]["hoverOnly"] == true && !row_menu && !confirm,
                            |row| row.group(MENU_ROW_GROUP),
                        )
                        .when(confirm, |row| {
                            row.group(MENU_ROW_GROUP).on_hover(cx.listener(
                                move |app, hovered: &bool, _, cx| {
                                    if !*hovered {
                                        app.disarm_native_sidebar_menu_row(panel_index, None, cx);
                                    }
                                },
                            ))
                        })
                        .when(item["checked"] == true && !confirm, |row| {
                            row.child(titlebar_svg_icon(
                                "titlebar/check.svg",
                                14.0 * scale,
                                foreground,
                            ))
                        })
                        .when(
                            item.get("children").is_some()
                                || item["command"]["type"] == "sessionAccounts"
                                    && item["command"]["action"] == "load",
                            |row| {
                                row.child(titlebar_svg_icon(
                                    "titlebar/chevron-right.svg",
                                    14.0 * scale,
                                    foreground,
                                ))
                            },
                        )
                        .on_click(cx.listener(move |app, _, window, cx| {
                            cx.stop_propagation();
                            app.activate_native_sidebar_menu_item(
                                panel_index,
                                item_index,
                                row_bounds,
                                true,
                                window,
                                cx,
                            );
                        })),
                );
                offset += row_height;
            }
            // The bar shows only while the rows scroll, like the agent picker's (new_thread_picker.rs).
            let scrollbar = Scrollbar::vertical(&panel.scroll)
                .mode(ScrollbarMode::Scrolling)
                .thickness(px(crate::app::consts::TITLEBAR_DROPDOWN_SCROLLBAR_WIDTH));
            layers = layers.child(
                div()
                    .absolute()
                    .left(relative.x)
                    .top(relative.y)
                    .when(fill_window, |panel| panel.size_full())
                    .map(|layer| match &panel.search {
                        Some(search) => layer.child(
                            v_flex()
                                .id(format!("native-sidebar-menu-search-{panel_index}"))
                                .w(bounds.size.width)
                                .map(|column| {
                                    if fill_window {
                                        column.h_full()
                                    } else {
                                        column.h(bounds.size.height)
                                    }
                                })
                                .occlude()
                                .relative()
                                .rounded(px(
                                    crate::app::window::native_modal_kit::UI_RADIUS_PANEL * scale
                                ))
                                .border_1()
                                .border_color(titlebar_popup_menu_border_color())
                                .bg(surface)
                                .overflow_hidden()
                                .children(backdrop)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .h(px(SIDEBAR_MENU_SEARCH_HEIGHT * scale))
                                        .flex_shrink_0()
                                        .px(px(6.0 * scale))
                                        .pt(px(6.0 * scale))
                                        .pb(px(2.0 * scale))
                                        .child(
                                            modal_typed_filter_field(
                                                light,
                                                surface.into(),
                                                &search.query,
                                                &search.placeholder,
                                                foreground.into(),
                                                foreground.opacity(0.6).into(),
                                                14.0 * scale,
                                                16.0 * scale,
                                            )
                                            .h(px(32.0 * scale))
                                            .text_size(px(13.0 * scale)),
                                        ),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_h_0()
                                        .child(content)
                                        .child(scrollbar),
                                ),
                        ),
                        None => layer.children(backdrop).child(content).child(scrollbar),
                    }),
            );
        }
        Some((
            layers,
            Bounds::from_corners(Point::new(left, top), Point::new(right, bottom)),
        ))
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
                if let Some(command) = back {
                    app.dispatch_native_sidebar_ui(command, cx);
                } else {
                    app.close_native_sidebar_menu(window, cx);
                }
            }
            "left" => {
                if menu.panels.len() > 1 {
                    let len = menu.panels.len() - 1;
                    truncate_panels(menu, len);
                    // The parent row keeps the keyboard cursor but no longer owns a panel,
                    // so Right reopens the submenu instead of finding it already open.
                    if let Some(panel) = menu.panels.last_mut() {
                        panel.child_item = None;
                    }
                } else if let Some(items) = menu.panels[0].pages.pop() {
                    menu.panels[0].replace_items(items);
                } else if let Some(command) = back {
                    app.dispatch_native_sidebar_ui(command, cx);
                }
            }
            "up" | "down" | "home" | "end" => {
                if let Some(panel) = menu.panels.last_mut() {
                    panel.move_selection(key);
                }
            }
            "enter" | "space" | "right" => {
                let panel_index = menu.panels.len() - 1;
                let panel = &menu.panels[panel_index];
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
fn menu_text(text: &str) -> String {
    crate::app::screenshot_mode::masked_string(ghostex_i18n::tr(text))
}
