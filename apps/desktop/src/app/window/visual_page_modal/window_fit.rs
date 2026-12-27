//! The page window's size button between Hide and the ×, and a double click on its band: the window
//! fills the screen it is on, then stands centered over the main window, and so on.
//!
//! CDXC:SessionChat 2026-12-27 DECISION:
//! User: "in live page add maximize/unmaximize and center over window toggle button for live pages (between x and minimize button ) also make double clicking the titlebar of the live apge expand to fill the screen or double click to center it over ghostex main window but like 75% of width and 85% of height of the main window". From any other size or place the first press fills the screen and the next one centers. "Fills" is the usable part of the screen (no menu bar, Dock or panel), never the system's own full screen. A double click does this whatever the system's title bars do on one, which supersedes the system zoom the band had. A page beside the chat has neither, since it has no window of its own.
//! A frame the button gave the window is not remembered for the next page (`frame::PAGE_WINDOW`): only a page moved or resized by hand is, as before.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Pixels, Point, Size, StatefulInteractiveElement as _, Window, px, size,
};

use super::super::page_controls::{ControlGlass, control_button};
use super::{GpuiVisualPageModalWindow, frame};

mod desktop;

use desktop::Desktop;

/// The centered window's share of the main window's width and height.
const CENTERED_SHARE: Size<f32> = Size {
    width: 0.75,
    height: 0.85,
};
/// How long the system may take to give the window its frame (another one than asked for, on a
/// tiling desktop), which until then is the button's doing and not the reader's.
const SETTLING: Duration = Duration::from_millis(700);
/// How long the screens read last are good enough to tell whether the window fills one.
const SCREENS_GOOD_FOR: Duration = Duration::from_secs(5);
/// How far two frames may differ and still be the same one, in the system's own units.
const SAME_WITHIN: f32 = 2.5;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fit {
    FillsScreen,
    Centered,
}

/// The frame the button gave the window.
struct Placed {
    fit: Fit,
    at: Instant,
    frame: Bounds<Pixels>,
    /// Where it was against the main window, which carries it along on macOS.
    from_main: Option<Point<Pixels>>,
}

#[derive(Default)]
pub(super) struct WindowFit {
    placed: Option<Placed>,
    /// The window fills its screen, so the next press centers it.
    fills_screen: bool,
    desktop: Option<(Instant, Desktop)>,
    look: Option<gpui::Task<()>>,
    place: Option<gpui::Task<()>>,
}

impl GpuiVisualPageModalWindow {
    pub(super) fn window_fit_button(
        &self,
        glass: ControlGlass,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (icon, label) = if self.window_fit.fills_screen {
            (crate::TITLEBAR_ICON_WINDOW_RESTORE, "Center over Ghostex")
        } else {
            (crate::TITLEBAR_ICON_WINDOW_MAXIMIZE, "Maximize")
        };
        control_button("visual-page-window-fit", icon, label, glass)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_window_fit(window, cx)))
    }

    /// The page window's band, which moves the window and answers a double click as the button does.
    pub(super) fn window_fit_band(
        band: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let page = cx.weak_entity();
        crate::app::render::window_drag_region::child_window_drag_region_with_double_click(
            band,
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let _ = page.update(cx, |this, cx| this.toggle_window_fit(window, cx));
            }),
        )
    }

    pub(super) fn toggle_window_fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hidden || self.beside() {
            return;
        }
        self.close_more_menu(cx);
        let look = desktop::look(window, cx);
        self.window_fit.place = Some(cx.spawn_in(window, async move |this, cx| {
            let desktop = look.await;
            let Ok((Some((frame, was_maximized)), light)) = this
                .update_in(cx, |this, window, cx| {
                    (this.next_window_fit(desktop, window, cx), this.glass.light)
                })
            else {
                return;
            };
            desktop::place(frame, was_maximized, light, cx).await;
        }));
    }

    /// Where the window goes now, and whether the window manager itself had it maximized.
    fn next_window_fit(
        &mut self,
        desktop: Desktop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Bounds<Pixels>, bool)> {
        if self.hidden {
            return None;
        }
        let (now, main) = (desktop.page, desktop.main);
        let was_maximized = cfg!(target_os = "linux") && window.is_maximized();
        let fills = self.window_fit.fills_screen
            || was_maximized
            || desktop
                .screen_of(now)
                .is_some_and(|screen| same(screen.usable, now));
        let (fit, target) = if fills {
            (Fit::Centered, desktop.centered(now, main)?)
        } else {
            (Fit::FillsScreen, desktop.screen_of(now)?.usable)
        };
        self.window_fit.placed = Some(Placed {
            fit,
            at: Instant::now(),
            frame: target,
            from_main: main.map(|main| target.origin - main.origin),
        });
        self.window_fit.fills_screen = fit == Fit::FillsScreen;
        self.window_fit.desktop = Some((Instant::now(), desktop));
        // A move by hand from just before is kept at once, not half a second later over this one.
        if self._frame_save.take().is_some() {
            frame::PAGE_WINDOW.save();
        }
        cx.notify();
        Some((target, was_maximized))
    }

    /// The window moved, changed its size or just opened: keeps the button showing what its next
    /// press does. Returns whether the frame is one the button gave it.
    pub(super) fn follow_window_fit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = desktop::frame(window);
        let main = desktop::main_frame(cx);
        let from_main = main.map(|main| now.origin - main.origin);
        let mut fills_screen = false;
        let given = match self.window_fit.placed.as_mut() {
            Some(placed) if placed.at.elapsed() < SETTLING => {
                placed.frame = now;
                placed.from_main = from_main;
                fills_screen = placed.fit == Fit::FillsScreen;
                true
            }
            Some(placed) if same(placed.frame, now) => {
                fills_screen = placed.fit == Fit::FillsScreen;
                true
            }
            Some(placed) => {
                // Carried along by the main window.
                same_size(placed.frame.size, now.size)
                    && placed
                        .from_main
                        .zip(from_main)
                        .is_some_and(|(then, now)| near(then.x, now.x) && near(then.y, now.y))
            }
            None => false,
        };
        if !given {
            self.window_fit.placed = None;
            fills_screen = match &self.window_fit.desktop {
                Some((_, desktop)) => desktop
                    .screen_of(now)
                    .is_some_and(|screen| same(screen.usable, now)),
                None => false,
            };
            self.look_at_desktop(window, cx);
        }
        if self.window_fit.fills_screen != fills_screen {
            self.window_fit.fills_screen = fills_screen;
            cx.notify();
        }
        given
    }

    /// Reads the screens again when the last look is old.
    fn look_at_desktop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fresh = self
            .window_fit
            .desktop
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < SCREENS_GOOD_FOR);
        if fresh || self.window_fit.look.is_some() {
            return;
        }
        let look = desktop::look(window, cx);
        self.window_fit.look = Some(cx.spawn_in(window, async move |this, cx| {
            let desktop = look.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.window_fit.look = None;
                this.window_fit.desktop = Some((Instant::now(), desktop));
                if !this.hidden {
                    this.follow_window_fit(window, cx);
                }
            });
        }));
    }
}

impl Desktop {
    /// The screen that holds the most of a window at `frame`, else the first one.
    fn screen_of(&self, frame: Bounds<Pixels>) -> Option<&desktop::Screen> {
        self.screens
            .iter()
            .filter(|screen| shown(frame, screen.usable) > 0.0)
            .max_by(|a, b| shown(frame, a.usable).total_cmp(&shown(frame, b.usable)))
            .or_else(|| self.screens.first())
    }

    /// Centered over the main window, or on the page's own screen when the main window is closed,
    /// minimised or parked off every screen. Never smaller than the page window can be made, never
    /// off the screen.
    fn centered(
        &self,
        page: Bounds<Pixels>,
        main: Option<Bounds<Pixels>>,
    ) -> Option<Bounds<Pixels>> {
        let main = main.filter(|main| {
            !self.main_put_away
                && self.screens.iter().any(|screen| {
                    let on_screen = main.intersect(&screen.usable).size;
                    on_screen.width >= px(frame::GRAB_WIDTH * screen.unit)
                        && on_screen.height >= px(super::PAGE_BAND_HEIGHT * screen.unit)
                })
        });
        let screen = self.screen_of(main.unwrap_or(page))?;
        let over = main.unwrap_or(screen.usable);
        let size = size(
            (over.size.width * CENTERED_SHARE.width).max(frame::MIN_SIZE.width * screen.unit),
            (over.size.height * CENTERED_SHARE.height).max(frame::MIN_SIZE.height * screen.unit),
        );
        Some(frame::centred(
            over,
            size.map(|side| side.round()),
            screen.usable,
        ))
    }
}

fn shown(frame: Bounds<Pixels>, screen: Bounds<Pixels>) -> f32 {
    let shown = screen.intersect(&frame).size;
    f32::from(shown.width).max(0.0) * f32::from(shown.height).max(0.0)
}

fn near(a: Pixels, b: Pixels) -> bool {
    f32::from(a - b).abs() <= SAME_WITHIN
}

fn same_size(a: Size<Pixels>, b: Size<Pixels>) -> bool {
    near(a.width, b.width) && near(a.height, b.height)
}

fn same(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    near(a.origin.x, b.origin.x) && near(a.origin.y, b.origin.y) && same_size(a.size, b.size)
}
