//! What the popped-out windows draw. A side panel window: the panel's tab strip as its title bar
//! (the project's name before the tabs, Keep on Top and Bring Back after them), then the view the
//! panel shows. A tab window: its tabs, Keep on Top and Bring Back, then the selected page. While
//! the window's project is not on screen both draw the project's parked pages (parked.rs).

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
use crate::app::element::cef_surface::CefSurface;
use crate::app::helpers::*;
use crate::app::model::*;
use crate::app::render::sleeping_card::{view_card_button, view_card_frame};
use crate::app::render::window_drag_region::window_drag_region;

/// The title band's height: the main window's header, so the traffic lights sit on its centreline.
const HEADER_HEIGHT: f32 = 38.0;
/// Room for the traffic lights on macOS; elsewhere the band starts at the window's left edge.
#[cfg(target_os = "macos")]
const HEADER_LEADING: f32 = 78.0;
#[cfg(not(target_os = "macos"))]
const HEADER_LEADING: f32 = 6.0;

/// Which window a root draws: a project's whole side panel, or its browser tabs popped out on
/// their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SidePanelWindowKind {
    Panel,
    Tabs,
}

/// The window's root: it draws its project's side panel (or popped-out tabs) and redraws with the
/// app.
pub(crate) struct SidePanelWindowRoot {
    app: WeakEntity<GhostexGpuiApp>,
    kind: SidePanelWindowKind,
    project: String,
    focus: gpui::FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl SidePanelWindowRoot {
    pub(crate) fn new(
        app: Entity<GhostexGpuiApp>,
        kind: SidePanelWindowKind,
        project: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The panel's views read the whole app (addresses, titles, load states), so the window
        // redraws whenever the app does, as the main window does.
        let observed = cx.observe(&app, |_, _, cx| cx.notify());
        let bounds_app = app.downgrade();
        let bounds_project = project.clone();
        let bounds = cx.observe_window_bounds(window, move |_, window, cx| {
            let frame = window.bounds();
            let display = window.display(cx).map(|display| display.id());
            let _ = bounds_app.update(cx, |app, _| match kind {
                SidePanelWindowKind::Panel => {
                    app.side_panel_window_note_bounds(&bounds_project, frame, display)
                }
                SidePanelWindowKind::Tabs => {
                    app.browser_tab_window_note_bounds(&bounds_project, frame, display)
                }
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
            kind,
            project,
            focus: {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                focus
            },
            _subscriptions: vec![observed, bounds, activation],
        }
    }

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
        let kind = self.kind;
        let project = self.project.clone();
        let focus = self.focus.clone();
        let body = app.update(cx, |app, cx| {
            let on_screen = app.side_panel_project_id() == Some(project.as_str());
            let inner = match kind {
                SidePanelWindowKind::Panel if on_screen => app.render_side_panel_window(window, cx),
                SidePanelWindowKind::Panel => {
                    app.render_parked_side_panel_window(&project, window, cx)
                }
                SidePanelWindowKind::Tabs => app.render_browser_tab_window(&project, window, cx),
            };
            // The element holding the window's focus carries the app's action handlers and key
            // context, so menu rows and shortcuts dispatched here reach them: GPUI dispatches
            // from the focused element up to its ancestors, never down to its children.
            let browser_keys = kind == SidePanelWindowKind::Panel
                && on_screen
                && app.active_mode == TitlebarMode::Browser;
            app.with_root_action_handlers(v_flex(), cx)
                .size_full()
                .track_focus(&focus)
                .when(browser_keys, |this| this.key_context(BROWSER_KEY_CONTEXT))
                .child(inner)
                .into_any_element()
        });
        let art = crate::app::helpers::window_art_backdrop(cx);
        div()
            .relative()
            .size_full()
            .children(art)
            .child(body)
            .into_any_element()
    }
}

impl GhostexGpuiApp {
    /// The side panel window of the project on screen: its title band and the panel's view under
    /// it. Built inside the app, so the menus, shortcuts and drags here reach the same handlers as
    /// in the main window.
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
        let header = self.side_panel_window_header(
            self.project_name.clone(),
            self.render_view_tab_strip_in_window(strip_mode, true, cx),
            Vec::new(),
            window,
            cx,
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
        v_flex()
            .id("side-panel-window")
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(glass_clear(project_editor_shell_background_color()))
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

    /// The side panel window of a project not on screen: its live pages, and a card for its
    /// other views (which follow the main window's project).
    fn render_parked_side_panel_window(
        &mut self,
        project: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(open) = self.side_panel_window_for(project) else {
            return div().into_any_element();
        };
        let name = open.project_name.clone();
        window.set_window_title(&format!("{name}: side panel"));
        let tabs = self.parked_side_panel_tabs(project);
        let selected = self.parked_side_panel_selected_tab(project);
        let model = self.parked_browser_tabs_by_project.get(project);
        let mut strip = h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(px(2.0))
            .overflow_hidden();
        for tab_id in &tabs {
            let Some(tab) = model.and_then(|model| model.tab(*tab_id)) else {
                continue;
            };
            let has_page = self.parked_browser_surface(project, *tab_id).is_some();
            let chip_project = project.to_string();
            let tab_id = *tab_id;
            strip = strip.child(
                self.browser_window_chip(
                    format!("side-panel-window-parked-tab-{}", tab_id.0),
                    tab,
                    has_page,
                    selected == Some(tab_id),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        app.select_parked_side_panel_tab(&chip_project, tab_id, cx);
                    }),
                )
                .into_any_element(),
            );
        }
        let buttons = self.popped_out_window_buttons(SidePanelWindowKind::Panel, project, cx);
        let header = self.side_panel_window_header(
            name.clone(),
            strip.into_any_element(),
            buttons,
            window,
            cx,
        );
        let surface = selected.and_then(|tab| self.parked_browser_surface(project, tab));
        let card = match (surface.is_some(), tabs.is_empty()) {
            (true, _) => None,
            (false, true) => Some(format!(
                "Files, Changes and Code show {name} when {name} is in the main window."
            )),
            (false, false) => Some(format!(
                "This page is asleep. It wakes when {name} is in the main window."
            )),
        };
        let body = self.popped_out_window_body(surface, card, project, &name, cx);
        v_flex()
            .id("side-panel-window-parked")
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(glass_clear(project_editor_shell_background_color()))
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// The tab window of `project`: its tabs (each with its own Bring Back), Keep on Top and Bring
    /// Back all, then the selected tab's page.
    fn render_browser_tab_window(
        &mut self,
        project: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(open) = self.browser_tab_window_for(project) else {
            return div().into_any_element();
        };
        let selected = open.selected;
        let name = open.project_name.clone();
        let on_screen = self.side_panel_project_id() == Some(project);
        let model = if on_screen {
            Some(&self.browser_tabs)
        } else {
            self.parked_browser_tabs_by_project.get(project)
        };
        let page = |tab_id: BrowserTabId| {
            if on_screen {
                self.browser_surfaces.get(&tab_id).cloned()
            } else {
                self.parked_browser_surface(project, tab_id)
            }
        };
        let title = selected
            .and_then(|id| model.and_then(|model| model.tab(id)))
            .map(|tab| tab.display_title())
            .unwrap_or_else(|| "Page".to_string());
        window.set_window_title(&title);
        let mut strip = h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(px(2.0))
            .overflow_hidden();
        for tab_id in self.popped_out_browser_tabs_for(project).to_vec() {
            let Some(tab) = model.and_then(|model| model.tab(tab_id)) else {
                continue;
            };
            let select_project = project.to_string();
            let back_project = project.to_string();
            strip = strip.child(
                self.browser_window_chip(
                    format!("browser-tab-window-tab-{}", tab_id.0),
                    tab,
                    page(tab_id).is_some(),
                    selected == Some(tab_id),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        app.select_browser_tab_window_tab(&select_project, tab_id, cx);
                    }),
                )
                .child(
                    div()
                        .id(format!("browser-tab-window-tab-back-{}", tab_id.0))
                        .flex_shrink_0()
                        .size(px(18.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.0))
                        .hover(|button| button.bg(titlebar_button_hover_color()))
                        .child(titlebar_svg_icon(
                            "titlebar/arrow-back-up.svg",
                            11.0,
                            titlebar_icon_color(),
                        ))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |app, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                app.bring_back_browser_tab(&back_project, tab_id, cx);
                            }),
                        )
                        .managed_tooltip_with_placement(
                            ManagedTooltipPlacement::Below,
                            move |window, cx| titlebar_tooltip("Bring Back this tab", window, cx),
                        ),
                )
                .into_any_element(),
            );
        }
        let buttons = self.popped_out_window_buttons(SidePanelWindowKind::Tabs, project, cx);
        let header = window_drag_region(
            h_flex()
                .id("browser-tab-window-header")
                .h(px(HEADER_HEIGHT))
                .w_full()
                .flex_shrink_0()
                .items_center()
                .pl(px(HEADER_LEADING))
                .pr(px(6.0))
                .gap(px(4.0))
                .border_b_1()
                .border_color(chrome_ink().opacity(0.08))
                .bg(glass_clear(project_editor_shell_background_color()))
                .child(strip)
                .children(buttons)
                .children(self.popped_out_window_caption(window, cx)),
        );
        let surface = selected.and_then(page);
        let asleep = selected.is_some() && surface.is_none();
        let body = if asleep && on_screen {
            let tab_id = selected.unwrap_or(BrowserTabId(0));
            let tab = self.browser_tabs.tab(tab_id);
            let favicon = crate::app::helpers::browser_favicon_element(
                crate::app::render::sleeping_card::SLEEPING_CARD_ICON_SIZE,
                tab.and_then(|tab| tab.runtime_favicon_image.as_ref()),
                tab.and_then(|tab| tab.runtime_favicon_fetch.as_ref()),
            );
            let title = tab.map(|tab| tab.display_title()).unwrap_or_default();
            popped_out_body_frame("browser-tab-window-body")
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _, _, cx| {
                        app.wake_browser_tab_window_tab(tab_id, cx);
                    }),
                )
                .child(crate::app::render::sleeping_card::sleeping_card_layer(
                    crate::app::render::sleeping_card::sleeping_card(Some(favicon), title, true),
                ))
                .into_any_element()
        } else {
            let card = asleep.then(|| {
                format!("This page is asleep. It wakes when {name} is in the main window.")
            });
            self.popped_out_window_body(surface, card, project, &name, cx)
        };
        v_flex()
            .id("browser-tab-window")
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(glass_clear(project_editor_shell_background_color()))
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// The title band of a side panel window: the project's name, the strip, the buttons and (on
    /// Windows and Linux) the window's own caption buttons.
    fn side_panel_window_header(
        &self,
        project_name: String,
        strip: AnyElement,
        buttons: Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        window_drag_region(
            h_flex()
                .id("side-panel-window-header")
                .h(px(HEADER_HEIGHT))
                .w_full()
                .flex_shrink_0()
                .items_center()
                .pl(px(HEADER_LEADING))
                .pr(px(if buttons.is_empty() { 0.0 } else { 6.0 }))
                .gap(px(4.0))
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
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(chrome_ink().opacity(0.14))
                        .text_size(px(11.5))
                        .text_color(titlebar_project_text_color())
                        .font_family(crate::ui_fonts::UI_FONT)
                        .child(project_name),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .items_center()
                        .child(strip),
                )
                .children(buttons)
                .children(self.popped_out_window_caption(window, cx)),
        )
        .into_any_element()
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn popped_out_window_caption(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        app_draws_window_caption(window).then(|| {
            self.render_titlebar_window_controls(window, cx)
                .into_any_element()
        })
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    fn popped_out_window_caption(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        None
    }

    /// The page a popped-out window shows, or a card saying why it shows none, with a button that
    /// brings the window's project to the main window.
    fn popped_out_window_body(
        &self,
        surface: Option<Entity<CefSurface>>,
        card: Option<String>,
        project: &str,
        project_name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let show_project = project.to_string();
        let button = format!("Show {project_name}");
        popped_out_body_frame("side-panel-window-page")
            .when_some(surface, |this, surface| this.child(surface))
            .when_some(card, |this, text| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p(px(16.0))
                        .child(
                            view_card_frame()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(chrome_ink().opacity(0.75))
                                        .text_center()
                                        .child(text),
                                )
                                .child(
                                    view_card_button(button)
                                        .id("side-panel-window-show-project")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |app, _, window, cx| {
                                                window.prevent_default();
                                                cx.stop_propagation();
                                                app.show_side_panel_project(&show_project, cx);
                                            }),
                                        ),
                                ),
                        ),
                )
            })
            .into_any_element()
    }

    /// Keep on Top and Bring Back, at the end of the side panel window's tab strip while its
    /// project is on screen (render/view_tab_strip.rs).
    pub(crate) fn render_side_panel_window_buttons(
        &self,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        match self.side_panel_project_id().map(str::to_string) {
            Some(project) => {
                self.popped_out_window_buttons(SidePanelWindowKind::Panel, &project, cx)
            }
            None => Vec::new(),
        }
    }

    /// Keep on Top and Bring Back for `project`'s window of `kind`.
    fn popped_out_window_buttons(
        &self,
        kind: SidePanelWindowKind,
        project: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let pinned = match kind {
            SidePanelWindowKind::Panel => self
                .side_panel_window_for(project)
                .is_some_and(|open| open.pinned),
            SidePanelWindowKind::Tabs => self
                .browser_tab_window_for(project)
                .is_some_and(|open| open.pinned),
        };
        let slug = match kind {
            SidePanelWindowKind::Panel => "side-panel-window",
            SidePanelWindowKind::Tabs => "browser-tab-window",
        };
        let mut buttons = Vec::new();
        if crate::app::session_popup::pin_supported() {
            let label = if pinned {
                "Stop Keeping on Top"
            } else {
                "Keep on Top"
            };
            let pin_project = project.to_string();
            buttons.push(
                side_panel_window_button(
                    format!("{slug}-pin"),
                    if pinned {
                        "titlebar/pin-filled.svg"
                    } else {
                        "titlebar/pin-outline.svg"
                    },
                    pinned,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        match kind {
                            SidePanelWindowKind::Panel => {
                                app.toggle_side_panel_window_pin(&pin_project, cx)
                            }
                            SidePanelWindowKind::Tabs => {
                                app.toggle_browser_tab_window_pin(&pin_project, cx)
                            }
                        }
                    }),
                )
                .managed_tooltip_with_placement(ManagedTooltipPlacement::Left, move |window, cx| {
                    titlebar_tooltip(label, window, cx)
                })
                .into_any_element(),
            );
        }
        let back = match kind {
            SidePanelWindowKind::Panel => {
                titlebar_tooltip_label("Bring Back side panel", "popOutSidePanel")
            }
            SidePanelWindowKind::Tabs => "Bring Back to side panel".into(),
        };
        let back_project = project.to_string();
        buttons.push(
            side_panel_window_button(format!("{slug}-back"), "titlebar/arrow-back-up.svg", false)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        match kind {
                            SidePanelWindowKind::Panel => {
                                app.bring_back_side_panel_for(&back_project, cx)
                            }
                            SidePanelWindowKind::Tabs => {
                                app.bring_back_all_browser_tabs(&back_project, cx)
                            }
                        }
                    }),
                )
                .managed_tooltip_with_placement(ManagedTooltipPlacement::Left, move |window, cx| {
                    titlebar_tooltip(back.clone(), window, cx)
                })
                .into_any_element(),
        );
        buttons
    }

    /// A tab in a popped-out window's band: its icon and title.
    fn browser_window_chip(
        &self,
        id: String,
        tab: &BrowserTab,
        has_page: bool,
        active: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let chrome_status = BrowserTabChromeStatus::from_state(tab.state, has_page);
        let icon = self.render_browser_tab_icon(
            tab.profile_id,
            chrome_status,
            tab.runtime_favicon_image.as_ref(),
            tab.runtime_favicon_fetch.as_ref(),
        );
        h_flex()
            .id(id)
            .flex_shrink_1()
            .min_w(px(60.0))
            .max_w(px(220.0))
            .h(px(WORKAREA_VIEW_TAB_HEIGHT))
            .items_center()
            .gap(px(6.0))
            .pl(px(8.0))
            .pr(px(6.0))
            .rounded(px(WORKAREA_VIEW_TAB_RADIUS))
            .cursor_default()
            .when(active, |chip| chip.bg(titlebar_active_segment_color()))
            .when(!active, |chip| {
                chip.hover(|chip| chip.bg(titlebar_button_hover_color()))
            })
            .child(div().flex_shrink_0().size(px(14.0)).child(icon))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .font_family(crate::ui_fonts::UI_FONT)
                    .text_color(if active {
                        titlebar_active_text_color()
                    } else {
                        titlebar_project_text_color()
                    })
                    .child(tab.display_title()),
            )
    }

    /// What a pane shows where its tab was popped out: the page is in its own window, with a
    /// button to go there and one to bring it back.
    pub(crate) fn render_popped_out_browser_tab_card(
        &self,
        tab_id: BrowserTabId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self
            .browser_tabs
            .tab(tab_id)
            .map(|tab| tab.display_title())
            .unwrap_or_default();
        let project = self.side_panel_project_id().unwrap_or_default().to_string();
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.0))
            .child(
                view_card_frame()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(chrome_ink().opacity(0.9))
                            .max_w_full()
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(chrome_ink().opacity(0.6))
                            .child("This page is in its own window."),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .pt(px(6.0))
                            .child(
                                view_card_button("Show Window")
                                    .id("browser-popped-tab-show")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |app, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            app.pop_out_browser_tab(tab_id, cx);
                                        }),
                                    ),
                            )
                            .child(
                                view_card_button("Bring Back")
                                    .id("browser-popped-tab-back")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |app, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            app.bring_back_browser_tab(&project, tab_id, cx);
                                        }),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

/// The body of a popped-out window under its title band.
fn popped_out_body_frame(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(glass_clear(chrome_color(0x000000, 0xffffff).into()))
}

fn side_panel_window_button(
    id: String,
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
