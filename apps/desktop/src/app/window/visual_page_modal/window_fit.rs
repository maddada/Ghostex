//! The page window's size button between Hide and the ×, and a double click on its band: the window
//! fills the screen it is on, then stands centered over the main window, and so on.
//!
//! CDXC:SessionChat 2026-12-27 DECISION:
//! User: "in live page add maximize/unmaximize and center over window toggle button for live pages (between x and minimize button ) also make double clicking the titlebar of the live apge expand to fill the screen or double click to center it over ghostex main window but like 75% of width and 85% of height of the main window". From any other size or place the first press fills the screen and the next one centers. "Fills" is the usable part of the screen (no menu bar, Dock or panel), never the system's own full screen. A double click does this whatever the system's title bars do on one, which supersedes the system zoom the band had. A page beside the chat has neither, since it has no window of its own.
//!
//! CDXC:SessionChat 2026-12-28 DECISION:
//! User: "Make it remember the last state I had for a live page. If I had maximized it to remain, it should go back to maximized, and the same for centered, then it should be. This button should actually overwrite what I did by hand" and "make it, let's say, 5% wider in terms of how wide it is compared to the main window". The next page opens maximized or centered as the last one was, also after a restart, worked out anew from where the main window and the screens are then (`KeptFit`), and centered is 80% of the main window's width. A page dragged or resized by hand after that is the newest state and is what the next one takes. Supersedes the 75%, and that only a frame made by hand was remembered. A page put aside keeps its own state and comes back with it (CDXC:SessionChat 2026-11-11 in app/visual_page_hidden.rs).
//!
//! CDXC:SessionChat 2026-12-28 DECISION:
//! User: "pls increase the height of the live page window when centered by 7% more compared to the main window it's appearing above it's too short now". Centered is 92% of the main window's height, which supersedes the 85%, and never larger than the usable part of the screen.
//!
//! CDXC:SessionChat 2026-12-28 DECISION:
//! User, on a Mac: "when I double-tap to expand the live page, it does it very abruptly. The expand and center, when I double-tap or when I click on the button, please fix this. Make it expand exactly the same smooth way" as the main window's double click. On macOS a press, either one and in both directions, takes the window to its frame with the motion macOS fills the screen with (`glide_window_to_frame`), at once with Reduce motion on. A page that opens or comes back stands in its frame at once. Windows and Linux are asked for a frame and draw no motion of their own there, so nothing changes on them.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, InteractiveElement as _, MouseButton, Pixels, Point, Size,
    StatefulInteractiveElement as _, Window, px, size,
};

use super::super::page_controls::{ControlGlass, size_button};
use super::{GpuiVisualPageModalWindow, frame};

mod desktop;

#[cfg(target_os = "linux")]
pub(super) use desktop::stand_on_its_screen;
#[cfg(target_os = "linux")]
pub(crate) use desktop::stand_where_left;
use desktop::{Desktop, Screen};

/// The centered window's share of the main window's width and height.
const CENTERED_SHARE: Size<f32> = Size {
    width: 0.80,
    height: 0.92,
};
/// How long the system may take to give the window its frame (another one than asked for, on a
/// tiling desktop), which until then is the button's doing and not the reader's.
const SETTLING: Duration = Duration::from_millis(700);
/// The same for a window that opens. Linux tells no held mouse button, so there a longer time could
/// swallow a resize of the reader's.
const OPENING: Duration = match cfg!(target_os = "linux") {
    true => SETTLING,
    false => Duration::from_millis(3000),
};
/// How long the screens read last are good enough to tell whether the window fills one.
const SCREENS_GOOD_FOR: Duration = Duration::from_secs(5);
/// How long the system may take to move windows off a screen that went away and say so.
const SCREENS_CHANGING: Duration = Duration::from_millis(900);
/// When a window that opens is given its frame again on Linux, counted from when it shows.
///
/// CDXC:PlatformSupport 2026-12-28 WHY:
/// Hyprland moves a window that opens as large as its screen a border's width aside after it showed it in its place, and shows one that opens on a screen with another scale at the wrong size, while the X server still reports the size that was asked for. Only asking once more, after the window is there, puts both right.
const LOOK_AGAIN: &[Duration] = match cfg!(target_os = "linux") {
    true => &[Duration::from_millis(400), Duration::from_millis(1000)],
    false => &[],
};
/// How far two frames may differ and still be the same one, in the system's own units.
const SAME_WITHIN: f32 = 2.5;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fit {
    FillsScreen,
    Centered,
}

/// What the button made of a page window, kept for the next one (`frame::PAGE_WINDOW`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct KeptFit {
    fit: Fit,
    /// The screen the page window was on (`Screen::kept`).
    screen: Screen,
    /// It filled another screen than the main window's, and goes back to that one.
    apart: bool,
}

impl KeptFit {
    pub(super) fn written(&self) -> serde_json::Value {
        let usable = self.screen.usable;
        serde_json::json!({
            "size": match self.fit {
                Fit::FillsScreen => "maximized",
                Fit::Centered => "centered",
            },
            "apart": self.apart,
            "screen": [
                f32::from(usable.origin.x),
                f32::from(usable.origin.y),
                f32::from(usable.size.width),
                f32::from(usable.size.height),
            ],
            "unit": self.screen.unit,
        })
    }

    pub(super) fn read(value: &serde_json::Value) -> Option<Self> {
        let side = |index: usize| Some(px(value["screen"][index].as_f64()? as f32));
        Some(Self {
            fit: match value["size"].as_str()? {
                "maximized" => Fit::FillsScreen,
                "centered" => Fit::Centered,
                _ => return None,
            },
            apart: value["apart"].as_bool().unwrap_or_default(),
            screen: Screen {
                usable: Bounds::new(gpui::point(side(0)?, side(1)?), size(side(2)?, side(3)?)),
                unit: value["unit"].as_f64().filter(|unit| *unit > 0.0)? as f32,
            },
        })
    }

    /// The window's frame on the desktop as it is now.
    fn frame(&self, desktop: &Desktop) -> Option<Bounds<Pixels>> {
        if self.fit == Fit::Centered {
            return desktop.centered();
        }
        let own = desktop
            .screens
            .iter()
            .find(|screen| self.apart && same_screen(screen.usable, self.screen.now().usable));
        let screen =
            own.or_else(|| desktop.screen_of(desktop.main_on_screen().unwrap_or(desktop.page)))?;
        Some(screen.usable)
    }
}

/// Where a page window opens after one the button gave its frame, over the main window
/// `main_native` at `main`, both in points in the space all displays share. `None` when the last
/// one was placed by hand, or when the main window is on no screen; `hold_window_fit` puts the
/// window right once it is open in any case.
pub(crate) fn opening_frame(
    main_native: usize,
    main: Bounds<Pixels>,
    by_offset: Bounds<Pixels>,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let kept = frame::PAGE_WINDOW.fit()?;
    let desktop = desktop::before_opening(main_native, main, by_offset, kept.screen.now(), cx);
    desktop.main_on_screen()?;
    let target = kept.frame(&desktop)?;
    let unit = desktop.screen_of(target)?.unit;
    Some(target.map(|side| side / unit))
}

/// The frame the button gave the window.
struct Placed {
    kept: KeptFit,
    at: Instant,
    /// The window opened or came back with it, and was not given it by a press.
    opening: bool,
    /// The frame asked for, and the one the system gave.
    target: Bounds<Pixels>,
    frame: Bounds<Pixels>,
    /// The screens it was worked out for; empty until they are known.
    screens: Vec<Screen>,
    /// Where it was against the main window, which carries it along on macOS.
    from_main: Option<Point<Pixels>>,
}

impl WindowFit {
    /// Whether a new frame is still the system giving the window `placed`'s, and not the reader's
    /// own move, which starts with a press.
    fn is_settling(&self, placed: &Placed) -> bool {
        let limit = if placed.opening { OPENING } else { SETTLING };
        (self.placing || placed.at.elapsed() < limit)
            && !self.grabbed
            && !(placed.opening
                && crate::app::ghostex_capture::platform::primary_mouse_button_down())
    }
}

/// A frame the button gave the window, and the screens it was worked out for.
pub(super) struct LeftFit {
    kept: KeptFit,
    screens: Vec<Screen>,
}

#[derive(Default)]
pub(super) struct WindowFit {
    placed: Option<Placed>,
    /// The window fills its screen, so the next press centers it.
    fills_screen: bool,
    desktop: Option<(Instant, Desktop)>,
    look: Option<gpui::Task<()>>,
    place: Option<gpui::Task<()>>,
    /// The window is being given its frame.
    placing: bool,
    /// The band was pressed since the window got its frame, so it moves with the pointer.
    grabbed: bool,
    screens_changed: Option<gpui::Task<()>>,
}

impl GpuiVisualPageModalWindow {
    pub(super) fn window_fit_button(
        &self,
        glass: ControlGlass,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let fills = self.window_fit.fills_screen;
        size_button("visual-page-window-fit", fills, glass, 1.0)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_window_fit(window, cx)))
    }

    /// The page window's band, which moves the window and answers a double click as the button does.
    pub(super) fn window_fit_band(
        band: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let page = cx.weak_entity();
        let band = band.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, _| this.window_fit.grabbed = true),
        );
        crate::app::render::window_drag_region::child_window_drag_region_with_double_click(
            band,
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let _ = page.update(cx, |this, cx| this.toggle_window_fit(window, cx));
            }),
        )
    }

    /// The window's edges on a desktop that gives it none. A press on one is the reader's, so the
    /// frame it makes counts as theirs at once.
    #[cfg(all(target_os = "linux", not(ghostex_web)))]
    pub(super) fn edge_strips(
        &self,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::Div> {
        crate::app::render::linux_window_edges::window_edge_strips(px(width), window)
            .into_iter()
            .map(|strip| {
                strip.capture_any_mouse_down(
                    cx.listener(|this, _, _, _| this.window_fit.grabbed = true),
                )
            })
            .collect()
    }

    pub(super) fn toggle_window_fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hidden || self.beside() {
            return;
        }
        self.close_more_menu(cx);
        self.close_split_menu(cx);
        let look = desktop::look(window, cx);
        self.window_fit.place = Some(cx.spawn_in(window, async move |this, cx| {
            let desktop = look.await;
            let Ok((Some((frame, was_maximized)), light)) = this
                .update_in(cx, |this, window, cx| {
                    (this.next_window_fit(desktop, window, cx), this.glass.light)
                })
            else {
                // It took the place of one that may not have been done.
                let _ = this.update(cx, |this, _| this.window_fit.placing = false);
                return;
            };
            desktop::place(frame, was_maximized, light, true, cx).await;
            let _ = this.update(cx, |this, _| this.window_fit.placing = false);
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
            (Fit::Centered, desktop.centered()?)
        } else {
            (Fit::FillsScreen, desktop.screen_of(now)?.usable)
        };
        let screen = *desktop.screen_of(target)?;
        let main_screen = desktop
            .main_on_screen()
            .and_then(|main| desktop.screen_of(main));
        let kept = KeptFit {
            fit,
            screen: screen.kept(),
            apart: fit == Fit::FillsScreen && main_screen != Some(&screen),
        };
        // In the place of a move by hand from just before, which must not be saved after it.
        self._frame_save = None;
        self.window_fit.screens_changed = None;
        self.window_fit.grabbed = false;
        let over = main.unwrap_or(target).map(|side| side / screen.unit);
        frame::PAGE_WINDOW.keep_fit(over, target.map(|side| side / screen.unit), kept);
        self.window_goes_to(kept, target, desktop, false);
        cx.notify();
        Some((target, was_maximized))
    }

    fn window_goes_to(
        &mut self,
        kept: KeptFit,
        target: Bounds<Pixels>,
        desktop: Desktop,
        opening: bool,
    ) {
        self.window_fit.placed = Some(Placed {
            kept,
            at: Instant::now(),
            opening,
            target,
            frame: target,
            screens: desktop.screens.clone(),
            from_main: desktop.main.map(|main| target.origin - main.origin),
        });
        self.window_fit.placing = true;
        self.window_fit.fills_screen = kept.fit == Fit::FillsScreen;
        self.window_fit.desktop = Some((Instant::now(), desktop));
    }

    /// A page window that just opened takes what the button made of the last one, if it did.
    pub(super) fn open_with_window_fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match frame::PAGE_WINDOW.fit() {
            Some(kept) => self.hold_window_fit(kept, window, cx),
            None => {
                self.follow_window_fit(window, cx);
                #[cfg(target_os = "linux")]
                stand_where_left(window, cx);
            }
        }
    }

    /// A page window that was put aside is back: centered over where the main window is now, or
    /// filling the screen it filled while there is one. One placed by hand is where it was left.
    pub(crate) fn renew_window_fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(placed) = &self.window_fit.placed {
            let kept = KeptFit {
                apart: true,
                ..placed.kept
            };
            self.hold_window_fit(kept, window, cx);
        } else {
            #[cfg(target_os = "linux")]
            stand_where_left(window, cx);
        }
    }

    /// Gives the window `kept`'s frame as it is on the desktop now. The reader's own move or press
    /// meanwhile wins.
    fn hold_window_fit(&mut self, kept: KeptFit, window: &mut Window, cx: &mut Context<Self>) {
        let now = desktop::frame(window);
        self.window_fit.placed = Some(Placed {
            kept,
            at: Instant::now(),
            opening: true,
            target: now,
            frame: now,
            screens: Vec::new(),
            from_main: None,
        });
        self.window_fit.grabbed = false;
        // Until the last look is over; a window can take seconds to show on a busy computer.
        self.window_fit.placing = true;
        self.window_fit.fills_screen = kept.fit == Fit::FillsScreen;
        self.window_fit.place = Some(cx.spawn_in(window, async move |this, cx| {
            let mut again = LOOK_AGAIN.iter();
            loop {
                let Ok(look) = this.update_in(cx, |_, window, cx| desktop::look(window, cx)) else {
                    return;
                };
                let desktop = look.await;
                let Ok(next) = this.update_in(cx, |this, window, _| {
                    let held = this.window_fit.placed.as_ref();
                    if this.hidden || held.is_none_or(|placed| placed.kept != kept) {
                        return None;
                    }
                    let (now, target) = (desktop.page, kept.frame(&desktop)?);
                    this.window_goes_to(kept, target, desktop, true);
                    let was_maximized = cfg!(target_os = "linux") && window.is_maximized();
                    Some((now, target, was_maximized, this.glass.light))
                }) else {
                    return;
                };
                let Some((now, target, was_maximized, light)) = next else {
                    let _ = this.update(cx, |this, _| this.window_fit.placing = false);
                    return;
                };
                if now != target {
                    desktop::place(target, was_maximized, light, false, cx).await;
                }
                #[cfg(target_os = "linux")]
                if now == target {
                    desktop::ask_again(target, cx).await;
                }
                let Some(pause) = again.next() else {
                    let _ = this.update(cx, |this, _| {
                        this.window_fit.placing = false;
                        if let Some(placed) = &mut this.window_fit.placed {
                            placed.at = Instant::now();
                        }
                    });
                    return;
                };
                #[cfg(target_os = "linux")]
                desktop::shown_on_screen(cx).await;
                cx.background_executor().timer(*pause).await;
            }
        }));
    }

    /// The window left the frame the button gave it. A screen that came or went moves windows too,
    /// and that is not the reader's doing: the window then takes its frame on the screens there are.
    pub(super) fn left_window_fit(
        &mut self,
        left: LeftFit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.window_fit.screens_changed = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SCREENS_CHANGING).await;
            let Ok(look) = this.update_in(cx, |_, window, cx| desktop::look(window, cx)) else {
                return;
            };
            let desktop = look.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.hidden || desktop.screens == left.screens {
                    return;
                }
                this._frame_save = None;
                if let Some(target) = left.kept.frame(&desktop)
                    && let Some(screen) = desktop.screen_of(target)
                {
                    let points = |frame: Bounds<Pixels>| frame.map(|side| side / screen.unit);
                    let over = points(desktop.main.unwrap_or(target));
                    frame::PAGE_WINDOW.keep_fit(over, points(target), left.kept);
                }
                this.hold_window_fit(left.kept, window, cx);
            });
        }));
    }

    /// The button's frame the window has now, for `left_window_fit` once it no longer does.
    pub(super) fn window_fit_now(&self) -> Option<LeftFit> {
        let placed = self.window_fit.placed.as_ref()?;
        (!placed.screens.is_empty()).then(|| LeftFit {
            kept: placed.kept,
            screens: placed.screens.clone(),
        })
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
        let settling = self
            .window_fit
            .placed
            .as_ref()
            .is_some_and(|placed| self.window_fit.is_settling(placed));
        let given = match self.window_fit.placed.as_mut() {
            Some(placed) if settling => {
                placed.frame = now;
                placed.from_main = from_main;
                fills_screen = placed.kept.fit == Fit::FillsScreen;
                true
            }
            Some(placed) if same(placed.frame, now) || same(placed.target, now) => {
                fills_screen = placed.kept.fit == Fit::FillsScreen;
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

    /// The main window's frame, unless it is closed, minimised or parked off every screen.
    fn main_on_screen(&self) -> Option<Bounds<Pixels>> {
        self.main.filter(|main| {
            !self.main_put_away
                && self.screens.iter().any(|screen| {
                    let on_screen = main.intersect(&screen.usable).size;
                    on_screen.width >= px(frame::GRAB_WIDTH * screen.unit)
                        && on_screen.height >= px(super::PAGE_BAND_HEIGHT * screen.unit)
                })
        })
    }

    /// Centered over the main window, or on the page's own screen when the main window is closed,
    /// minimised or parked off every screen. Never smaller than the page window can be made, never
    /// off the screen.
    fn centered(&self) -> Option<Bounds<Pixels>> {
        let main = self.main_on_screen();
        let screen = self.screen_of(main.unwrap_or(self.page))?;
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

/// Whether two usable areas are one screen's, whose bars and panels may have changed between them.
fn same_screen(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let area = |frame: Bounds<Pixels>| shown(frame, frame);
    shown(a, b) >= 0.8 * area(a).max(area(b))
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
