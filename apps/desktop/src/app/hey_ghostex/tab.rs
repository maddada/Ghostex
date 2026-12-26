//! The tab at the screen's edge: there while Hey Ghostex is on, so the user always sees that the
//! microphone is open.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User picked "Tab at the screen edge" (Q2474): a small tab that can be dragged to any height, the same on every computer; a click pauses listening.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Bounds, Context, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Subscription, WeakEntity, Window, WindowBackgroundAppearance, canvas, div,
    point, px, rgb, size,
};

use super::floating::{Floating, TITLE, watch};
use super::picture::INK;
use super::screens;
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::glass::SolidPalette;
use crate::app::ghostex_capture::placement::Screen;
use crate::app::ghostex_capture::platform;

const WIDTH: f32 = 24.0;
const HEIGHT: f32 = 52.0;
const RADIUS: f32 = 10.0;
/// A press that moves less is a click.
const DRAG: f32 = 4.0;
/// Beside a hovered tab: what it is doing.
const LABEL_MOST: f32 = 340.0;
const HOVER_LEAVE: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct Tab {
    window: Option<Floating<TabView>>,
    opening: bool,
    hidden: bool,
    press: Option<Press>,
    hovered: bool,
    /// Counts the hovers, so an old one's end doesn't close a new one.
    hovers: u64,
    on_left: bool,
}

struct Press {
    pointer: Point<Pixels>,
    /// From the pointer to the tab's corner.
    corner: Point<Pixels>,
    dragging: bool,
}

impl GhostexGpuiApp {
    /// How many pixels a point is on the tab's screen.
    pub(super) fn hey_ghostex_scale(&self) -> f32 {
        self.hey_ghostex
            .tab
            .window
            .as_ref()
            .map_or(1.0, |window| window.scale)
    }

    /// What the tab says while the mouse is on it.
    fn hey_ghostex_status(&self) -> String {
        let hey = &self.hey_ghostex;
        if hey.saved.paused {
            "Paused. Click to listen again".to_string()
        } else if let Some(problem) = &hey.problem {
            problem.clone()
        } else if hey.checking {
            "I heard something".to_string()
        } else {
            "Listening for \u{201c}Hey Ghostex\u{201d}. Click to pause".to_string()
        }
    }

    fn hey_ghostex_tab_frame(&self, screens: &[Screen]) -> Option<(Bounds<Pixels>, bool)> {
        let saved = &self.hey_ghostex.saved;
        let screen = saved
            .tab_screen
            .as_ref()
            .and_then(|key| screens.iter().find(|screen| screen.key == *key))
            .or_else(|| screens.first())?
            .visible;
        let width = if self.hey_ghostex.tab.hovered {
            (WIDTH + 24.0 + self.hey_ghostex_status().chars().count() as f32 * 6.6).min(LABEL_MOST)
        } else {
            WIDTH
        };
        let middle =
            screen.top() + screen.size.height * saved.tab_at.unwrap_or(0.44).clamp(0.0, 1.0);
        let top = (middle - px(HEIGHT / 2.0)).clamp(screen.top(), screen.bottom() - px(HEIGHT));
        let left = if saved.tab_left {
            screen.left()
        } else {
            screen.right() - px(width)
        };
        Some((
            Bounds::new(point(left, top), size(px(width), px(HEIGHT))),
            saved.tab_left,
        ))
    }

    pub(super) fn open_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        self.redraw_hey_ghostex(cx);
        if self.hey_ghostex.tab.window.is_some() {
            return self.place_hey_ghostex_tab(cx);
        }
        if self.hey_ghostex.tab.opening {
            return;
        }
        // The scale is known once a window is open: the place is set again then.
        let Some((frame, on_left)) = self.hey_ghostex_tab_frame(&screens::all(1.0, cx)) else {
            return;
        };
        self.hey_ghostex.tab.opening = true;
        self.hey_ghostex.tab.on_left = on_left;
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let owner = app.clone();
            let window = Floating::open(
                TITLE,
                frame,
                WindowBackgroundAppearance::Transparent,
                cx,
                move |_, cx| {
                    cx.new(|cx| TabView {
                        _observe: watch(&owner, cx),
                        app: owner.clone(),
                    })
                },
            );
            let Some(app) = app.upgrade() else {
                return;
            };
            app.update(cx, |app, cx| {
                let wanted = std::mem::take(&mut app.hey_ghostex.tab.opening);
                match window {
                    Some(window) if wanted => {
                        app.hey_ghostex.tab.window = Some(window);
                        app.place_hey_ghostex_tab(cx);
                        if app.hey_ghostex.tab.hidden {
                            app.hey_ghostex.tab.hidden = false;
                            app.hide_hey_ghostex_tab(cx);
                        }
                    }
                    Some(window) => window.close(cx),
                    None => {}
                }
            });
        });
    }

    pub(super) fn close_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = std::mem::take(&mut self.hey_ghostex.tab).window {
            window.close(cx);
        }
    }

    pub(super) fn place_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        let screens = screens::all(self.hey_ghostex_scale(), cx);
        let Some((frame, on_left)) = self.hey_ghostex_tab_frame(&screens) else {
            return;
        };
        let tab = &mut self.hey_ghostex.tab;
        tab.on_left = on_left;
        if let Some(window) = tab.window.as_mut() {
            window.place(frame, cx);
        }
    }

    pub(super) fn hide_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        let tab = &mut self.hey_ghostex.tab;
        if !std::mem::replace(&mut tab.hidden, true)
            && let Some(window) = &tab.window
        {
            platform::hide_window(window.native);
        }
        self.redraw_hey_ghostex(cx);
    }

    pub(super) fn show_hey_ghostex_tab(&mut self, cx: &mut Context<Self>) {
        let tab = &mut self.hey_ghostex.tab;
        if std::mem::replace(&mut tab.hidden, false)
            && let Some(window) = &tab.window
        {
            platform::show_window(window.native, false);
        }
        self.redraw_hey_ghostex(cx);
    }

    fn hey_ghostex_tab_pressed(&mut self) {
        let tab = &mut self.hey_ghostex.tab;
        let Some(window) = &tab.window else {
            return;
        };
        tab.press = platform::pointer(window.scale).map(|pointer| Press {
            pointer,
            corner: window.frame.origin - pointer,
            dragging: false,
        });
    }

    fn hey_ghostex_tab_dragged(&mut self, cx: &mut Context<Self>) {
        let tab = &mut self.hey_ghostex.tab;
        let (Some(window), Some(press)) = (tab.window.as_mut(), tab.press.as_mut()) else {
            return;
        };
        let Some(pointer) = platform::pointer(window.scale) else {
            return;
        };
        let moved = pointer - press.pointer;
        if !press.dragging && f32::from(moved.x).hypot(f32::from(moved.y)) < DRAG {
            return;
        }
        press.dragging = true;
        window.place(Bounds::new(pointer + press.corner, window.frame.size), cx);
    }

    fn hey_ghostex_tab_released(&mut self, cx: &mut Context<Self>) {
        let Some(press) = self.hey_ghostex.tab.press.take() else {
            return;
        };
        if !press.dragging {
            return self.toggle_hey_ghostex_pause(cx);
        }
        let Some(frame) = self
            .hey_ghostex
            .tab
            .window
            .as_ref()
            .map(|window| window.frame)
        else {
            return;
        };
        let screens = screens::all(self.hey_ghostex_scale(), cx);
        if let Some(screen) =
            screens::at(&screens, frame.center()).and_then(|index| screens.get(index))
        {
            let visible = screen.visible;
            let saved = &mut self.hey_ghostex.saved;
            saved.tab_screen = Some(screen.key.clone());
            saved.tab_at = Some((frame.center().y - visible.top()) / visible.size.height);
            saved.tab_left = frame.center().x < visible.center().x;
            saved.save();
        }
        self.place_hey_ghostex_tab(cx);
        self.redraw_hey_ghostex(cx);
    }

    fn hey_ghostex_tab_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        let tab = &mut self.hey_ghostex.tab;
        tab.hovers += 1;
        if hovered {
            tab.hovered = true;
            if tab.press.is_none() {
                self.place_hey_ghostex_tab(cx);
            }
            return self.redraw_hey_ghostex(cx);
        }
        let hovers = tab.hovers;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_LEAVE).await;
            let _ = this.update(cx, |app, cx| {
                let tab = &mut app.hey_ghostex.tab;
                if tab.hovers == hovers && tab.press.is_none() {
                    tab.hovered = false;
                    app.place_hey_ghostex_tab(cx);
                    app.redraw_hey_ghostex(cx);
                }
            });
        })
        .detach();
    }
}

pub(super) struct TabView {
    app: WeakEntity<GhostexGpuiApp>,
    _observe: Subscription,
}

/// Follows a held button wherever the pointer is (CDXC:GhostexCapture 2026-10-24 on `drag_tracker`
/// in ghostex_capture/icon_window.rs).
fn drag_tracker(app: WeakEntity<GhostexGpuiApp>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && event.pressed_button == Some(MouseButton::Left)
                {
                    let _ = app.update(cx, |app, cx| app.hey_ghostex_tab_dragged(cx));
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

impl Render for TabView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = SolidPalette::resolve();
        let Some(owner) = self.app.upgrade() else {
            return div().into_any_element();
        };
        let app = owner.read(cx);
        let hey = &app.hey_ghostex;
        let off = hey.saved.paused || hey.problem.is_some();
        let color = if hey.checking {
            rgb(INK).into()
        } else if off {
            c.faint
        } else {
            c.body
        };
        let microphone = if off {
            "titlebar/microphone-off.svg"
        } else {
            "titlebar/microphone.svg"
        };
        let left = hey.tab.on_left;
        let icons = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(WIDTH - 1.0))
            .items_center()
            .gap(px(6.0))
            .children(
                ["titlebar/ghostex.svg", microphone]
                    .map(|icon| gpui::svg().path(icon).size(px(14.0)).text_color(color)),
            );
        let label = hey.tab.hovered.then(|| {
            div()
                .flex_1()
                .min_w_0()
                .px(px(8.0))
                .text_size(px(12.0))
                .line_height(px(16.0))
                .max_h(px(32.0))
                .overflow_hidden()
                .text_color(c.body)
                .child(app.hey_ghostex_status())
        });
        let call = |act: fn(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>)| {
            let app = self.app.clone();
            move |cx: &mut gpui::App| {
                let _ = app.update(cx, |app, cx| act(app, cx));
            }
        };
        let pressed = call(|app, _| app.hey_ghostex_tab_pressed());
        let released = call(GhostexGpuiApp::hey_ghostex_tab_released);
        let released_away = call(GhostexGpuiApp::hey_ghostex_tab_released);
        let hovering = self.app.clone();
        div()
            .id("hey-ghostex-tab")
            .size_full()
            .relative()
            .flex()
            .when(!left, |tab| tab.flex_row_reverse())
            .items_center()
            .overflow_hidden()
            .cursor_pointer()
            .bg(c.surface)
            .border_1()
            .border_color(c.edge)
            .map(|tab| {
                if left {
                    tab.border_l_0().rounded_r(px(RADIUS))
                } else {
                    tab.border_r_0().rounded_l(px(RADIUS))
                }
            })
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                pressed(cx)
            })
            .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                released(cx)
            })
            .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                released_away(cx)
            })
            .on_hover(move |hovered, _, cx| {
                let hovered = *hovered;
                let _ = hovering.update(cx, |app, cx| app.hey_ghostex_tab_hovered(hovered, cx));
            })
            .child(drag_tracker(self.app.clone()))
            .child(icons)
            .children(label)
            .into_any_element()
    }
}
