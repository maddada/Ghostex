//! The ⋯ menus and the ⓘ note of the Devices page: one small button, its popover drawn inside the
//! Settings window.
use super::*;
use crate::app::window::settings_modal::{
    fields::settings_menu_panel, palette::SettingsPalette, tabs::remote::YOUR_COMPUTERS,
};
use gpui::{Anchor, anchored, deferred, point};
use std::rc::Rc;

type Run = Rc<dyn Fn(&mut GhostexGpuiApp, &mut Window, &mut Context<GhostexGpuiApp>)>;

/// The page's one open popover.
#[derive(Default)]
pub(super) struct Popover {
    open: Option<String>,
    focus: Option<gpui::FocusHandle>,
}

pub(super) struct Item {
    label: String,
    checked: bool,
    danger: bool,
    run: Run,
}

pub(super) enum MenuRow {
    Line,
    Item(Item),
}

pub(super) fn item(
    label: impl Into<String>,
    run: impl Fn(&mut GhostexGpuiApp, &mut Window, &mut Context<GhostexGpuiApp>) + 'static,
) -> MenuRow {
    let label: String = label.into();
    MenuRow::Item(Item {
        label: ghostex_i18n::tr(&label).to_owned(),
        checked: false,
        danger: false,
        run: Rc::new(run),
    })
}

impl MenuRow {
    pub(super) fn checked(mut self, on: bool) -> Self {
        if let Self::Item(item) = &mut self {
            item.checked = on;
        }
        self
    }

    pub(super) fn danger(mut self) -> Self {
        if let Self::Item(item) = &mut self {
            item.danger = true;
        }
        self
    }
}

/// How far the drawn icon sits inside its button. The button hangs over the content's edge by
/// this much, so the icon itself ends on it.
pub(super) const ICON_INSET: f32 = 6.;
const ICON: f32 = 16.;

impl GhostexGpuiApp {
    /// A ⋯ button and its menu. Without rows there is nothing to press.
    pub(super) fn dots_menu(
        &self,
        key: impl Into<String>,
        label: impl Into<gpui::SharedString>,
        rows: Vec<MenuRow>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if rows.is_empty() {
            return div()
                .flex_none()
                .w(px(ICON + ICON_INSET))
                .into_any_element();
        }
        let p = SettingsPalette::resolve(&self.gpui_native_panel_palette());
        self.popover(
            key.into(),
            label.into(),
            "titlebar/dots.svg",
            |cx| {
                let hover = titlebar_popup_menu_hover_color();
                let mut list = v_flex().min_w(px(200.)).p(px(6.));
                for (n, row) in rows.into_iter().enumerate() {
                    let MenuRow::Item(item) = row else {
                        list = list.child(
                            div()
                                .my(px(6.))
                                .h(px(1.))
                                .bg(titlebar_popup_menu_border_color()),
                        );
                        continue;
                    };
                    let color = if item.danger {
                        channel_color(false)
                    } else {
                        titlebar_popup_menu_foreground()
                    };
                    let run = item.run;
                    list = list.child(
                        h_flex()
                            .id(("devices-menu-row", n))
                            .role(gpui::Role::MenuItem)
                            .aria_label(item.label.clone())
                            .focusable()
                            .tab_stop(true)
                            .h(px(32.))
                            .px(px(10.))
                            .gap(px(20.))
                            .justify_between()
                            .items_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_color(color)
                            .hover(move |s| s.bg(hover))
                            .focus_visible(move |s| s.bg(hover))
                            .child(item.label)
                            .when(item.checked, |row| {
                                row.child(titlebar_svg_icon("titlebar/check.svg", 14., color))
                            })
                            .on_click(cx.listener(move |app, _, window, cx| {
                                cx.stop_propagation();
                                app.native_sidebar.checks.popover.open = None;
                                run(app, window, cx);
                                cx.notify();
                            })),
                    );
                }
                list
            },
            p,
            cx,
        )
    }

    /// An ⓘ button and the paragraphs behind it, each a few words and what they mean.
    #[cfg(not(ghostex_web))]
    pub(super) fn info_note(
        &self,
        key: &'static str,
        label: &'static str,
        about: &'static [(&'static str, &'static str)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = SettingsPalette::resolve(&self.gpui_native_panel_palette());
        self.popover(
            key.into(),
            ghostex_i18n::tr(label).into(),
            "titlebar/info-circle.svg",
            |_| {
                v_flex()
                    .w(px(420.))
                    .px(px(18.))
                    .py(px(16.))
                    .gap(px(12.))
                    .children(about.iter().map(|(title, line)| {
                        v_flex()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(ghostex_i18n::tr(title)),
                            )
                            .child(muted(*line))
                    }))
            },
            p,
            cx,
        )
    }

    fn popover(
        &self,
        key: String,
        label: gpui::SharedString,
        icon: &'static str,
        content: impl FnOnce(&mut Context<Self>) -> gpui::Div,
        p: SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = &self.native_sidebar.checks.popover;
        let open = state.open.as_ref() == Some(&key);
        let ink = titlebar_active_text_color();
        let hover = titlebar_popup_menu_hover_color();
        let pressed = key.clone();
        let panel = open.then(|| {
            // The panel's own backdrop is its first child, under the rows.
            settings_menu_panel(p, v_flex())
                .child(content(cx))
                .id("devices-popover")
                .occlude()
                .when_some(state.focus.as_ref(), |panel, focus| {
                    panel.track_focus(focus)
                })
                .text_size(px(13.))
                .text_color(titlebar_popup_menu_foreground())
                .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                    // This press only closes the menu: the rows under it are Agent access switches.
                    cx.stop_propagation();
                    app.native_sidebar.checks.popover.open = None;
                    cx.notify();
                }))
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, window, cx| {
                    // Nothing typed here goes on to the Settings search.
                    cx.stop_propagation();
                    match event.keystroke.key.as_str() {
                        "escape" => {
                            app.native_sidebar.checks.popover.open = None;
                            cx.notify();
                        }
                        "down" => window.focus_next(cx),
                        "up" => window.focus_prev(cx),
                        _ => {}
                    }
                }))
        });
        div()
            .relative()
            .flex_none()
            .mr(px(-ICON_INSET))
            .child(
                h_flex()
                    .id(gpui::ElementId::Name(
                        format!("devices-popover-{key}").into(),
                    ))
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .aria_expanded(open)
                    .focusable()
                    .tab_stop(true)
                    .size(px(ICON + 2. * ICON_INSET))
                    .justify_center()
                    .items_center()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .when(open, |b| b.bg(hover))
                    .hover(move |s| s.bg(hover))
                    .focus_visible(move |s| s.bg(hover))
                    .child(titlebar_svg_icon(icon, ICON, ink.opacity(0.72)))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        // It can sit in a row that is a switch.
                        cx.stop_propagation();
                        let popover = &mut app.native_sidebar.checks.popover;
                        popover.open =
                            (popover.open.as_ref() != Some(&pressed)).then(|| pressed.clone());
                        let focus = popover.focus.get_or_insert_with(|| cx.focus_handle());
                        window.focus(focus, cx);
                        cx.notify();
                    })),
            )
            .children(panel.map(|panel| {
                div().absolute().bottom_0().right_0().size_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .offset(point(px(0.), px(4.)))
                            .snap_to_window_with_margin(px(8.))
                            .child(panel),
                    )
                    .with_priority(1),
                )
            }))
            .into_any_element()
    }

    /// What can be done with a computer wherever it shows: its screen.
    pub(super) fn computer_menu(&self, id: &str) -> Vec<MenuRow> {
        if self.is_this_computer(id) {
            return vec![];
        }
        let screen = id.to_owned();
        #[cfg(not(ghostex_web))]
        if self.remote_screen_can_turn_on(id) {
            let label = if self.remote_screen_turning_on(id) {
                "Turning on Remote screen…"
            } else {
                "Turn on Remote screen"
            };
            return vec![item(label, move |app, _, cx| {
                app.remote_screen_turn_on(screen.clone(), cx)
            })];
        }
        vec![item("Open screen", move |app, _, cx| {
            #[cfg(not(ghostex_web))]
            if app.remote_screen_open_available(&screen) {
                app.remote_screen_open(screen.clone(), cx);
                return;
            }
            app.show_connections(&screen, cx);
            app.native_sidebar.checks.screen_help = Some(screen.clone());
        })]
    }

    /// Opens a computer's connections under the list, as clicking it in the map does.
    pub(super) fn show_connections(&mut self, id: &str, cx: &mut Context<Self>) {
        let checks = &mut self.native_sidebar.checks;
        checks.expanded = selection_key_for_computer(checks, id);
        checks.pair = None;
        checks.screen_help = None;
        scroll_down(&checks.scroll);
        cx.notify();
    }

    /// Shows Your devices for a row of the page menu whose result is there, and answers whether it
    /// was already open, so the row can turn what it shows off again.
    fn bring_overview(&mut self, cx: &mut Context<Self>) -> bool {
        let there = self.on_devices_overview();
        if !there {
            self.show_controls(YOUR_COMPUTERS, cx);
        }
        there
    }

    /// The menu beside Connect a computer.
    pub(super) fn page_menu(&self, c: &Checks, cx: &mut Context<Self>) -> AnyElement {
        let trouble = !failures(c).is_empty();
        let several = computers(c).len() >= 2;
        let there = self.on_devices_overview();
        let mut rows = vec![];
        if several {
            rows.push(item("Connect two computers…", |app, _, cx| {
                if app.bring_overview(cx) || !app.native_sidebar.checks.picker_open {
                    app.toggle_connect_picker(cx)
                }
            }));
        }
        if !c.busy && c.running.is_none() {
            rows.push(item("Check now", |app, _, cx| {
                // First: opening the page reads the computers quietly, and a check asked for
                // while that read runs is dropped.
                app.request_device_checks(true, cx);
                app.bring_overview(cx);
            }));
        }
        if several {
            rows.push(
                item("What the arrows mean", |app, _, cx| {
                    let there = app.bring_overview(cx);
                    let c = &mut app.native_sidebar.checks;
                    c.legend = !(there && c.legend);
                    cx.notify();
                })
                .checked(there && c.legend),
            );
        }
        if trouble {
            rows.push(
                item("Connection details", |app, _, cx| {
                    let there = app.bring_overview(cx);
                    let c = &mut app.native_sidebar.checks;
                    c.details = !(there && c.details);
                    if c.details {
                        scroll_down(&c.scroll);
                    }
                    cx.notify();
                })
                .checked(there && c.details),
            );
        }
        #[cfg(not(ghostex_web))]
        if let Some(hub) = c.mesh.shown.as_ref().and_then(Self::main_to_change) {
            rows.push(item("Change main computer…", move |app, window, cx| {
                app.ask_about_mesh(super::mesh::Ask::Main(hub.clone()), window, cx)
            }));
        }
        #[cfg(not(ghostex_web))]
        if c.pairs.any() || c.pairs.open {
            rows.push(
                item("Approved pairs", |app, _, cx| {
                    let there = app.bring_overview(cx);
                    let c = &mut app.native_sidebar.checks;
                    c.pairs.open = !(there && c.pairs.open);
                    if c.pairs.open {
                        scroll_down(&c.scroll);
                    }
                    cx.notify();
                })
                .checked(there && c.pairs.open),
            );
        }
        self.dots_menu("page", "More for Devices", rows, cx)
    }
}
