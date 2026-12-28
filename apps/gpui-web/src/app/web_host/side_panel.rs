//! The page's side panel: the desktop's view panel (`app/view_panel.rs`) with the views a page can
//! draw, Changes and Beads. The header's side panel button opens the project's last tab, or the
//! desktop's own "Open a view" picker (`render/view_picker.rs`, compiled here unchanged) when it
//! has none; open views are tabs with a `+` after them.
//!
//! CDXC:WebGpui 2026-12-25 DECISION:
//! User, of the header's Beads icon: "you can open it by clicking on the side panel button and then clicking on the Beats view. You can still access it, but it doesn't need to be a button there at the top. I want the browser app to match the desktop app as much as possible now". So a view gets no header button of its own here: it opens from the side panel button, as in the app. The shield (Privacy & Analytics) left the header the same day; its switch and "View what's sent" are in Settings > About, which the page opens too. Supersedes the 2026-11-26 Q33 decision for that dialog, made when the page had no Settings.
use std::collections::HashMap;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, tooltip::Tooltip};

use crate::GhostexGpuiApp;
use crate::app::consts::*;
use crate::app::helpers::even_tabs::TabStrip;
use crate::app::helpers::*;
use crate::app::model::{
    GpuiAppModalKind, ShellFocusTarget, TitlebarMode, TitlebarModeSwitcherItem,
};

/// The views the page can draw, in the desktop's order, with the setting that hides each.
const WEB_VIEWS: [(TitlebarMode, &str, bool); 2] = [
    (TitlebarMode::Kanban, "kanbanViewTabHidden", true),
    (TitlebarMode::Changes, "changesViewTabHidden", false),
];

/// One project's side panel. Tabs belong to the project, as on the desktop.
#[derive(Default)]
pub(crate) struct WebSidePanel {
    open: bool,
    tabs: Vec<TitlebarMode>,
    /// The tab on screen; `None` while the panel is open shows the picker.
    active: Option<TitlebarMode>,
    /// The tab the header's button comes back to.
    last: Option<TitlebarMode>,
    expanded: bool,
}

pub(crate) type WebSidePanels = HashMap<Option<String>, WebSidePanel>;

fn view_offered(mode: TitlebarMode) -> bool {
    WEB_VIEWS.iter().any(|(view, key, hidden_by_default)| {
        *view == mode
            && !crate::shared_settings::shared_sidebar_settings_snapshot()
                .object()
                .get(*key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(*hidden_by_default)
    })
}

impl GhostexGpuiApp {
    fn web_side_panel(&self) -> Option<&WebSidePanel> {
        self.side_panels
            .get(&self.gpui_app_modal_active_project_id())
    }

    fn web_side_panel_mut(&mut self) -> &mut WebSidePanel {
        let project = self.gpui_app_modal_active_project_id();
        self.side_panels.entry(project).or_default()
    }

    pub(crate) fn web_side_panel_open(&self) -> bool {
        self.web_side_panel().is_some_and(|panel| panel.open)
    }

    /// The view the panel shows. One turned off in Settings while it was open gives way to the picker.
    fn web_side_panel_view(&self) -> Option<TitlebarMode> {
        self.web_side_panel()
            .filter(|panel| panel.open)
            .and_then(|panel| panel.active)
            .filter(|mode| view_offered(*mode))
    }

    /// Whether the picker is on screen (the desktop's `view_picker_open`).
    pub(crate) fn view_picker_open(&self) -> bool {
        self.web_side_panel_open()
            && self.web_side_chat_shown().is_none()
            && self.web_side_panel_view().is_none()
    }

    /// Whether the panel covers the chat: expanded by the user (the desktop's
    /// `view_panel_maximized`), or with no room beside the chat (`web_side_panel_covers_chat`).
    pub(crate) fn web_side_panel_expanded(&self) -> bool {
        self.web_side_panel_covers_chat()
            || self
                .web_side_panel()
                .is_some_and(|panel| panel.open && panel.expanded)
    }

    /// Closes the active project's panel when it has no room beside the chat, for the chat that is
    /// being opened. A panel that fits stays.
    pub(crate) fn web_uncover_chat(&mut self) {
        if self.web_side_panel_covers_chat() {
            let panel = self.web_side_panel_mut();
            panel.open = false;
            panel.expanded = false;
        }
    }

    /// What the panel shows changed: which chats are on screen is reported again.
    pub(crate) fn web_side_panel_changed(&mut self, cx: &mut Context<Self>) {
        self.web_report_shown_sessions(cx);
        cx.notify();
    }

    /// Brings the side chat's tab to the front, opening the panel.
    pub(crate) fn web_show_side_chat_tab(&mut self, cx: &mut Context<Self>) {
        self.side_chat_front = true;
        self.web_side_panel_mut().open = true;
        self.web_side_panel_changed(cx);
    }

    /// Forgets the side chat; a panel that held nothing else closes with it.
    pub(crate) fn web_drop_side_chat(&mut self) {
        let front = std::mem::take(&mut self.side_chat_front);
        if self.side_chat_open.take().is_none() {
            return;
        }
        let panel = self.web_side_panel_mut();
        if panel.tabs.is_empty() {
            panel.open = false;
        } else if front && panel.active.is_none() {
            panel.active = panel.last.or_else(|| panel.tabs.last().copied());
        }
    }

    /// The desktop's switcher list, holding the views a page can draw and Settings leaves on.
    pub(crate) fn titlebar_mode_switcher_items(&self) -> Vec<TitlebarModeSwitcherItem> {
        WEB_VIEWS
            .iter()
            .filter(|(mode, _, _)| view_offered(*mode))
            .map(|(mode, _, _)| TitlebarModeSwitcherItem {
                mode: *mode,
                is_available: true,
                disabled_reason: None,
            })
            .collect()
    }

    /// The header's side panel button (the desktop's `toggle_view_panel`).
    pub(crate) fn toggle_view_panel(&mut self, cx: &mut Context<Self>) {
        let side_chat = self.side_chat_front && self.side_chat_open.is_some();
        let panel = self.web_side_panel_mut();
        if panel.open {
            panel.open = false;
            panel.expanded = false;
        } else if side_chat {
            panel.open = true;
        } else {
            let target = panel
                .last
                .filter(|mode| panel.tabs.contains(mode) && view_offered(*mode))
                .or_else(|| panel.tabs.iter().copied().find(|mode| view_offered(*mode)));
            panel.open = true;
            panel.active = target;
            if target.is_none() {
                self.focus_view_picker(cx);
            }
        }
        self.web_side_panel_changed(cx);
    }

    pub(crate) fn open_view_picker(&mut self, cx: &mut Context<Self>) {
        self.side_chat_front = false;
        let panel = self.web_side_panel_mut();
        panel.open = true;
        panel.active = None;
        self.focus_view_picker(cx);
    }

    /// Gives the picker the keyboard, for its one-letter shortcuts; the next frame moves the focus
    /// (`render_web_side_panel`), since this has no window.
    pub(crate) fn focus_view_picker(&mut self, cx: &mut Context<Self>) {
        self.shell_focus = ShellFocusTarget::ProjectEditorSurface(TitlebarMode::Agents);
        self.view_picker_focus_pending = true;
        self.web_side_panel_changed(cx);
    }

    /// Opens a view's tab, or comes back to it.
    pub(crate) fn open_view_tab(
        &mut self,
        mode: TitlebarMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.web_open_view(mode, cx)
    }

    /// `open_view_tab` for callers without a window (a chat's Review all).
    pub(crate) fn web_open_view(&mut self, mode: TitlebarMode, cx: &mut Context<Self>) -> bool {
        if !view_offered(mode) {
            return false;
        }
        self.side_chat_front = false;
        let panel = self.web_side_panel_mut();
        if !panel.tabs.contains(&mode) {
            panel.tabs.push(mode);
        }
        panel.open = true;
        panel.active = Some(mode);
        panel.last = Some(mode);
        self.shell_focus = ShellFocusTarget::Page;
        self.web_side_panel_changed(cx);
        true
    }

    fn close_view_tab(&mut self, mode: TitlebarMode, cx: &mut Context<Self>) {
        let panel = self.web_side_panel_mut();
        let Some(index) = panel.tabs.iter().position(|tab| *tab == mode) else {
            return;
        };
        panel.tabs.remove(index);
        if panel.active == Some(mode) {
            let next = panel.tabs.get(index).or_else(|| panel.tabs.last()).copied();
            panel.active = next;
            panel.last = next;
            if next.is_none() {
                if self.side_chat_open.is_some() {
                    self.side_chat_front = true;
                } else {
                    self.focus_view_picker(cx);
                }
            }
        }
        self.web_side_panel_changed(cx);
    }

    pub(crate) fn open_gpui_settings_extensions_page(
        &mut self,
        _window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.open_web_settings_extensions(None, cx);
    }

    /// The picker's "Views" link.
    pub(crate) fn open_gpui_settings_views(
        &mut self,
        _window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.open_web_settings_extensions(Some("views"), cx);
    }

    fn open_web_settings_extensions(&mut self, tab: Option<&str>, cx: &mut Context<Self>) {
        let kind = GpuiAppModalKind::Settings;
        let message = serde_json::json!({
            "initialTab": "extensions",
            "initialExtensionsTab": tab,
            "modal": kind.modal_id(),
            "type": "open",
        });
        self.open_gpui_settings_modal(kind, &message, cx);
    }

    /// The side panel button, where and how the desktop header draws it.
    pub(crate) fn render_web_side_panel_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.web_side_panel_open();
        let tooltip = titlebar_tooltip_label("Toggle side panel", "toggleViewPanel");
        div()
            .id("web-header-panel-right")
            .role(gpui::Role::Button)
            .aria_label("Toggle side panel")
            .aria_expanded(open)
            .size(px(TITLEBAR_CONTROL_HEIGHT))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(TITLEBAR_BUTTON_RADIUS))
            .cursor_default()
            .when(open, |button| button.bg(titlebar_active_segment_color()))
            .hover(move |button| {
                button.bg(if open {
                    titlebar_active_segment_color()
                } else {
                    titlebar_button_hover_color()
                })
            })
            .child(titlebar_svg_icon(
                TITLEBAR_ICON_PANEL_RIGHT,
                16.0,
                titlebar_active_text_color(),
            ))
            .tooltip(move |window, cx| titlebar_tooltip(tooltip.clone(), window, cx))
            .on_click(cx.listener(|app, _, _, cx| app.toggle_view_panel(cx)))
            .into_any_element()
    }

    /// The panel's tab strip and what it shows, while it is open for the active project. The shell
    /// puts the strip in the header's band and the view beside the chat
    /// (`web_workarea_split_row`).
    pub(crate) fn render_web_side_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, AnyElement)> {
        // The Board's own poll runs only while the Board is what the panel shows.
        self.native_kanban_shown = false;
        if !self.web_side_panel_open() {
            self.view_picker_focus_pending = false;
            return None;
        }
        let side_chat = self.render_web_side_chat(cx);
        let view = self.web_side_panel_view().filter(|_| side_chat.is_none());
        if self.view_picker_open() && std::mem::take(&mut self.view_picker_focus_pending) {
            window.focus(&self.root_action_focus_handle, cx);
        }
        let content = match (side_chat, view) {
            (Some(side_chat), _) => side_chat,
            (None, Some(TitlebarMode::Changes)) => self.render_web_changes_view(window, cx),
            (None, Some(TitlebarMode::Kanban)) => self.render_web_beads_view(window, cx),
            _ => self.render_view_picker(cx),
        };
        let strip = self.render_web_view_tab_strip(view, cx);
        let panel = div()
            .id("ghostex-gpui-view-panel")
            .size_full()
            .overflow_hidden()
            // As the desktop's `render_project_editor_surface`; the picker and a side chat have it.
            .when_some(
                view.and_then(|_| crate::app::helpers::art_reading_wash()),
                |panel, wash| panel.bg(wash),
            )
            .child(content)
            .into_any_element();
        Some((strip, panel))
    }

    /// The panel's tabs and the `+` after them, at the desktop strip's sizes
    /// (`render/view_tab_strip.rs`), with an X in place of the `+` while no tab is open; then
    /// Expand and the panel toggles, which end the header while the panel is closed.
    fn render_web_view_tab_strip(
        &self,
        active: Option<TitlebarMode>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let strip = self.view_tabs.clone();
        let shown = |mode: &TitlebarMode| view_offered(*mode);
        let modes = self.web_side_panel().map(|panel| panel.tabs.as_slice());
        let modes = modes.unwrap_or_default().iter().copied().filter(shown);
        let last_mode = modes
            .clone()
            .last()
            .filter(|_| self.side_chat_open.is_none());
        let mut tabs: Vec<AnyElement> = modes
            .map(|mode| {
                strip_tab(
                    &mode.element_slug(),
                    mode.tab_label().into(),
                    mode.tab_icon(),
                    active == Some(mode),
                    (&strip, last_mode == Some(mode)),
                    cx,
                    move |app, window, cx| {
                        app.open_view_tab(mode, window, cx);
                    },
                    move |app, cx| app.close_view_tab(mode, cx),
                )
            })
            .collect();
        if let Some(session) = &self.side_chat_open {
            tabs.push(strip_tab(
                "side-chat",
                self.web_side_chat_title(session).into(),
                "titlebar/message-circle.svg",
                self.web_side_chat_shown().is_some(),
                (&strip, true),
                cx,
                |app, _, cx| app.web_show_side_chat_tab(cx),
                |app, cx| app.web_close_side_chat(None, cx),
            ));
        }
        let no_tabs = tabs.is_empty();
        strip.begin(tabs.len());
        let expanded = self.web_side_panel_expanded();
        h_flex()
            .id("ghostex-gpui-view-tab-strip")
            .flex_none()
            .h(px(WORKAREA_VIEW_TAB_STRIP_HEIGHT))
            .w_full()
            .items_center()
            .gap(px(WORKAREA_VIEW_TAB_GAP))
            .pl(px(6.0))
            .pr(px(WORKAREA_HEADER_EDGE_PADDING))
            .pb(px(2.0 * WORK_AREA_FRAME_BORDER))
            .overflow_hidden()
            .bg(glass_clear(project_editor_shell_background_color()))
            .text_color(titlebar_text_color())
            .font_family(crate::ui_fonts::UI_FONT)
            .child(
                h_flex()
                    .id("ghostex-gpui-view-tab-strip-row")
                    .on_hover(cx.listener(|app, over: &bool, _, cx| {
                        if !over && app.view_tabs.left() {
                            cx.notify();
                        }
                    }))
                    .flex_shrink(1.0)
                    .min_w_0()
                    .items_center()
                    .gap(px(WORKAREA_VIEW_TAB_GAP))
                    .overflow_hidden()
                    .child(
                        // Tabs that do not fit scroll; the `+` after them stays.
                        h_flex()
                            .id("ghostex-gpui-view-tabs")
                            .flex_shrink(1.0)
                            .min_w_0()
                            .items_center()
                            .gap(px(WORKAREA_VIEW_TAB_GAP))
                            .overflow_x_scroll()
                            .children(tabs),
                    )
                    .child(if no_tabs {
                        strip_button("ghostex-gpui-view-tab-close-panel", TITLEBAR_ICON_X, 14.0)
                            .role(gpui::Role::Button)
                            .aria_label("Close side panel")
                            .tooltip(|window, cx| {
                                Tooltip::new("Close side panel").build(window, cx)
                            })
                            .on_click(cx.listener(|app, _, _, cx| app.toggle_view_panel(cx)))
                    } else {
                        strip_button("ghostex-gpui-view-tab-add", TITLEBAR_ICON_PLUS, 14.0)
                            .role(gpui::Role::Button)
                            .aria_label("Open a view")
                            .tooltip(|window, cx| Tooltip::new("Open a view").build(window, cx))
                            .on_click(cx.listener(|app, _, _, cx| app.open_view_picker(cx)))
                    }),
            )
            .child(div().flex_1().min_w(px(8.0)))
            // Nothing to expand over while the panel has the chat's place already.
            .children((!self.web_side_panel_covers_chat()).then(|| {
                titlebar_split_button_frame(h_flex(), WORKAREA_VIEW_TAB_HEIGHT)
                    .flex_shrink_0()
                    .child(
                        strip_button(
                            "ghostex-gpui-view-tab-expand",
                            if expanded {
                                TITLEBAR_ICON_ARROWS_DIAGONAL_MINIMIZE
                            } else {
                                TITLEBAR_ICON_ARROWS_DIAGONAL
                            },
                            14.0,
                        )
                        .h_full()
                        .role(gpui::Role::Button)
                        .aria_label("Expand side panel")
                        .aria_expanded(expanded)
                        .when(expanded, |button| {
                            button.bg(titlebar_split_button_open_color())
                        })
                        .tooltip(|window, cx| {
                            titlebar_tooltip(
                                titlebar_tooltip_label("Expand side panel", "expandViewPanel"),
                                window,
                                cx,
                            )
                        })
                        .on_click(cx.listener(|app, _, _, cx| {
                            let panel = app.web_side_panel_mut();
                            panel.expanded = !panel.expanded;
                            cx.notify();
                        })),
                    )
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .mr(px(WORKAREA_HEADER_PINNED_GAP))
                    .child(self.render_web_panel_toggles(cx)),
            )
            .into_any_element()
    }
}

/// One tab of the strip.
fn strip_tab(
    slug: &str,
    label: gpui::SharedString,
    icon: &'static str,
    active: bool,
    (strip, last): (&TabStrip, bool),
    cx: &mut Context<GhostexGpuiApp>,
    open: impl Fn(&mut GhostexGpuiApp, &mut Window, &mut Context<GhostexGpuiApp>) + 'static,
    close: impl Fn(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>) + Clone + 'static,
) -> AnyElement {
    let cut = strip.cuts(
        &label,
        WORKAREA_HEADER_TITLE_TEXT_SIZE,
        2.0 + 2.0 * WORKAREA_VIEW_TAB_HORIZONTAL_PADDING
            + WORKAREA_VIEW_TAB_ICON_SIZE
            + 2.0 * 6.0
            + WORKAREA_VIEW_TAB_CLOSE_SIZE,
        cx,
    );
    let whole = label.clone();
    let closing = strip.clone();
    let close = move |app: &mut GhostexGpuiApp, cx: &mut Context<GhostexGpuiApp>| {
        closing.closing(last);
        close(app, cx);
    };
    div()
        .id(format!("ghostex-gpui-view-tab-{slug}"))
        .role(gpui::Role::Tab)
        .aria_label(label.clone())
        .aria_selected(active)
        .group("ghostex-gpui-view-tab")
        .relative()
        .flex()
        .h(px(WORKAREA_VIEW_TAB_HEIGHT))
        .map(|tab| strip.sized(tab, 1.0))
        .when(cut, |tab| {
            tab.tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
        })
        .items_center()
        .gap(px(6.0))
        .rounded(px(WORKAREA_VIEW_TAB_RADIUS))
        .border_1()
        .border_color(titlebar_split_button_border_color())
        .px(px(WORKAREA_VIEW_TAB_HORIZONTAL_PADDING))
        .text_size(px(WORKAREA_HEADER_TITLE_TEXT_SIZE))
        .cursor_default()
        .map(|tab| {
            if active {
                tab.bg(titlebar_active_segment_color())
                    .text_color(titlebar_active_text_color())
            } else {
                tab.text_color(titlebar_inactive_text_color()).hover(|tab| {
                    tab.bg(titlebar_button_hover_color())
                        .text_color(titlebar_active_text_color())
                })
            }
        })
        .on_click(cx.listener(move |app, _, window, cx| open(app, window, cx)))
        .on_mouse_up(MouseButton::Middle, {
            let close = close.clone();
            cx.listener(move |app, _, _, cx| close(app, cx))
        })
        .child(titlebar_svg_icon(
            icon,
            WORKAREA_VIEW_TAB_ICON_SIZE,
            if active {
                titlebar_active_text_color()
            } else {
                titlebar_icon_color()
            },
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.clone()),
        )
        .child(
            strip_button(
                format!("ghostex-gpui-view-tab-close-{slug}"),
                TITLEBAR_ICON_X,
                11.0,
            )
            .role(gpui::Role::Button)
            .aria_label(format!("Close {label}"))
            .size(px(WORKAREA_VIEW_TAB_CLOSE_SIZE))
            .when(!active, |close| {
                close
                    .opacity(0.0)
                    .group_hover("ghostex-gpui-view-tab", |close| close.opacity(1.0))
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                close(app, cx);
            })),
        )
        .into_any_element()
}

/// The strip's square icon button (the desktop's `render_view_tab_strip_icon_button`).
fn strip_button(
    id: impl Into<gpui::ElementId>,
    icon: &'static str,
    icon_size: f32,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .size(px(WORKAREA_VIEW_TAB_HEIGHT))
        .items_center()
        .justify_center()
        .rounded(px(WORKAREA_VIEW_TAB_RADIUS))
        .cursor_default()
        .hover(|button| button.bg(titlebar_button_hover_color()))
        .child(titlebar_svg_icon(icon, icon_size, titlebar_icon_color()))
}
