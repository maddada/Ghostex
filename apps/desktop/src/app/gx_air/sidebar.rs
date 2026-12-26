//! The sidebar's frame: the window's corner, the Inbox and Gx AI, the list of projects, and the row
//! at the bottom. It is drawn in Gx Max's sidebar's place, so docking, dragging it wider, its menus
//! and the keyboard are the same code.

use ghostex_gx_core::{
    ADD_PROJECT_ACTION, GX_AIR_MESSAGE_TYPE, MENU_PANEL_HELP, MENU_PANEL_MESSAGE_TYPE,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px, rgb, size,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::consts::{
    COMMAND_ICON_CHEVRON_DOWN, COMMAND_ICON_CHEVRON_RIGHT, WORKAREA_HEADER_HEIGHT,
};
use crate::app::helpers::{
    chrome_ink, sidebar_chrome_fill, sidebar_toggle_leading_x, titlebar_svg_icon,
};
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::menus::{MenuOwner, press_position, record_menu_owner};
use crate::app::native_sidebar::model::NativeSidebarSnapshot;
use crate::app::native_sidebar::status::QUESTION_COLOR;
use crate::app::native_sidebar::tooltips::sidebar_style_tooltip;
use crate::app::render::window_drag_region::window_drag_region;

/// How far a row's fill stays from the sidebar's edges.
pub(super) const ROW_INSET: f32 = 10.0;
pub(super) const ROW_RADIUS: f32 = 12.0;
/// The height of the search and + buttons.
const CORNER_BUTTON: f32 = 28.0;

/// What the row at the bottom opens.
fn bottom_menu() -> Value {
    json!([
        { "label": "Settings", "icon": "settings", "command": { "type": "sidebarAction", "action": "settings" } },
        { "label": "Connect a Phone", "icon": "devices", "command": { "type": "sidebarAction", "action": "remoteSetup" } },
        { "label": "Ask Ghostex AI", "icon": "help-circle", "command": {
            "type": "command", "message": { "type": MENU_PANEL_MESSAGE_TYPE, "panel": MENU_PANEL_HELP } } },
        { "separator": true },
        { "label": "Switch to Gx Max", "icon": "switch-horizontal", "command": {
            "type": "command", "message": { "type": GX_AIR_MESSAGE_TYPE, "on": false } } },
    ])
}

pub(super) fn label(text: impl Into<SharedString>, appearance: &SidebarAppearance) -> gpui::Div {
    div()
        .text_size(px(12.0 * appearance.scale))
        .text_color(appearance.muted)
        .child(text.into())
}

impl GhostexGpuiApp {
    pub(crate) fn render_gx_air_sidebar(
        &mut self,
        snapshot: &NativeSidebarSnapshot,
        entry: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.gx_air_drawn();
        let appearance = SidebarAppearance::from_hud(&snapshot.hud, window);
        let scale = appearance.scale;
        let view = cx.entity();
        let list = self.gx_air.sidebar.list.clone();
        let open_row = match self.inbox_showing() {
            true => None,
            false => self.gx_air_open_row_id(),
        };
        let projects = list
            .projects
            .iter()
            .map(|project| {
                self.render_gx_air_project(project, open_row.as_deref(), &appearance, cx)
            })
            .collect::<Vec<_>>();
        let archived_open = self.gx_air.sidebar.archived_open;
        let archived = list
            .archived
            .iter()
            .filter(|_| archived_open)
            .map(|project| {
                self.render_gx_air_project(project, open_row.as_deref(), &appearance, cx)
            })
            .collect::<Vec<_>>();
        v_flex()
            .on_children_prepainted(move |bounds, window, cx| {
                let (Some(first), Some(last)) = (bounds.first(), bounds.get(3)) else {
                    return;
                };
                let bounds = Bounds {
                    origin: first.origin,
                    size: size(first.size.width, last.bottom() - first.top()),
                };
                view.update(cx, |app, cx| {
                    app.native_sidebar.bounds = bounds;
                    app.reveal_focused_native_sidebar_stop(scale, None, window, cx);
                });
            })
            .id("gx-air-sidebar")
            .role(gpui::Role::Navigation)
            .aria_label("Sidebar")
            .on_key_down(cx.listener(Self::native_sidebar_keyboard_key_down))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|app, event: &gpui::MouseDownEvent, window, cx| {
                    app.dismiss_native_sidebar_menu_by_press(event.position, window, cx);
                }),
            )
            .relative()
            .size_full()
            .min_h_0()
            .bg(sidebar_chrome_fill(appearance.glass, 180.0))
            .text_color(appearance.foreground)
            .font_family(crate::ui_fonts::UI_FONT)
            // `on_children_prepainted` counts on these four coming first.
            .child(self.render_gx_air_corner(&appearance, cx))
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(ROW_INSET * scale))
                    .child(self.render_gx_air_inbox_row(&appearance, cx))
                    .child(self.render_gx_air_ai_row(open_row.as_deref(), &appearance, cx)),
            )
            .child(
                v_flex()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(
                        v_flex()
                            .id("gx-air-projects")
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.native_sidebar.scroll)
                            .px(px(ROW_INSET * scale))
                            .pt(px(12.0 * scale))
                            .pb(px(16.0 * scale))
                            .child(
                                label(ghostex_i18n::tr("Projects"), &appearance)
                                    .flex_shrink_0()
                                    .px(px(12.0 * scale))
                                    .pb(px(6.0 * scale)),
                            )
                            .children(projects)
                            .when(list.projects.is_empty(), |column| {
                                column.child(self.render_gx_air_empty(&appearance, cx))
                            })
                            .when(!list.archived.is_empty(), |column| {
                                column.child(self.render_gx_air_archived_row(
                                    list.archived.len(),
                                    &appearance,
                                    cx,
                                ))
                            })
                            .children(archived),
                    )
                    .child(self.render_native_sidebar_list_fade(&appearance))
                    .child(
                        crate::app::window::native_modal_kit::app_vertical_scrollbar(
                            &self.native_sidebar.scroll,
                        )
                        .id("gx-air-scrollbar"),
                    )
                    .children(self.render_native_sidebar_pending_actions(&appearance, cx)),
            )
            .child(self.render_gx_air_bottom_row(&appearance, cx))
            .children(self.render_native_sidebar_menu(window, cx))
            .child(div().absolute().size_0().track_focus(&entry))
            .into_any_element()
    }

    /// The window's corner: room for the macOS lights, search and a new project. It moves the window.
    fn render_gx_air_corner(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let search = self.gx_air_corner_button(
            "gx-air-search",
            "Search",
            "titlebar/search.svg",
            appearance,
            cx.listener(|app, _, window, cx| {
                cx.stop_propagation();
                app.run_configured_ghostex_hotkey("openSearch", window, cx);
            }),
            cx,
        );
        let add = self.gx_air_corner_button(
            "gx-air-new-project",
            "New project",
            "titlebar/plus.svg",
            appearance,
            cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.gx_air_new_project(cx);
            }),
            cx,
        );
        window_drag_region(h_flex().id("gx-air-corner"))
            .w_full()
            .h(px(WORKAREA_HEADER_HEIGHT.max(CORNER_BUTTON * scale + 8.0)))
            .flex_shrink_0()
            .items_center()
            .justify_end()
            .gap(px(8.0 * scale))
            .pl(px(sidebar_toggle_leading_x(
                self.window_controls_reserved(),
            )))
            .pr(px((ROW_INSET + 4.0) * scale))
            .child(search)
            .child(add)
            .into_any_element()
    }

    fn gx_air_corner_button(
        &self,
        id: &'static str,
        name: &'static str,
        icon: &'static str,
        appearance: &SidebarAppearance,
        run: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let hover = appearance.session_hover;
        let button = div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(name)
            // On Windows a drag region takes every press no child stops (native_sidebar/navigation.rs).
            .occlude()
            .size(px(CORNER_BUTTON * scale))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(px(8.0 * scale))
            .hover(move |button| button.bg(hover))
            .active(|button| button.bg(chrome_ink().opacity(0.14)))
            .child(titlebar_svg_icon(icon, 16.0 * scale, appearance.foreground))
            .tooltip(move |window, cx| sidebar_style_tooltip(name.to_string(), window, cx))
            .on_click(run);
        self.sidebar_focus_stop(button, id, SidebarStopPlace::Fixed, appearance, cx)
            .into_any_element()
    }

    pub(super) fn gx_air_new_project(&mut self, cx: &mut Context<Self>) {
        self.dispatch_native_sidebar_ui(
            json!({ "type": "sidebarAction", "action": ADD_PROJECT_ACTION }),
            cx,
        );
    }

    fn render_gx_air_inbox_row(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let showing = self.inbox_showing();
        let count = self.gx_store.inbox.list().count();
        let name = ghostex_i18n::tr("Inbox");
        let row = h_flex()
            .id("gx-air-inbox")
            .role(gpui::Role::Button)
            .aria_label(match count {
                0 => name.to_string(),
                1 => format!("{name}, 1 needs you"),
                count => format!("{name}, {count} need you"),
            })
            .aria_selected(showing)
            .w_full()
            .h(px(40.0 * scale))
            .px(px(12.0 * scale))
            .gap(px(11.0 * scale))
            .rounded(px(ROW_RADIUS * scale))
            .text_size(px(14.0 * scale))
            .font_weight(gpui::FontWeight::MEDIUM)
            .map(|row| gx_air_row_fill(row, showing, appearance))
            .child(titlebar_svg_icon(
                "titlebar/inbox.svg",
                17.0 * scale,
                appearance.foreground,
            ))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .when(count > 0, |row| {
                row.child(crate::app::element::count_badge(
                    count.to_string(),
                    rgb(QUESTION_COLOR).into(),
                    scale,
                ))
            })
            .on_click(cx.listener(|app, _, window, cx| {
                cx.stop_propagation();
                app.toggle_inbox_page(window, cx);
            }));
        self.sidebar_focus_stop(row, "gx-air-inbox", SidebarStopPlace::Fixed, appearance, cx)
            .into_any_element()
    }

    fn render_gx_air_archived_row(
        &self,
        count: usize,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let open = self.gx_air.sidebar.archived_open;
        let name = ghostex_i18n::tr("Archived");
        let row = h_flex()
            .id("gx-air-archived")
            .role(gpui::Role::Button)
            .aria_label(format!("{name}, {count}"))
            .aria_expanded(open)
            .w_full()
            .flex_shrink_0()
            .mt(px(8.0 * scale))
            .h(px(36.0 * scale))
            .px(px(12.0 * scale))
            .gap(px(11.0 * scale))
            .rounded(px(ROW_RADIUS * scale))
            .text_size(px(13.0 * scale))
            .text_color(appearance.muted)
            .map(|row| gx_air_row_fill(row, false, appearance))
            .child(titlebar_svg_icon(
                "titlebar/archive.svg",
                15.0 * scale,
                appearance.muted,
            ))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(count.to_string())
            .child(titlebar_svg_icon(
                match open {
                    true => COMMAND_ICON_CHEVRON_DOWN,
                    false => COMMAND_ICON_CHEVRON_RIGHT,
                },
                14.0 * scale,
                appearance.muted,
            ))
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.gx_air_fold_archived(cx);
            }));
        self.sidebar_focus_stop(
            row,
            "gx-air-archived",
            SidebarStopPlace::List,
            appearance,
            cx,
        )
        .into_any_element()
    }

    fn render_gx_air_empty(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let row = h_flex()
            .id("gx-air-first-project")
            .role(gpui::Role::Button)
            .aria_label("New project")
            .w_full()
            .h(px(40.0 * scale))
            .px(px(12.0 * scale))
            .gap(px(11.0 * scale))
            .rounded(px(ROW_RADIUS * scale))
            .text_size(px(14.0 * scale))
            .map(|row| gx_air_row_fill(row, false, appearance))
            .child(titlebar_svg_icon(
                "titlebar/plus.svg",
                16.0 * scale,
                appearance.foreground,
            ))
            .child(ghostex_i18n::tr("New project"))
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.gx_air_new_project(cx);
            }));
        self.sidebar_focus_stop(
            row,
            "gx-air-first-project",
            SidebarStopPlace::List,
            appearance,
            cx,
        )
        .into_any_element()
    }

    fn render_gx_air_bottom_row(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let owner = MenuOwner::default();
        let row = h_flex()
            .id("gx-air-settings")
            .on_prepaint(record_menu_owner(&owner))
            .role(gpui::Role::Button)
            .aria_label("Settings and more")
            .w_full()
            .h(px(36.0 * scale))
            .px(px(12.0 * scale))
            .gap(px(11.0 * scale))
            .rounded(px(ROW_RADIUS * scale))
            .text_size(px(14.0 * scale))
            .font_weight(gpui::FontWeight::MEDIUM)
            .map(|row| gx_air_row_fill(row, false, appearance))
            .child(titlebar_svg_icon(
                "titlebar/settings.svg",
                17.0 * scale,
                appearance.foreground,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(ghostex_i18n::tr("Settings and more")),
            )
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                Self::show_native_sidebar_menu_hung(
                    &bottom_menu(),
                    owner.get(),
                    owner.get(),
                    Some(("gx-air-settings".to_string(), press_position(event))),
                    event.position(),
                    scale,
                    window,
                    cx,
                );
            });
        let row = self.sidebar_focus_stop(
            row,
            "gx-air-settings",
            SidebarStopPlace::Fixed,
            appearance,
            cx,
        );
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(ROW_INSET * scale))
            .py(px(8.0 * scale))
            .border_t_1()
            .border_color(chrome_ink().opacity(0.08))
            .child(row)
            .into_any_element()
    }
}

/// The fill of a row: selected, hovered and pressed as Gx Max's rows are.
pub(super) fn gx_air_row_fill<E: gpui::StatefulInteractiveElement + gpui::Styled>(
    row: E,
    selected: bool,
    appearance: &SidebarAppearance,
) -> E {
    let hover = appearance.session_hover;
    if selected {
        return row.bg(appearance.session_selected);
    }
    row.hover(move |row| row.bg(hover))
        .active(|row| row.bg(chrome_ink().opacity(0.12)))
}
