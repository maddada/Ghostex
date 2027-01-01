//! Where the page window opens: where the reader last left it and at the size they last gave it,
//! held against the main window (it moves with the main window as its child window), else centred
//! on the main window at the chat's preview size. Either way it is kept reachable on a display that
//! exists now (`reachable`). The Settings window opens by the same rules, at its own size
//! (`SETTINGS_WINDOW`).
//!
//! CDXC:SessionChat 2026-11-04 DECISION:
//! User: "also want to be able to resize and move them please". The page window stays a real window of its own, a child window of the main window: the page is a native browser view that nothing drawn inside the main window could sit above, and a window of its own is what can be dragged and resized by the system. Its header moves it (`window_drag_region`; a double click on it: `window_fit.rs`), its edges and corners resize it (`ghostex_capture::platform::make_resizable`, as the Capture editor's window is, since GPUI gives a window without a title bar no resize edges on macOS), and the next page opens where the last one was left. The frame is kept as an offset from the main window's corner and a size, in `gpui-visual-page-window.json`, so it survives restarts and follows the main window to another place or screen.
//!
//! CDXC:SessionChat 2026-11-11 WHY:
//! GitHub issue #560: a page window dragged from a MacBook's screen to an external display "snaps back to the built-in display, and it lands almost entirely above the top edge of the screen. Only about 50px of its bottom edge is visible", so it could only be closed by clicking away. With "Displays have separate Spaces" on (the macOS default) a child window cannot be shown on a display other than its parent's: macOS keeps it in the main window's Space at the frame it was dropped at, which on that screen is mostly off its top. The kept offset was also measured wrongly across displays, because GPUI's macOS bounds count from each window's own display. Frames are now measured in the space all displays share, and a frame is used only while its top band (the drag area and the round Close, Open in browser and Refresh buttons) lies whole on a display the window can be shown on (with separate Spaces, only the main window's) at a size that display holds; otherwise the window goes centred on the main window, at its size clamped to the main window's display. The same rule puts the window back once a drag ends somewhere it cannot stay, and keeps a remembered size larger than the display it opens on from running off it.
//!
//! CDXC:SessionChat 2026-12-01 WHY:
//! Discord report (macOS): "When Ghostex gives me a page to look at I sometimes need to move that one window (the page) over to another screen so I can keep reading it while working in my app on the main screen. But when I drag the page's window over to that screen, it drags fine, when I release my mouse it snaps right back to being above Ghostex's main window on my main monitor." The #560 rule above put every page window dropped on another display back over the main window. A page window dropped on another display now stays there as a window of its own (GpuiGhostexCapture.m `GhostexGpuiDetachChildWindowWhileDragged`), so it is reachable on any display; with separate Spaces only on the display that holds most of it, which is where macOS shows it. The next page opens there too, as its own window (`opens_off_main_display`), since the kept frame is still the offset from the main window. Only a page window that is still a child window (its parent is in full screen, where the drag keeps it on) is held to the main window's display as before.

use gpui::{App, Bounds, Pixels, Size, point, px, size};
use std::sync::Mutex;

use super::window_fit::KeptFit;

/// The smallest the page window can be made.
pub(crate) const MIN_SIZE: Size<Pixels> = Size {
    width: px(420.0),
    height: px(300.0),
};

/// A movable window's frame as last left: its top-left corner from the main window's, and its size.
#[derive(Clone, Debug, PartialEq)]
struct Kept {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    /// The screen these are in the points of (`screen_points`).
    screen: Option<String>,
    /// The size button gave the window this frame, and the next one is worked out anew.
    fit: Option<KeptFit>,
}

/// Where a movable window was last left, kept on disk for the next one: the page window's frame,
/// and the Settings window's place (CDXC:Settings 2026-12-05 in app/window/settings_modal/shell.rs).
pub(crate) struct FrameMemory {
    file: &'static str,
    /// Whether the size is kept too; Settings opens at its own size, only where it was left.
    keeps_size: bool,
    /// `None` until read from disk; then the kept frame, if any.
    slot: Mutex<Option<Option<Kept>>>,
}

/// The floating page window's frame.
pub(crate) static PAGE_WINDOW: FrameMemory = FrameMemory::new("gpui-visual-page-window.json", true);
/// The Settings window's place.
pub(crate) static SETTINGS_WINDOW: FrameMemory =
    FrameMemory::new("gpui-settings-window.json", false);
/// The Docs window's place (window/docs_window/), kept like Settings'.
pub(crate) static DOCS_WINDOW: FrameMemory = FrameMemory::new("gpui-docs-window.json", false);

impl Kept {
    /// In the zoomed app's points; a frame is kept in the display's, so it stays put when the zoom
    /// changes.
    fn zoomed(self) -> Self {
        let now = crate::app::window::screen_points::kept_on(self.screen.as_deref()).kept();
        let ours = |length: f32| crate::app::app_zoom::from_system_points((length * now).into());
        Self {
            x: ours(self.x),
            y: ours(self.y),
            width: ours(self.width),
            height: ours(self.height),
            ..self
        }
    }
}

impl FrameMemory {
    const fn new(file: &'static str, keeps_size: bool) -> Self {
        Self {
            file,
            keeps_size,
            slot: Mutex::new(None),
        }
    }

    fn path(&self) -> std::path::PathBuf {
        crate::app::helpers::ghostex_state_root().join(self.file)
    }

    fn read(&self) -> Option<Kept> {
        let text = std::fs::read_to_string(self.path()).ok()?;
        let value: serde_json::Value = serde_json::from_str(&text).ok()?;
        let number = |key: &str| {
            value
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .filter(|value| value.is_finite())
                .map(|value| value as f32)
        };
        Some(Kept {
            x: number("x")?,
            y: number("y")?,
            width: number("width")?,
            height: number("height")?,
            screen: value
                .get("screen")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            fit: value.get("fit").and_then(KeptFit::read),
        })
    }

    fn kept(&self) -> Option<Kept> {
        let mut slot = self.slot.lock().ok()?;
        slot.get_or_insert_with(|| self.read()).clone()
    }

    /// What the size button made of the last window, unless it was moved or resized by hand since.
    pub(super) fn fit(&self) -> Option<KeptFit> {
        self.kept()?.fit
    }

    /// Where the next window opens over a main window at `main` (in the shared space): where the
    /// last one was left, else centred at `default_size`, kept reachable on `screens`.
    pub(crate) fn opening_frame(
        &self,
        main: Bounds<Pixels>,
        default_size: Size<Pixels>,
        screens: &Screens,
    ) -> Bounds<Pixels> {
        let kept = self.kept().map(|kept| match self.keeps_size {
            true => kept.zoomed(),
            false => {
                // As large as it is anywhere, in the points of the screen it opens on.
                let screen = kept.screen.as_deref();
                let own = crate::app::window::screen_points::kept_on(screen).kept();
                Kept {
                    width: f32::from(default_size.width) * own,
                    height: f32::from(default_size.height) * own,
                    ..kept.zoomed()
                }
            }
        });
        place(main, default_size, kept, screens)
    }

    /// Keeps `frame`, the window's frame now, against the main window's `main`. Returns whether it
    /// changed, for the caller to save it.
    pub(crate) fn keep(&self, main: Bounds<Pixels>, frame: Bounds<Pixels>) -> bool {
        self.keep_with(main, frame, None)
    }

    /// Keeps the frame the size button gave the window, in the place of one it had by hand.
    pub(super) fn keep_fit(&self, main: Bounds<Pixels>, frame: Bounds<Pixels>, fit: KeptFit) {
        if self.keep_with(main, frame, Some(fit)) {
            self.save();
        }
    }

    fn keep_with(&self, main: Bounds<Pixels>, frame: Bounds<Pixels>, fit: Option<KeptFit>) -> bool {
        let on = crate::app::window::screen_points::stands_on(frame);
        let on_screen = |length: Pixels| {
            (crate::app::app_zoom::system_points(length.into()) as f32 * on.to_keep()).round()
        };
        let next = Kept {
            x: on_screen(frame.origin.x - main.origin.x),
            y: on_screen(frame.origin.y - main.origin.y),
            width: on_screen(frame.size.width),
            height: on_screen(frame.size.height),
            screen: on.name,
            fit,
        };
        let Ok(mut slot) = self.slot.lock() else {
            return false;
        };
        let next = Some(Some(next));
        if *slot == next {
            return false;
        }
        *slot = next;
        true
    }

    /// Writes the kept frame to disk.
    pub(crate) fn save(&self) {
        let Some(kept) = self
            .slot
            .lock()
            .ok()
            .and_then(|slot| slot.clone().flatten())
        else {
            return;
        };
        let mut value = serde_json::json!({
            "x": kept.x,
            "y": kept.y,
            "width": kept.width,
            "height": kept.height,
        });
        if let Some(screen) = kept.screen {
            value["screen"] = screen.into();
        }
        if let Some(fit) = kept.fit {
            value["fit"] = fit.written();
        }
        let _ = std::fs::write(self.path(), value.to_string());
    }
}

/// The displays the page window can be shown on, by their visible frames (no menu bar or Dock) in
/// the space all displays share.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Screens {
    /// The main window's display, where a window that cannot stay where it is goes.
    home: Bounds<Pixels>,
    /// Every display.
    all: Vec<Bounds<Pixels>>,
    /// Each display has its own Spaces, where a window is shown only on the display that holds most
    /// of it, and a child window only on its parent's (`home`).
    separate_spaces: bool,
    /// The window is a child window of the main window and stays one (CDXC:SessionChat 2026-12-01
    /// above): with separate Spaces it is shown only on `home`.
    held_by_main: bool,
}

impl Screens {
    /// The displays now, for a main window at `main` (in the shared space), for a page window that
    /// `held_by_main` stays the main window's child window (`has_parent`) or that can be a window
    /// of its own on another display (one about to open).
    pub(crate) fn now(main: Bounds<Pixels>, held_by_main: bool, cx: &App) -> Self {
        let frames = cx
            .displays()
            .into_iter()
            .map(|display| crate::app::window::popup_frame::global_display_frames(&*display).1)
            .collect();
        #[cfg(target_os = "linux")]
        let frames = crate::app::window::screen_points::monitors()
            .into_iter()
            .map(|(_, monitor)| monitor)
            .reduce(|all, monitor| all.union(&monitor))
            .map_or(frames, |whole| vec![whole]);
        Self {
            separate_spaces: crate::app::ghostex_capture::platform::screens_have_separate_spaces(),
            held_by_main,
            ..Self::of(main, frames)
        }
    }

    /// These displays, for a main window at `main`.
    pub(super) fn of(main: Bounds<Pixels>, frames: Vec<Bounds<Pixels>>) -> Self {
        let home = frames
            .iter()
            .find(|frame| frame.contains(&main.center()))
            .copied()
            .or_else(|| most_of(main, &frames))
            .unwrap_or(main);
        Self {
            home,
            all: frames,
            separate_spaces: false,
            held_by_main: false,
        }
    }

    /// The displays a window at `frame` can be shown on.
    fn shown_on(&self, frame: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
        if !self.separate_spaces {
            return self.all.clone();
        }
        if self.held_by_main {
            return vec![self.home];
        }
        most_of(frame, &self.all).into_iter().collect()
    }
}

/// The display in `frames` that holds the largest part of `frame`, as macOS picks a window's screen.
fn most_of(frame: Bounds<Pixels>, frames: &[Bounds<Pixels>]) -> Option<Bounds<Pixels>> {
    let area = |display: &Bounds<Pixels>| {
        let shown = display.intersect(&frame).size;
        f32::from(shown.width).max(0.0) * f32::from(shown.height).max(0.0)
    };
    frames
        .iter()
        .filter(|display| area(display) > 0.0)
        .max_by(|a, b| area(a).total_cmp(&area(b)))
        .copied()
}

/// Whether a page window opening at `frame` (from `opening_frame`) opens on a display other than
/// the main window's, where it is placed against that display and, with separate Spaces, is a
/// window of its own rather than the main window's child window.
pub(crate) fn opens_off_main_display(frame: Bounds<Pixels>, screens: &Screens) -> bool {
    most_of(frame, &screens.all).is_some_and(|display| display != screens.home)
}

/// Shows the page window as the main window's: its child window, or a window of its own on a
/// display a child window cannot be shown on (CDXC:SessionChat 2026-12-01 above).
pub(crate) fn attach_to_main_window(
    window: &mut gpui::Window,
    main_window_native_view: *mut std::ffi::c_void,
) {
    #[cfg(all(target_os = "macos", not(ghostex_web)))]
    if let Ok(native) = crate::app::helpers::cef_parent_native_view(window) {
        crate::app::window::popup_frame::note_dialog_window(window);
        crate::app::ghostex_capture::platform::attach_page_window_to_main_window(
            native as usize,
            main_window_native_view,
        );
        return;
    }
    crate::app::window::attach_gpui_app_modal_window_to_main_window(
        window,
        main_window_native_view,
    );
}

/// `window`'s frame in the space all displays share. GPUI's macOS bounds count from the window's
/// own display, so they are read from AppKit there; elsewhere GPUI's bounds are already shared.
pub(crate) fn shared_frame(window: &gpui::Window) -> Bounds<Pixels> {
    crate::app::helpers::cef_parent_native_view(window)
        .ok()
        .and_then(|native| crate::app::ghostex_capture::platform::window_frame(native as usize))
        .unwrap_or_else(|| window.bounds())
}

/// Where a page window now at `frame` has to go to be reachable, when it cannot stay there (a drag
/// that ended on another display or off the top of the screen).
pub(crate) fn settle(
    main: Bounds<Pixels>,
    frame: Bounds<Pixels>,
    screens: &Screens,
) -> Option<Bounds<Pixels>> {
    let reachable = reachable(main, frame, screens);
    (reachable != frame).then_some(reachable)
}

fn place(
    main: Bounds<Pixels>,
    default_size: Size<Pixels>,
    kept: Option<Kept>,
    screens: &Screens,
) -> Bounds<Pixels> {
    let Some(kept) = kept else {
        return centred(main, default_size, screens.home);
    };
    let frame = Bounds::new(
        point(main.origin.x + px(kept.x), main.origin.y + px(kept.y)),
        size(px(kept.width), px(kept.height)),
    );
    reachable(main, frame, screens)
}

/// How much of the top band's width has to be on a display for the reader to grab it there.
pub(super) const GRAB_WIDTH: f32 = 160.0;

/// `frame`, at least `MIN_SIZE`, when enough of its top band to grab lies on a display it can be
/// shown on (`grabbable_on`), made to fit that display when it is larger; else centred on the main
/// window on its display.
///
/// CDXC:SessionChat 2026-11-19 WHY:
/// User: "i have a stuck inline html on windows ghostex pls fix". On Windows the page window ended up a 133×23 strip (Windows' minimised-window size, not minimised) showing only its header's ⋯, – and × over the chat. A drag that ended there was "put back" at that size, and the size was kept for the next page. A frame smaller than `MIN_SIZE` is now grown back to it wherever it comes from, so such a strip turns back into a usable page window once it stops moving.
///
/// CDXC:SessionChat 2026-12-05 DECISION:
/// User (Windows): "i opened a live page. i dragged it away from my ghostex main window. scrolling in ghostex main window (not sure if related) and the live page pop up went back centered on the main window of ghostex. I don't like this. i want live page pop ups to stay where i put them PLEASE. also if i open another live page should open in the position i put that last live page on. if it's off screen then bring it back to be on top of ghostex main window thats fine but we need to keep the last position if it's available basically". A page window stays where it was dropped, and the next one opens there, as long as the reader can still grab its header on a display; only a frame with no such piece left on any display goes back over the main window. Until now the whole width of the header had to lie on one display (the 2026-11-11 rule above), so a page pushed partly past a screen edge, which is the only way to put it beside a main window that fills most of the screen, went back to the middle of the main window half a second after the drop, and that middle became the spot the next page opened at.
fn reachable(main: Bounds<Pixels>, frame: Bounds<Pixels>, screens: &Screens) -> Bounds<Pixels> {
    let frame = Bounds::new(frame.origin, frame.size.max(&MIN_SIZE));
    let band = Bounds::new(
        frame.origin,
        size(frame.size.width, px(super::PAGE_BAND_HEIGHT)),
    );
    match screens
        .shown_on(frame)
        .into_iter()
        .find(|display| grabbable_on(*display, band))
    {
        Some(display) => fit(frame, display),
        None => centred(main, frame.size, screens.home),
    }
}

/// Whether the top `band` can be grabbed on `display`: its whole height lies on it, with half a
/// point to spare, and at least `GRAB_WIDTH` of its width (all of it when it is narrower), so a
/// header that runs past a side of the display still counts while enough of it is left to drag.
///
/// CDXC:SessionChat 2026-11-26 WHY:
/// On Windows at 175% every page window jumped back to the middle of the main window half a second after it was moved or resized, and a page never reopened where it was left. Frames there are not whole points (1024 device pixels is 585.142857 points), and `Bounds::intersect` rebuilds the size as `(origin + size) - origin`, which in f32 came back 1023.99994 wide, so a band lying on the display never equalled its intersection with it and every frame counted as unreachable. The test compares edges instead, with a margin far below anything a reader could see.
fn grabbable_on(display: Bounds<Pixels>, band: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    let shown_width = band.right().min(display.right()) - band.left().max(display.left());
    band.top() >= display.top() - slack
        && band.bottom() <= display.bottom() + slack
        && shown_width + slack >= band.size.width.min(px(GRAB_WIDTH))
}

/// `size` (clamped to `display`) centred on the main window, moved onto `display` where it would
/// run off it.
pub(super) fn centred(
    main: Bounds<Pixels>,
    size: Size<Pixels>,
    display: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let size = size.min(&display.size);
    inside(Bounds::centered_at(main.center(), size), display)
}

/// `frame` as it is when `display` holds its size, else shrunk to `display` and moved onto it.
fn fit(frame: Bounds<Pixels>, display: Bounds<Pixels>) -> Bounds<Pixels> {
    if frame.size.width <= display.size.width && frame.size.height <= display.size.height {
        return frame;
    }
    inside(
        Bounds::new(frame.origin, frame.size.min(&display.size)),
        display,
    )
}

/// `frame` moved the least that puts it whole on `display`; it is no larger than `display`.
fn inside(frame: Bounds<Pixels>, display: Bounds<Pixels>) -> Bounds<Pixels> {
    let x = frame
        .origin
        .x
        .min(display.origin.x + display.size.width - frame.size.width)
        .max(display.origin.x);
    let y = frame
        .origin
        .y
        .min(display.origin.y + display.size.height - frame.size.height)
        .max(display.origin.y);
    Bounds::new(point(x, y), frame.size)
}

/// Keeps where `window` was moved (and the size it was given) in `memory`, and returns the task
/// that saves it once the window has been still for a moment; `None` when nothing changed. A drag
/// that ended where the window cannot stay reachable (another display it cannot be shown on, off
/// the top of the screen) puts it back first (`settle`, GitHub issue #560). `shown` says whether
/// the window is still shown: a hidden one is neither kept nor moved back (CDXC:SessionChat
/// 2026-11-19 on `keep_frame` in window/visual_page_modal.rs).
pub(crate) fn keep_moved_frame<T: 'static>(
    memory: &'static FrameMemory,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<T>,
    shown: fn(&T) -> bool,
) -> Option<gpui::Task<()>> {
    // A minimised window (Windows) reports where Windows parks it, far off every display;
    // keeping that or "putting it back" would move the window it is restored to.
    if minimized(window) {
        return None;
    }
    // Snapped to a side it has the size Windows gives it there, which is not the one the next
    // window opens at.
    let native = crate::app::helpers::cef_parent_native_view(window).ok();
    if native.is_some_and(|native| {
        crate::app::ghostex_capture::platform::window_snapped(native as usize)
    }) {
        return None;
    }
    let frame = shared_frame(window);
    let main = main_window_frame(cx)?;
    if parked_off_screen(main, &Screens::now(main, false, cx)) {
        return None;
    }
    if !memory.keep(main, frame) {
        return None;
    }
    Some(cx.spawn_in(window, async move |this, cx| {
        // Still while the button is held is a pause in the drag, not its end.
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(500))
                .await;
            if !crate::app::ghostex_capture::platform::primary_mouse_button_down() {
                break;
            }
        }
        let back = this
            .update_in(cx, |this, window, cx| {
                if !shown(this) || minimized(window) {
                    return None;
                }
                let main = main_window_frame(cx)?;
                if parked_off_screen(main, &Screens::now(main, false, cx)) {
                    return None;
                }
                let native = crate::app::helpers::cef_parent_native_view(window).ok()?;
                // Left on another display, it is a window of its own there and stays
                // (CDXC:SessionChat 2026-12-01 above).
                let held_by_main =
                    crate::app::ghostex_capture::platform::has_parent(native as usize);
                let to = settle(
                    main,
                    shared_frame(window),
                    &Screens::now(main, held_by_main, cx),
                )?;
                Some((native as usize, to, window.scale_factor()))
            })
            .ok()
            .flatten();
        // Moved outside any update: AppKit reports the new frame to GPUI synchronously, and
        // GPUI drops that report while the app is borrowed. The move is seen and kept as any
        // other move is.
        if let Some((native, to, scale)) = back {
            crate::app::ghostex_capture::platform::set_window_frame(native, to, scale);
        }
        memory.save();
    }))
}

/// Whether the main window is parked off every display: no display shows a piece of it as wide
/// as `GRAB_WIDTH` and as tall as the top band.
///
/// CDXC:SessionChat 2026-12-09 WHY:
/// GitHub issue #1517: tiling window managers on macOS (AeroSpace, Pilot) hide the windows of another workspace by moving them to a screen corner with a pixel left on screen, the main window and the page window alike. The parked page window counted as unreachable, so half a second later `settle` put it "back" centred on the main window, which (off screen itself) clamped it into the screen's corner; the manager parked it again, and the page flashed on the other workspace about twice a second. While the main window is parked, a move of the page window is neither kept nor put back.
fn parked_off_screen(main: Bounds<Pixels>, screens: &Screens) -> bool {
    !screens.all.iter().any(|display| {
        let width = main.right().min(display.right()) - main.left().max(display.left());
        let height = main.bottom().min(display.bottom()) - main.top().max(display.top());
        width >= px(GRAB_WIDTH) && height >= px(super::PAGE_BAND_HEIGHT)
    })
}

/// Whether the window is minimised (only Windows minimises a floating window on its own).
pub(crate) fn minimized(window: &gpui::Window) -> bool {
    crate::app::helpers::cef_parent_native_view(window).is_ok_and(|native| {
        crate::app::ghostex_capture::platform::window_minimized(native as usize)
    })
}

/// The main window's frame in the space all displays share (`shared_frame`).
pub(crate) fn main_window_frame(cx: &mut App) -> Option<Bounds<Pixels>> {
    crate::app::helpers::main_window_handle(cx)?
        .update(cx, |_, window, _| shared_frame(window))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn main_window() -> Bounds<Pixels> {
        Bounds::new(point(px(100.0), px(50.0)), size(px(1400.0), px(900.0)))
    }

    /// A 1600x1000 display holding the main window, and one beside it.
    fn screens() -> Screens {
        let home = Bounds::new(point(px(0.0), px(0.0)), size(px(1600.0), px(1000.0)));
        let beside = Bounds::new(point(px(1600.0), px(0.0)), size(px(1600.0), px(1000.0)));
        Screens {
            home,
            all: vec![home, beside],
            separate_spaces: false,
            held_by_main: false,
        }
    }

    #[test]
    fn a_first_page_window_opens_centred_on_the_main_window() {
        let frame = place(main_window(), size(px(800.0), px(600.0)), None, &screens());
        assert_eq!(frame.center(), main_window().center());
        assert_eq!(frame.size, size(px(800.0), px(600.0)));
    }

    #[test]
    fn the_next_page_window_opens_where_the_last_was_left_against_the_main_window() {
        let kept = Kept {
            x: 40.0,
            y: 30.0,
            width: 700.0,
            height: 500.0,
            screen: None,
            fit: None,
        };
        let frame = place(
            main_window(),
            size(px(800.0), px(600.0)),
            Some(kept.clone()),
            &screens(),
        );
        assert_eq!(frame.origin, point(px(140.0), px(80.0)));
        assert_eq!(frame.size, size(px(700.0), px(500.0)));
        // The main window moved: the page window keeps its place on it.
        let moved = Bounds::new(point(px(600.0), px(300.0)), main_window().size);
        let frame = place(moved, size(px(800.0), px(600.0)), Some(kept), &screens());
        assert_eq!(frame.origin, point(px(640.0), px(330.0)));
    }

    #[test]
    fn a_page_window_left_off_the_main_window_opens_centred_at_its_size() {
        let kept = Kept {
            x: 4000.0,
            y: 0.0,
            width: 700.0,
            height: 500.0,
            screen: None,
            fit: None,
        };
        let frame = place(
            main_window(),
            size(px(800.0), px(600.0)),
            Some(kept),
            &screens(),
        );
        assert_eq!(frame.center(), main_window().center());
        assert_eq!(frame.size, size(px(700.0), px(500.0)));
    }

    #[test]
    fn a_kept_frame_is_never_smaller_than_the_window_can_be_made() {
        let kept = Kept {
            x: 10.0,
            y: 10.0,
            width: 50.0,
            height: 40.0,
            screen: None,
            fit: None,
        };
        let frame = place(
            main_window(),
            size(px(800.0), px(600.0)),
            Some(kept),
            &screens(),
        );
        assert_eq!(frame.size, MIN_SIZE);
    }
}
