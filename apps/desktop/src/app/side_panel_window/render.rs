//! What the popped-out windows draw. A side panel window (drawn by its own app, instance.rs): the
//! panel's tab strip as its title bar (the project's name before the tabs, Keep on Top and Bring
//! Back after them), then the view the panel shows. A tab window: its tabs, Keep on Top and Bring
//! Back, then the selected page; while its project is not on screen it draws the project's parked
//! pages (parked.rs).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::h_flex;
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::tooltip::ManagedTooltipPlacement;
use gpui_component::v_flex;

use crate::GhostexGpuiApp;
use crate::app::browser_page_crash::crash_card;
use crate::app::browser_tab_sound::{tab_sound, title_tooltip};
use crate::app::consts::*;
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

/// Which popped-out window: a project's whole side panel (its own app, instance.rs), or its
/// browser tabs popped out on their own (a `SidePanelWindowRoot`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SidePanelWindowKind {
    Panel,
    Tabs,
}

/// A tab window's root: it draws its project's popped-out tabs and redraws with the app.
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
            if kind == SidePanelWindowKind::Tabs {
                let _ = bounds_app.update(cx, |app, _| {
                    app.browser_tab_window_note_bounds(&bounds_project, frame, display)
                });
            }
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
                SidePanelWindowKind::Panel => div().into_any_element(),
                SidePanelWindowKind::Tabs => app.render_browser_tab_window(&project, window, cx),
            };
            // The element holding the window's focus carries the app's action handlers and key
            // context, so menu rows and shortcuts dispatched here reach them: GPUI dispatches
            // from the focused element up to its ancestors, never down to its children.
            // CDXC:SidePanel 2026-12-03 WHY:
            // Those handlers act on the project in the main window, so a window whose project is
            // not on screen gets none: its shortcuts and menus do nothing rather than reach the
            // other project's panel. The app-wide ones (quit, windows, Settings) still work.
            let root = if on_screen {
                app.with_root_action_handlers(v_flex(), cx)
            } else {
                v_flex()
            };
            root.size_full()
                .track_focus(&focus)
                .child(inner)
                .into_any_element()
        });
        let art = crate::app::helpers::window_art_backdrop(cx);
        div()
            .relative()
            .size_full()
            .child(crate::app::window::menu_press::watch_presses())
            .children(art)
            .child(body)
            .into_any_element()
    }
}

/// The fill of a popped-out window's whole content: what the docked panel sits on. Must come before
/// the content's other children.
///
/// CDXC:SidePanel 2026-12-17 DECISION:
/// User, of a popped-out side panel whose artwork was much brighter than the docked panel's: "make it like this instead (how it looks like when not popped out)". In the main window the work area column tints the artwork or glass once and everything in it is clear (`glass_clear`), so a window without that column has to paint the same tint itself, with terminals cut out of it the same way.
/// SEE-ALSO: app/render/root.rs (the column), app/session_popup/render.rs.
fn work_area_window_background<E: gpui::Styled + gpui::ParentElement>(content: E) -> E {
    if terminal_glass_cutout_active() {
        content.relative().child(workspace_column_glass_tint())
    } else if window_glass_active() {
        content.bg(workspace_column_background())
    } else {
        content.bg(project_editor_shell_background_color())
    }
}

impl GhostexGpuiApp {
    /// What a popped-out side panel's window is called: its selected tab. A web page, a file, a
    /// side chat and a drawing have a name of their own; another view adds its project.
    fn side_panel_window_name(&self) -> String {
        let page = |id: BrowserTabId| self.browser_tabs.tab(id).map(|tab| tab.display_title());
        let own = match self.view_strip_showing_key() {
            Some(ViewStripTabKey::Browser(id)) => page(id),
            Some(ViewStripTabKey::SideChat(id)) => Some(self.side_chat_tab_title(id)),
            Some(ViewStripTabKey::View(TitlebarMode::Browser)) => {
                self.browser_page_on_screen().and_then(page)
            }
            Some(ViewStripTabKey::View(TitlebarMode::Manage)) => self
                .native_docs
                .active
                .as_deref()
                .map(|path| crate::app::window::window_name::file_name(path).to_string()),
            Some(ViewStripTabKey::View(mode)) if mode.is_canvas() => Some(self.canvas_tab_label()),
            _ => None,
        };
        own.filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| {
                let view = self
                    .open_view_mode()
                    .map_or_else(|| "Side panel".to_string(), TitlebarMode::tab_label);
                format!("{view} – {}", self.project_name)
            })
    }

    /// A popped-out side panel's window (instance.rs): its title band and the panel's view under
    /// it. Built inside the panel's own app, so the menus, shortcuts and drags here reach its
    /// handlers.
    pub(super) fn render_side_panel_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.is_side_panel_instance() {
            return div().into_any_element();
        }
        crate::app::window::window_name::name_window(window, &self.side_panel_window_name(), cx);
        let mode = self.open_view_mode();
        let strip_mode = mode.unwrap_or(TitlebarMode::Agents);
        let mode_slug = strip_mode.element_slug();
        let surface_view = cx.entity().clone();
        let header = self.side_panel_window_header(
            crate::app::screenshot_mode::masked_string(self.project_name.clone()),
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
            .map(work_area_window_background)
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
        // Off screen only live pages are listed: one that went to sleep there can't wake until
        // its project is back, so its tab waits hidden, as the panel's other views do.
        let selected = if on_screen {
            selected
        } else {
            self.parked_tab_window_tab(project)
        };
        let title = selected
            .and_then(|id| model.and_then(|model| model.tab(id)))
            .map(|tab| tab.display_title())
            .unwrap_or_else(|| "Page".to_string());
        crate::app::window::window_name::name_window(window, &title, cx);
        let strip_name = format!("browser-tab-window-{project}");
        let mut shown = self.popped_out_browser_tabs_for(project).to_vec();
        shown.retain(|id| {
            model.is_some_and(|model| model.tab(*id).is_some())
                && (on_screen || page(*id).is_some())
        });
        let last = shown.last().copied();
        let widths = self.tab_strips.get(&strip_name);
        widths.begin(shown.len());
        let left = widths.clone();
        let mut strip = h_flex()
            .id("browser-tab-window-tabs")
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(px(WORKAREA_VIEW_TAB_GAP))
            .overflow_x_scroll()
            .on_hover(cx.listener(move |_, over: &bool, _, cx| {
                if !over && left.left() {
                    cx.notify();
                }
            }));
        for tab_id in shown {
            let Some(tab) = model.and_then(|model| model.tab(tab_id)) else {
                continue;
            };
            let closing = widths.clone();
            let select_project = project.to_string();
            let back_project = project.to_string();
            strip = strip.child(
                self.browser_window_chip(
                    format!("browser-tab-window-tab-{}", tab_id.0),
                    tab,
                    page(tab_id).is_some(),
                    selected == Some(tab_id),
                    &widths,
                    cx,
                )
                .children(
                    tab_sound(tab, page(tab_id).is_some())
                        .map(|sound| self.render_project_tab_speaker(project, tab_id, sound, cx)),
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
                                closing.closing(last == Some(tab_id));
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
        // Broadcast mode covers the selected page until its tab is allowed (app/broadcast_cover.rs).
        let covered = selected
            .and_then(|tab_id| model?.tab(tab_id))
            .and_then(crate::app::broadcast_cover::browser_tab_cover);
        let surface = selected.filter(|_| covered.is_none()).and_then(page);
        let crash = selected
            .and_then(|tab_id| model?.tab(tab_id))
            .and_then(|tab| tab.runtime_crash);
        let asleep = selected.is_some() && surface.is_none() && covered.is_none();
        let body = if let Some(key) = covered {
            popped_out_body_frame("browser-tab-window-body")
                .child(self.render_broadcast_cover(key, cx))
                .into_any_element()
        } else if let Some((surface, crash)) = surface.clone().zip(crash) {
            popped_out_body_frame("browser-tab-window-body")
                .child(crash_card(
                    "browser-tab-window-crash".to_string(),
                    crash,
                    surface,
                ))
                .into_any_element()
        } else if asleep && on_screen {
            let tab_id = selected.unwrap_or(BrowserTabId(0));
            let tab = self.browser_tabs.tab(tab_id);
            let favicon = crate::app::helpers::browser_favicon_element(
                crate::app::render::sleeping_card::SLEEPING_CARD_ICON_SIZE,
                tab.and_then(|tab| tab.runtime_favicon_image.as_ref()),
                tab.and_then(|tab| tab.runtime_favicon_fetch.as_ref()),
            );
            let title = tab
                .map(|tab| crate::app::screenshot_mode::masked_string(tab.display_title()))
                .unwrap_or_default();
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
            popped_out_body_frame("side-panel-window-page")
                .when_some(surface, |this, surface| this.child(surface))
                .into_any_element()
        };
        v_flex()
            .id("browser-tab-window")
            .size_full()
            .min_w_0()
            .min_h_0()
            .map(work_area_window_background)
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

    /// Keep on Top and Bring Back, at the end of a popped-out side panel window's tab strip
    /// (render/view_tab_strip.rs).
    pub(crate) fn render_side_panel_window_buttons(
        &self,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        match self.side_panel_instance.as_ref() {
            Some(instance) => {
                let project = instance.project.clone();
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
            // The main window keeps the panel window's records (mod.rs).
            SidePanelWindowKind::Panel => self.side_panel_instance_pinned(cx),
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
                                app.with_side_panel_owner(cx, |owner, project, cx| {
                                    owner.toggle_side_panel_window_pin(project, cx)
                                })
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
                            SidePanelWindowKind::Panel => app
                                .with_side_panel_owner(cx, |owner, project, cx| {
                                    owner.bring_back_side_panel_for(project, cx)
                                }),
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
        strip: &TabStrip,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let title = crate::app::screenshot_mode::masked_string(tab.display_title());
        // Padding, icon, gaps and the button.
        let cut = strip.cuts(&title, 12.0, 8.0 + 14.0 + 2.0 * 6.0 + 18.0 + 6.0, cx);
        let tooltip = title.clone();
        let chrome_status = BrowserTabChromeStatus::from_state(tab.state, has_page);
        let icon = self.render_browser_tab_icon(
            tab.profile_id,
            chrome_status,
            tab.runtime_favicon_image.as_ref(),
            tab.runtime_favicon_fetch.as_ref(),
        );
        h_flex()
            .id(id)
            .map(|chip| strip.sized(chip, 0.0))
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
                    .id("label")
                    .when(cut, |label| title_tooltip(label, tooltip))
                    .child(title),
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
            .map(|tab| crate::app::screenshot_mode::masked_string(tab.display_title()))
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
        .bg(pane_ground(chrome_color(0x000000, 0xffffff).into()))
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
