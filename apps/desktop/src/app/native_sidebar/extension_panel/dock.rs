//! The split sidebar's lower part: a sidebar extension's mode below the Projects list (gx-core
//! `ExtensionDock`), with the line above it to drag, a title that folds it, and a button for each
//! extension moved there.
//!
//! CDXC:Extensions 2026-12-18 WHY:
//! The line is shaped like the resize rails (render/resize_rail.rs: a strip reaching a few points
//! either side, a hover line), so it is caught like every other rail; it is a real 1px row between
//! the list and the panel, never an overlap. It is drawn here rather than with the rails' helpers
//! because the web build compiles this folder and not those. While it is dragged the panel follows a height held here, and the store gets the end
//! height once, on release: a write per pointer move would rebuild the sidebar's state each time.

use ghostex_gx_core::extension_panel::{ExtensionDockView, ExtensionModeButton};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, px, relative,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::{Value, json};

use super::icons::panel_icon;
use super::mode::mode_badge;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::window::native_modal_kit::app_vertical_scrollbar;

/// The title row's height before zoom.
const TITLE_HEIGHT: f32 = 30.0;
/// A drag that leaves less than this (points before zoom, title included) folds the panel.
const FOLD_BELOW: f32 = 64.0;
/// The most of the split the panel takes; the Projects list keeps the rest.
const MAX_SHARE: f32 = 0.8;
/// How far the line's grab strip reaches into the list and the panel, in window points
/// (`RESIZE_RAIL_GRAB_REACH`, the resize rails').
const GRAB_REACH: f32 = 4.0;

/// A drag of the line above the panel, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ExtensionDockDrag {
    start_y: f32,
    start_height: f32,
    height: f32,
}

impl GhostexGpuiApp {
    /// The Projects list with the panel below it, or the list alone while nothing is docked.
    /// `list` is the list's own slot (its scroll view, fade and scrollbar).
    pub(crate) fn wrap_native_sidebar_extension_dock(
        &self,
        panel: Option<AnyElement>,
        list: impl IntoElement,
    ) -> AnyElement {
        match panel {
            Some(panel) => v_flex()
                .id("native-sidebar-split")
                .w_full()
                .flex_1()
                .min_h_0()
                .on_prepaint(super::super::menus::record_menu_owner(
                    &self.native_sidebar.extension_dock_area,
                ))
                .child(list)
                .child(panel)
                .into_any_element(),
            None => list.into_any_element(),
        }
    }

    /// The panel below the Projects list: the line, the title, and the extension's panel.
    pub(crate) fn render_native_sidebar_extension_dock(
        &self,
        dock: &ExtensionDockView,
        insets: (f32, f32),
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let title_height = TITLE_HEIGHT * scale;
        let line = 1.0;
        let drag = self.native_sidebar.extension_dock_drag;
        // While dragged, the panel is as tall as the pointer says; a height under the fold
        // threshold shows folded, as it will be once released.
        let (folded, height) = match drag {
            Some(drag) => (
                drag.height < FOLD_BELOW * scale,
                drag.height.max(title_height),
            ),
            None => (dock.folded, dock.height * scale),
        };
        let height = if folded {
            title_height + line
        } else {
            height.max(title_height) + line
        };
        let active = &dock.active;
        let extension_id = active.extension_id.clone();
        let fold_to = !dock.folded;
        let title_spoken = format!(
            "{}, {}",
            active.title,
            if folded { "folded" } else { "open" }
        );
        let title_menu = dock_title_menu(&extension_id, dock.folded);
        let title_group = SharedString::from("native-sidebar-extension-dock-title");
        let title = h_flex()
            .id("native-sidebar-extension-dock-title")
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(title_spoken))
            .aria_expanded(!folded)
            .flex_none()
            .w_full()
            .min_w_0()
            .h(px(title_height))
            .pl(px(insets.0 + 6.0 * scale))
            .pr(px(insets.1 + 4.0 * scale))
            .gap(px(6.0 * scale))
            .cursor_default()
            .hover(|row| row.bg(appearance.hover))
            .child(
                gpui::svg()
                    .path(crate::COMMAND_ICON_CHEVRON_RIGHT)
                    .size(px(14.0 * scale))
                    .flex_shrink_0()
                    .text_color(appearance.muted)
                    .with_transformation(gpui::Transformation::rotate(gpui::percentage(
                        if folded { 0.0 } else { 0.25 },
                    ))),
            )
            .group(title_group.clone())
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_shrink_0()
                    .children(panel_icon(
                        Some(active.icon.as_deref().unwrap_or("puzzle")),
                        &active.extension_id,
                        15.0 * scale,
                        appearance.chrome_icon,
                    ))
                    // With no switcher, a folded panel's badge sits on its title's icon.
                    .children(
                        (dock.buttons.len() == 1)
                            .then(|| dock.buttons[0].badge.as_ref())
                            .flatten()
                            .map(|badge| mode_badge(badge, &title_group, appearance)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(active.title.clone()),
            )
            // One extension needs no switcher: its title already names it.
            .when(dock.buttons.len() > 1, |row| {
                row.children(
                    dock.buttons
                        .iter()
                        .map(|button| self.render_dock_switch_button(button, appearance, cx)),
                )
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.dispatch_native_sidebar_ui(
                    json!({"type": "extensionDock", "op": "fold", "folded": fold_to}),
                    cx,
                );
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    Self::show_native_sidebar_context_menu(
                        &title_menu,
                        None,
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                }),
            );
        let body = (!folded).then(|| {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    div()
                        .id("native-sidebar-extension-dock-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.native_sidebar.extension_dock_scroll)
                        .pl(px(insets.0))
                        .pr(px(insets.1 + 4.0 * scale))
                        .pb(px(8.0 * scale))
                        .child(self.render_native_extension_surface(
                            active, "sidebar", false, appearance, cx,
                        )),
                )
                .child(
                    app_vertical_scrollbar(&self.native_sidebar.extension_dock_scroll)
                        .id("native-sidebar-extension-dock-scrollbar"),
                )
        });
        let hovered = self.native_sidebar.extension_dock_rail_hovered || drag.is_some();
        // The line between the list and the panel, with a grab strip reaching a few points into
        // both, drawn deferred so it sits above them (the resize rails' shape, render/resize_rail.rs).
        let strip = div()
            .id("native-sidebar-extension-dock-grab")
            .absolute()
            .left_0()
            .right_0()
            .top(px(-GRAB_REACH))
            .h(px(GRAB_REACH * 2.0 + line))
            .occlude()
            .cursor_ns_resize()
            .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
                if app.native_sidebar.extension_dock_rail_hovered != *hovered {
                    app.native_sidebar.extension_dock_rail_hovered = *hovered;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let start_y = f32::from(event.position.y);
                    // A saved height taller than the cap is drawn at the cap, so the drag starts
                    // from what is on screen.
                    let start_height = (height - line).min(app.extension_dock_max_height());
                    app.native_sidebar.extension_dock_drag = Some(ExtensionDockDrag {
                        start_y,
                        start_height,
                        height: start_height,
                    });
                    cx.notify();
                }),
            )
            .when(hovered, |strip| {
                strip.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(GRAB_REACH - 0.5))
                        .h(px(2.0))
                        .bg(if appearance.light {
                            gpui::rgb(0x93c5fd)
                        } else {
                            gpui::rgb(0xffffff)
                        }),
                )
            });
        let rail = div()
            .id("native-sidebar-extension-dock-line")
            .relative()
            .flex_none()
            .w_full()
            .h(px(line))
            .bg(appearance.hover)
            .child(gpui::deferred(strip));
        let view = cx.entity();
        v_flex()
            .id("native-sidebar-extension-dock")
            .role(gpui::Role::Group)
            .aria_label(SharedString::from(active.title.clone()))
            .relative()
            .flex_none()
            .w_full()
            .h(px(height))
            .max_h(relative(MAX_SHARE))
            .child(rail)
            .child(title)
            .children(body)
            // The drag follows the pointer anywhere in the window until the button comes up,
            // as the sidebar's own line does (render/resize_rail.rs).
            .when(drag.is_some(), |panel| {
                panel.child(
                    gpui::canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            let move_view = view.clone();
                            window.on_mouse_event(
                                move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                                    if phase.bubble() {
                                        move_view.update(cx, |app, cx| {
                                            app.move_native_extension_dock_drag(event, cx)
                                        });
                                    }
                                },
                            );
                            let up_view = view.clone();
                            window.on_mouse_event(
                                move |event: &gpui::MouseUpEvent, phase, _, cx| {
                                    if phase.bubble() && event.button == MouseButton::Left {
                                        up_view.update(cx, |app, cx| {
                                            app.end_native_extension_dock_drag(scale, cx)
                                        });
                                    }
                                },
                            );
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .into_any_element()
    }

    /// One extension's button in the panel's title: its icon, filled while it is the one shown.
    fn render_dock_switch_button(
        &self,
        button: &ExtensionModeButton,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let selected = button.selected;
        let tooltip = button.title.clone();
        let group = SharedString::from(format!("extension-dock-{}", button.extension_id));
        let extension_id = button.extension_id.clone();
        let menu = dock_title_menu(&button.extension_id, false);
        let menu = Value::Array(
            menu.as_array()
                .into_iter()
                .flatten()
                .filter(|item| item["command"]["op"] == "undock")
                .cloned()
                .collect(),
        );
        div()
            .id(SharedString::from(format!(
                "native-sidebar-extension-dock-switch-{}",
                button.extension_id
            )))
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(format!("Show {}", button.title)))
            .aria_selected(selected)
            .group(group.clone())
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(22.0 * scale))
            .rounded(px(5.0 * scale))
            .cursor_default()
            .when(selected, |button| button.bg(appearance.selected))
            .when(!selected, |button| {
                button.hover(|button| button.bg(appearance.hover))
            })
            .children(panel_icon(
                Some(button.icon.as_deref().unwrap_or("puzzle")),
                &button.extension_id,
                14.0 * scale,
                if selected {
                    appearance.foreground
                } else {
                    appearance.chrome_icon
                },
            ))
            .children(
                button
                    .badge
                    .as_ref()
                    .map(|badge| mode_badge(badge, &group, appearance)),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.dispatch_native_sidebar_ui(
                    json!({"type": "extensionDock", "op": "select", "extensionId": extension_id}),
                    cx,
                );
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    Self::show_native_sidebar_context_menu(
                        &menu,
                        None,
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                }),
            )
            .managed_discrete_tooltip_with_placement(
                ManagedTooltipPlacement::Right,
                appearance.tooltip_delay,
                move |window, cx| {
                    crate::app::native_sidebar::tooltips::sidebar_style_tooltip(
                        tooltip.clone(),
                        window,
                        cx,
                    )
                },
            )
            .into_any_element()
    }

    /// The panel's tallest height: its share of the split area.
    fn extension_dock_max_height(&self) -> f32 {
        self.native_sidebar
            .extension_dock_area
            .get()
            .map(|area| f32::from(area.size.height) * MAX_SHARE)
            .unwrap_or(f32::MAX)
            .max(0.0)
    }

    fn move_native_extension_dock_drag(
        &mut self,
        event: &gpui::MouseMoveEvent,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(mut drag) = self.native_sidebar.extension_dock_drag else {
            return;
        };
        if !event.dragging() {
            self.native_sidebar.extension_dock_drag = None;
            cx.notify();
            return;
        }
        let height = (drag.start_height + drag.start_y - f32::from(event.position.y))
            .clamp(0.0, self.extension_dock_max_height());
        if (height - drag.height).abs() >= 0.5 {
            drag.height = height;
            self.native_sidebar.extension_dock_drag = Some(drag);
            cx.notify();
        }
    }

    /// The release keeps the height, or folds the panel when it was dragged nearly shut (its
    /// height before the drag stays for when it opens again).
    fn end_native_extension_dock_drag(&mut self, scale: f32, cx: &mut gpui::Context<Self>) {
        let Some(drag) = self.native_sidebar.extension_dock_drag.take() else {
            return;
        };
        let command = if (drag.height - drag.start_height).abs() < 1.0 {
            None
        } else if drag.height < FOLD_BELOW * scale {
            Some(json!({"type": "extensionDock", "op": "fold", "folded": true}))
        } else {
            let height = (drag.height / scale.max(0.1)).round() as u32;
            Some(json!({"type": "extensionDock", "op": "height", "height": height}))
        };
        if let Some(command) = command {
            self.dispatch_native_sidebar_ui(command, cx);
        }
        cx.notify();
    }
}

/// The title's right-click menu: fold or open the panel, and move the extension shown back to
/// its button at the top.
fn dock_title_menu(extension_id: &str, folded: bool) -> Value {
    json!([
        {
            "label": if folded { "Open" } else { "Fold" },
            "icon": if folded { "chevronDown" } else { "chevronUp" },
            "command": {"type": "extensionDock", "op": "fold", "folded": !folded},
        },
        {
            "label": "Move Back to the Top",
            "icon": "arrowUp",
            "command": {"type": "extensionDock", "op": "undock", "extensionId": extension_id},
        },
    ])
}

/// The mode button's right-click menu at the top: move the extension below the Projects list.
pub(super) fn mode_button_menu(extension_id: &str) -> Value {
    json!([
        {
            "label": "Show Below Projects",
            "icon": "panelBottom",
            "command": {"type": "extensionDock", "op": "dock", "extensionId": extension_id},
        },
    ])
}
