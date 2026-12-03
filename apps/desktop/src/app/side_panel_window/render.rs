//! What the side panel's own window draws: the panel's tab strip as its title bar (the project's
//! name before the tabs, Keep on Top and Bring Back after them), then the view the panel shows.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Render, Styled as _, Subscription,
    WeakEntity, Window, div, px,
};
use gpui_component::h_flex;
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::tooltip::ManagedTooltipPlacement;
use gpui_component::v_flex;

use crate::GhostexGpuiApp;
use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::model::*;
use crate::app::render::window_drag_region::window_drag_region;

/// The title band's height: the main window's header, so the traffic lights sit on its centreline.
const HEADER_HEIGHT: f32 = 38.0;
/// Room for the traffic lights on macOS; elsewhere the band starts at the window's left edge.
#[cfg(target_os = "macos")]
const HEADER_LEADING: f32 = 78.0;
#[cfg(not(target_os = "macos"))]
const HEADER_LEADING: f32 = 6.0;

/// The window's root: it draws the app's side panel and redraws with the app.
pub(crate) struct SidePanelWindowRoot {
    app: WeakEntity<GhostexGpuiApp>,
    focus: gpui::FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl SidePanelWindowRoot {
    pub(crate) fn new(
        app: Entity<GhostexGpuiApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The panel's views read the whole app (addresses, titles, load states), so the window
        // redraws whenever the app does, as the main window does.
        let observed = cx.observe(&app, |_, _, cx| cx.notify());
        let bounds_app = app.downgrade();
        let bounds = cx.observe_window_bounds(window, move |_, window, cx| {
            let frame = window.bounds();
            let display = window.display(cx).map(|display| display.id());
            let _ = bounds_app.update(cx, |app, _| {
                app.side_panel_window_note_bounds(frame, display)
            });
            #[cfg(target_os = "windows")]
            crate::app_icon_badge::refresh_for_display_scale();
        });
        #[cfg(target_os = "windows")]
        crate::app_icon_badge::watch_window(window);
        let activation = cx.observe_window_activation(window, move |_, window, cx| {
            if window.is_window_active() {
                crate::app::workspace_windows::schedule_release_all_popups_held_for_return(cx);
            }
        });
        Self {
            app: app.downgrade(),
            focus: {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                focus
            },
            _subscriptions: vec![observed, bounds, activation],
        }
    }
}

impl SidePanelWindowRoot {
    /// The app this window draws, for the menus opened in it (context_menu.rs).
    pub(crate) fn app(&self) -> Option<Entity<GhostexGpuiApp>> {
        self.app.upgrade()
    }
}

impl Render for SidePanelWindowRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else {
            return div().into_any_element();
        };
        sync_own_window_glass(window);
        let body = app.update(cx, |app, cx| app.render_side_panel_window(window, cx));
        let art = crate::app::helpers::window_art_backdrop(cx);
        div()
            .relative()
            .size_full()
            .children(art)
            .track_focus(&self.focus)
            .child(body)
            .into_any_element()
    }
}

impl GhostexGpuiApp {
    /// The window's title band and the panel's view under it. Built inside the app, so the menus,
    /// shortcuts and drags here reach the same handlers as in the main window.
    fn render_side_panel_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.side_panel_window().is_none() {
            return div().into_any_element();
        }
        let title = format!("{}: side panel", self.project_name);
        window.set_window_title(&title);
        let mode = self.open_view_mode();
        let strip_mode = mode.unwrap_or(TitlebarMode::Agents);
        let mode_slug = strip_mode.element_slug();
        let surface_view = cx.entity().clone();
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let caption = app_draws_window_caption(window).then(|| {
            self.render_titlebar_window_controls(window, cx)
                .into_any_element()
        });
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let caption: Option<AnyElement> = None;
        let header = window_drag_region(
            h_flex()
                .id("side-panel-window-header")
                .h(px(HEADER_HEIGHT))
                .w_full()
                .flex_shrink_0()
                .items_center()
                .pl(px(HEADER_LEADING))
                .border_b_1()
                .border_color(chrome_ink().opacity(0.08))
                .bg(glass_clear(project_editor_shell_background_color()))
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(160.0))
                        .truncate()
                        .px(px(7.0))
                        .py(px(2.0))
                        .mr(px(4.0))
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(chrome_ink().opacity(0.14))
                        .text_size(px(11.5))
                        .text_color(titlebar_project_text_color())
                        .font_family(crate::ui_fonts::UI_FONT)
                        .child(self.project_name.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .items_center()
                        .child(self.render_view_tab_strip_in_window(strip_mode, true, cx)),
                )
                .children(caption),
        );
        let body = div()
            .on_children_prepainted(move |child_bounds, _window, cx| {
                let Some(mode) = mode else {
                    return;
                };
                surface_view.update(cx, |this, _cx| {
                    this.record_project_editor_surface_layout_bounds(mode, &child_bounds);
                });
            })
            .id(format!("side-panel-window-surface-slot-{mode_slug}"))
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .when_some(mode, |this, mode| {
                this.capture_any_mouse_down(cx.listener(
                    move |this, _: &MouseDownEvent, window, cx| {
                        this.focus_view_panel_on_press(mode, window, cx);
                    },
                ))
            })
            .child(match mode {
                Some(mode) => self.render_project_editor_surface(mode, window, cx),
                None => self.render_view_picker(cx),
            });
        self.with_root_action_handlers(v_flex(), cx)
            .id("side-panel-window")
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(glass_clear(project_editor_shell_background_color()))
            .when(self.active_mode == TitlebarMode::Browser, |this| {
                this.key_context(BROWSER_KEY_CONTEXT)
            })
            // Drags that started here (a divider between browser panes, a tab) follow the pointer
            // anywhere in the window, as in the main window.
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.handle_browser_split_resize_drag_move(event, window, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.handle_browser_split_resize_mouse_up(event, window, cx);
                    this.finish_browser_tab_drag(cx);
                    this.cancel_view_tab_drag(cx);
                }),
            )
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// Keep on Top and Bring Back, at the end of the window's tab strip.
    pub(crate) fn render_side_panel_window_buttons(
        &self,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let pinned = self.side_panel_window().is_some_and(|open| open.pinned);
        let mut buttons = Vec::new();
        if crate::app::session_popup::pin_supported() {
            let label = if pinned {
                "Stop Keeping on Top"
            } else {
                "Keep on Top"
            };
            buttons.push(
                side_panel_window_button(
                    "side-panel-window-pin",
                    if pinned {
                        "titlebar/pin-filled.svg"
                    } else {
                        "titlebar/pin-outline.svg"
                    },
                    pinned,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        app.toggle_side_panel_window_pin(cx);
                    }),
                )
                .managed_tooltip_with_placement(ManagedTooltipPlacement::Left, move |window, cx| {
                    titlebar_tooltip(label, window, cx)
                })
                .into_any_element(),
            );
        }
        let back = titlebar_tooltip_label("Bring Back side panel", "popOutSidePanel");
        buttons.push(
            side_panel_window_button(
                "side-panel-window-back",
                "titlebar/arrow-back-up.svg",
                false,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    app.bring_back_side_panel(cx);
                }),
            )
            .managed_tooltip_with_placement(ManagedTooltipPlacement::Left, move |window, cx| {
                titlebar_tooltip(back.clone(), window, cx)
            })
            .into_any_element(),
        );
        buttons
    }
}

fn side_panel_window_button(
    id: &'static str,
    icon: &'static str,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .size(px(WORKAREA_VIEW_TAB_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(WORKAREA_VIEW_TAB_RADIUS))
        .cursor_default()
        .when(active, |button| button.bg(titlebar_active_segment_color()))
        .hover(|button| button.bg(titlebar_button_hover_color()))
        .child(titlebar_svg_icon(
            icon,
            14.0,
            if active {
                titlebar_active_text_color()
            } else {
                titlebar_icon_color()
            },
        ))
}
