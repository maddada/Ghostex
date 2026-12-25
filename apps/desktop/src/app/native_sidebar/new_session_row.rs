//! The New session row under the sidebar's top row, in the Project and the Unified sidebar alike
//! (and so in the floating panel of a hidden sidebar, and with bots showing): one wide button
//! across the row, and at its end an arrow with a menu of everything else to start.
//!
//! CDXC:Sidebar 2026-12-25 DECISION:
//! User: "i want "New session" to have a dropdown next to it", and of its menu: "make the width of this dropdown match the actual button if possible (if the text of those won't be cut off)". The rows are gx-core's `new_session_menu`. This brings back the arrow the user had removed on 2026-11-24; what they said then of the button itself stays:
//! Clicking it (and Cmd+N) creates a Native draft directly in the open session's project (or Main Hub when none is
//! open), selects it under that project's Drafts, and opens its empty chat, with no picker.
//! The button keeps the usage cards' neutral fills (`usage_card_fills`, native_sidebar/usage.rs)
//! and shows its shortcut on hover or keyboard focus so resting width never shifts.
//! SEE-ALSO: native_sidebar/render.rs and selectors.rs (where the row goes), native_sidebar/unified/header.rs, apps/gpui-web/src/app/web_host/new_thread_picker.rs (the web build's `start_new_agent_session`).
//!
//! CDXC:Sidebar 2026-12-24 DECISION:
//! User, asked what New session should do while the sidebar shows one project: "only when no chat is open". The 2026-11-24 rule above stays while a chat is open; with none open and the sidebar filtered to one project, it starts in that project instead of Main Hub. The rule is gx-core's `filtered_new_session_target` (unified_sidebar/choices.rs), for the desktop, the web build and the phone.
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use gpui_component::{ElementExt as _, h_flex};

use ghostex_gx_core::{menu_to_json, new_session_menu};

use super::appearance::SidebarAppearance;
use super::menus::{
    MenuOwner, SidebarMenuOpener, label_menu_hotkeys, press_position, record_menu_owner,
};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

/// The row's height before the zoom: the top rows' shared button height (navigation.rs). Its side
/// padding is the sidebar's side insets (`native_sidebar_side_insets`).
const ROW_HEIGHT: f32 = super::navigation::SIDEBAR_TOP_ROW_BUTTON_HEIGHT;
/// The button's corner radius and side padding.
const BUTTON_RADIUS: f32 = super::navigation::SIDEBAR_TOP_ROW_BUTTON_RADIUS;
const LABEL_PADDING: f32 = 10.0;
/// The button's least width that still fits its icon, "New session" and the shortcut; below
/// it the shortcut is left off (the tooltip still names it).
const LABEL_WITH_KEY_MIN_WIDTH: f32 = 150.0;
/// The arrow's width, and the line between it and the button.
const ARROW_WIDTH: f32 = 26.0;
const ARROW_GAP: f32 = 1.0;

/// The words on the button.
const LABEL: &str = "New session";
/// The button's focus stop and its hover group, which shows the shortcut.
const START_STOP: &str = "new-session:start";
const START_GROUP: &str = "native-sidebar-new-session-start";
/// The arrow's focus stop, and what its menu is told apart by.
const MENU_STOP: &str = "new-session:menu";
/// The arrow's name.
const MENU_LABEL: &str = "Start something else";

/// The width the button gets in a sidebar `sidebar_width` wide with these side insets, at
/// `scale`.
fn button_width(
    sidebar_width: f32,
    insets: super::navigation::SidebarSideInsets,
    scale: f32,
) -> f32 {
    (sidebar_width - insets.left - insets.right) / scale - ARROW_WIDTH - ARROW_GAP
}

/// Whether the sidebar draws the New session row (`sidebarShowNewSessionButton`, on by default).
///
/// CDXC:Sidebar 2026-12-07 DECISION:
/// The reporter of #1353 opens sessions per project or group and could not tell where the wide button's session would land, so they asked to hide it ("Cmd+N can stay"). Settings > Sidebar > New session button turns the row off in the Project and the Unified sidebar (and so in the hidden sidebar's floating panel); Cmd+N still starts a session as the button did, and the keyboard's landing falls back to the first row when the button is gone.
pub(crate) fn new_session_button_shown(hud: &serde_json::Value) -> bool {
    hud["settings"]["sidebarShowNewSessionButton"].as_bool() != Some(false)
}

/// The shortcut the button shows: Cmd+N (`createAgentSession`). The browser build owns Cmd+N, so it shows none.
fn start_shortcut() -> Option<String> {
    if cfg!(ghostex_web) {
        return None;
    }
    crate::gpui_configured_hotkey_label("createAgentSession")
}

impl GhostexGpuiApp {
    /// The New session row: the button and its arrow, as wide as the sidebar.
    pub(in crate::app::native_sidebar) fn render_native_sidebar_new_session_row(
        &self,
        appearance: &SidebarAppearance,
        window: &gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let tooltip_delay = appearance.tooltip_delay;
        let tooltips = self.native_sidebar.pointer_inside;
        let sidebar_width = match f32::from(self.native_sidebar.bounds.size.width) {
            0.0 => self.sidebar_width,
            width => width,
        };
        let insets = self.native_sidebar_side_insets(scale);
        let label = ghostex_i18n::tr(LABEL);
        let width = button_width(sidebar_width, insets, scale);
        let configured_key = start_shortcut();
        let key_size = 11.5 * scale;
        let room = width - 2.0 * LABEL_PADDING - 15.0 - 8.0;
        let label_width = super::tooltips::text_width(window, label, 13.0 * scale) / scale;
        // The shortcut gives way to the label: a narrow button leaves it to the tooltip.
        let shortcut = configured_key.as_deref().filter(|key| {
            let key_width = super::tooltips::text_width(window, key, key_size) / scale + 8.0;
            width >= LABEL_WITH_KEY_MIN_WIDTH && label_width + key_width <= room
        });
        let aria = match &configured_key {
            Some(key) => format!("{label} ({key})"),
            None => label.to_string(),
        };
        // At hover the wide button already shows its shortcut. Only supply what didn't fit.
        let cut = label_width > room;
        let tip = crate::app::window::native_modal_kit::button_tooltip(
            if cut { "" } else { label },
            label,
            if shortcut.is_some() {
                ""
            } else {
                configured_key.as_deref().unwrap_or_default()
            },
        );
        // The usage section's own card fills (usage.rs), so the button is the same neutral surface
        // as those cards in light and dark, with glass on or off.
        let fills = super::usage::usage_card_fills(appearance.light);
        // The shortcut shows only while the pointer is over the button or it has the keyboard; at
        // rest it keeps its room, drawn clear, so the label never moves.
        let stops = &self.native_sidebar.focus_stops;
        let focused = stops.recording()
            && stops
                .handle(&gpui::SharedString::new_static(START_STOP), cx)
                .is_focused(window);
        let start = h_flex()
            .id("native-sidebar-new-session")
            .group(START_GROUP)
            .role(gpui::Role::Button)
            .aria_label(aria)
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(LABEL_PADDING * scale))
            .gap(px(8.0 * scale))
            .rounded_l(px(BUTTON_RADIUS * scale))
            .bg(fills.rest)
            .hover(|button| button.bg(fills.hover))
            .active(|button| button.bg(fills.open))
            .child(titlebar_svg_icon(
                "titlebar/plus.svg",
                15.0 * scale,
                appearance.chrome_icon,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(titlebar_project_text_color())
                    .child(label),
            )
            .children(shortcut.map(|key| {
                /*
                CDXC:Sidebar 2026-11-11 WHY:
                The hint shows through its opacity, not its text colour: GPUI shapes text, colour included, while it lays the frame out, before this frame's group hover is known, so a group-hover text colour never reached it and the hint stayed hidden on hover. Opacity is applied when the frame is painted, where the group hover is known, as it is for the button's hover fill.
                */
                div()
                    .flex_shrink_0()
                    .text_size(px(key_size))
                    .text_color(appearance.muted)
                    .opacity(if focused { 1.0 } else { 0.0 })
                    .group_hover(START_GROUP, |key| key.opacity(1.0))
                    .child(key.to_owned())
            }))
            .when_some(tip.filter(|_| tooltips), |button, tip| {
                button.managed_discrete_tooltip_with_placement(
                    ManagedTooltipPlacement::BelowLeft,
                    tooltip_delay,
                    tip,
                )
            })
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.start_new_agent_session(cx);
            }));
        // Focus stop of the sidebar's focus order; the row sits above the list in both sidebars.
        let start = self.sidebar_focus_stop(
            start,
            START_STOP,
            super::focus_order::SidebarStopPlace::Fixed,
            appearance,
            cx,
        );
        let row_bounds = MenuOwner::default();
        let owner = row_bounds.clone();
        let open = self
            .native_sidebar
            .menu
            .as_ref()
            .is_some_and(|menu| menu.opened_by(MENU_STOP));
        let menu_label = ghostex_i18n::tr(MENU_LABEL);
        let arrow = h_flex()
            .id("native-sidebar-new-session-menu")
            .role(gpui::Role::Button)
            .aria_label(menu_label)
            .flex_shrink_0()
            .justify_center()
            .w(px(ARROW_WIDTH * scale))
            .h_full()
            .rounded_r(px(BUTTON_RADIUS * scale))
            .bg(if open { fills.open } else { fills.rest })
            .hover(|button| button.bg(fills.hover))
            .active(|button| button.bg(fills.open))
            .child(titlebar_svg_icon(
                "titlebar/chevron-down.svg",
                14.0 * scale,
                appearance.chrome_icon,
            ))
            .when(tooltips && !open, |button| {
                button.managed_discrete_tooltip_with_placement(
                    ManagedTooltipPlacement::BelowLeft,
                    tooltip_delay,
                    move |window, cx| {
                        super::tooltips::sidebar_style_tooltip(menu_label.to_string(), window, cx)
                    },
                )
            })
            .on_click(
                cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    app.open_new_session_menu(owner.get(), event, scale, window, cx);
                }),
            );
        let arrow = self.sidebar_focus_stop(
            arrow,
            MENU_STOP,
            super::focus_order::SidebarStopPlace::Fixed,
            appearance,
            cx,
        );
        h_flex()
            .w_full()
            .flex_shrink_0()
            .pl(px(insets.left))
            .pr(px(insets.right))
            .child(
                h_flex()
                    .on_prepaint(record_menu_owner(&row_bounds))
                    .flex_1()
                    .min_w_0()
                    .gap(px(ARROW_GAP * scale))
                    .h(px(ROW_HEIGHT * scale))
                    .rounded(px(BUTTON_RADIUS * scale))
                    .text_size(px(13.0 * scale))
                    .font_weight(FontWeight::NORMAL)
                    .child(start)
                    .child(arrow),
            )
            .into_any_element()
    }

    /// The arrow's menu, under the whole row and as wide as it.
    fn open_new_session_menu(
        &mut self,
        row: Option<gpui::Bounds<gpui::Pixels>>,
        event: &gpui::ClickEvent,
        scale: f32,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(row) = row else {
            return;
        };
        let settings = &self.gx_store.sidebar_list.last_inputs.settings;
        let mut items = menu_to_json(&new_session_menu(settings));
        label_menu_hotkeys(&mut items);
        items[0]["menuButtonWidth"] = (f32::from(row.size.width) / scale).into();
        let opener = SidebarMenuOpener::below(row).toggled_by(MENU_STOP, press_position(event));
        Self::show_native_sidebar_menu_from(&items, opener, scale, window, cx);
    }
}
