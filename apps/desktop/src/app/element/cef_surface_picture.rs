//! The picture a web page shows while something GPUI draws covers it (`page_cover.rs`): the
//! latest screenshot of the page, kept fresh while the page is on screen so the swap never waits
//! for one, and drawn by GPUI in the page's place until the cover goes.
//!
//! CDXC:CefRuntime 2026-11-29 WHY:
//! Pictures are taken ahead of time, because an overlay opening must not wait for a capture: a few hundred milliseconds after the page first shows, every few seconds while it stays on screen and uncovered, and at most once a second while the pointer moves over the window outside the page (it usually leaves the page to open a menu). Each is the page's own view at its own scale (DevTools `Page.captureScreenshot`), decoded off the main thread. The page goes off screen only after the frame with the picture and the cover is on screen, and the picture stays under the page for a moment after it comes back, so neither edge shows an empty area. Live content (video, animation) stands still under a cover; the user chose this knowing (Q229). A picture is drawn only when its size and scale still match the page's (within a pixel), never squeezed. When a cover comes and there is no such picture (none yet, or one from before a resize), the page stays up a moment longer while one is taken, and goes when it lands or after `PICTURE_WAIT`; past that the page's own background shows under the cover. A page hidden for a moment (a reconcile pass, a view switch and back) keeps its picture; one hidden for `FORGET_AFTER` drops it. Hiding a view drops the keyboard on every system, so a page that had it just before a cover came gets it back when the cover goes, unless GPUI focused something outside the page meanwhile. "Just before" is the page's last check while uncovered: a dialog moves GPUI focus to its own field as it opens, before its first frame, and on macOS that already takes the first responder from the page.
use super::CefSurface;
use crate::app::element::page_cover;
use crate::cef::CefBrowser;
use gpui::{App, AppContext as _, Bounds, Context, FocusHandle, Pixels, RenderImage, Task, Window};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often a page on screen is pictured while nothing covers it.
const REFRESH_EVERY: Duration = Duration::from_millis(2500);
/// The first picture after the page's view first paints, once it has had a moment to draw.
const FIRST_PICTURE_AFTER: Duration = Duration::from_millis(600);
/// At most this often while the pointer moves over the window outside the page.
const POINTER_REFRESH_EVERY: Duration = Duration::from_secs(1);
/// How long the picture stays under the page after it comes back, while its view maps again.
const UNCOVER_HOLD: Duration = Duration::from_millis(150);
/// A capture not answered by then is given up on (a page that stopped drawing).
const CAPTURE_GIVE_UP: Duration = Duration::from_secs(5);
/// How long a page under a new cover waits for a fitting picture before it goes anyway.
const PICTURE_WAIT: Duration = Duration::from_millis(400);
/// A page off screen this long drops its picture.
const FORGET_AFTER: Duration = Duration::from_secs(10);
/// How often an uncovered page checks whether it has the keyboard (on X11 that asks the server).
const KEYBOARD_CHECK_EVERY: Duration = Duration::from_millis(200);

#[derive(Default)]
pub(crate) struct PagePicture {
    image: Option<Arc<RenderImage>>,
    /// The picture was painted, so the window's atlas holds a copy to give back.
    on_atlas: bool,
    /// Replaced pictures, given back to the window's atlas on the next paint.
    retired: Vec<Arc<RenderImage>>,
    taken_at: Option<Instant>,
    /// When the capture on its way was asked for.
    in_flight: Option<Instant>,
    /// A cover overlapped the page on its last paint.
    covered: bool,
    /// The page is to go off screen once this frame is drawn (asked once per cover).
    hide_asked: bool,
    /// When the current cover came, while the page still waits for a fitting picture.
    cover_since: Option<Instant>,
    uncovered_at: Option<Instant>,
    /// Whether the page had the keyboard at its last check while uncovered, and when that was.
    keyboard: Option<(bool, Instant)>,
    /// The page had the keyboard when a cover came: what GPUI had focused then, so the page gets
    /// the keyboard back when the cover goes unless something else took it meanwhile.
    focus_restore: Option<Option<FocusHandle>>,
    refresh: Option<Task<()>>,
}

pub(crate) type SharedPagePicture = Rc<RefCell<PagePicture>>;

impl PagePicture {
    /// The page went off screen: no keyboard to give back later, and no recent check.
    pub(super) fn page_hidden(&mut self) {
        self.focus_restore = None;
        self.keyboard = None;
    }

    /// The page has been off screen a while: a page in a background tab holds no picture.
    fn forget(&mut self) {
        if let Some(image) = self.image.take()
            && std::mem::take(&mut self.on_atlas)
        {
            self.retired.push(image);
        }
        self.taken_at = None;
    }

    /// A capture may start: none on its way, and the last one `every` old.
    fn due(&self, every: Duration) -> bool {
        self.in_flight
            .is_none_or(|asked| asked.elapsed() >= CAPTURE_GIVE_UP)
            && self.taken_at.is_none_or(|taken| taken.elapsed() >= every)
    }
}

impl CefSurface {
    /// Starts the loop that keeps this page's picture fresh, once.
    pub(super) fn ensure_picture_refresh(&mut self, cx: &mut Context<Self>) {
        if self.picture.borrow().refresh.is_some() {
            return;
        }
        let task = cx.spawn(async move |surface, cx| {
            cx.background_executor().timer(FIRST_PICTURE_AFTER).await;
            loop {
                let alive = surface
                    .update(cx, |surface, cx| {
                        if surface
                            .hidden_for()
                            .is_some_and(|hidden| hidden >= FORGET_AFTER)
                        {
                            surface.picture.borrow_mut().forget();
                        } else if !surface.picture.borrow().covered {
                            surface.take_picture_if_due(REFRESH_EVERY / 2, cx);
                        }
                    })
                    .is_ok();
                if !alive {
                    return;
                }
                cx.background_executor().timer(REFRESH_EVERY).await;
            }
        });
        self.picture.borrow_mut().refresh = Some(task);
    }

    /// Pictures the page when its view is on screen (a cover may already be drawn under it, while
    /// it waits for a fitting picture) and its last picture is `every` old.
    pub(super) fn take_picture_if_due(&mut self, every: Duration, cx: &mut Context<Self>) {
        if !self.visible
            || !self.browser.is_shown()
            || self.browser.is_covered()
            || !self.picture.borrow().due(every)
        {
            return;
        }
        let Some(mut shot) = self.browser.capture_viewport() else {
            return;
        };
        self.picture.borrow_mut().in_flight = Some(Instant::now());
        let picture = self.picture.clone();
        cx.spawn(async move |surface, cx| {
            let data = (&mut shot.picture).await.ok().flatten();
            let image = match data {
                Some(data) => cx.background_spawn(async move { decode(&data) }).await,
                None => None,
            };
            {
                let mut picture = picture.borrow_mut();
                picture.in_flight = None;
                picture.taken_at = Some(Instant::now());
                if let Some(image) = image
                    && let Some(old) = picture.image.replace(image)
                    && std::mem::take(&mut picture.on_atlas)
                {
                    picture.retired.push(old);
                }
            }
            surface.update(cx, |_, cx| cx.notify()).ok();
        })
        .detach();
    }
}

/// Base64 PNG to the BGRA picture GPUI's atlas takes.
fn decode(data: &str) -> Option<Arc<RenderImage>> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    let mut pixels = image::load_from_memory(&bytes).ok()?.into_rgba8();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

/// Once the frame that shows the page again is drawn, gives it the keyboard back, unless GPUI
/// focused something else while it was covered (a dialog's field the menu opened, a field the
/// user clicked). It gives it back when GPUI focus is gone (the cover's own focus closed with
/// it), is what it was when the cover came, or is the page or a view that holds it (the Files
/// view, which its rename dialog focuses as it closes).
fn give_focus_back(
    surface: &gpui::Entity<CefSurface>,
    browser: &Rc<CefBrowser>,
    focused_at_cover: Option<FocusHandle>,
    window: &Window,
) {
    let surface = surface.downgrade();
    let browser = browser.clone();
    window.on_next_frame(move |window, cx| {
        let Ok(page) = surface.read_with(cx, |surface, _| surface.focus_handle.clone()) else {
            return;
        };
        let focused = window.focused(cx);
        let unchanged =
            focused.is_none() || focused == focused_at_cover || page.within_focused(window, cx);
        if unchanged && browser.is_shown() && !browser.is_covered() {
            page.focus(window, cx);
            browser.focus();
        }
    });
}

/// The page's paint: hides it behind its picture while a cover overlaps it, brings it back after,
/// and keeps the picture fresh while the pointer moves over the window outside it.
pub(super) fn paint_page_picture(
    surface: &gpui::Entity<CefSurface>,
    browser: &Rc<CefBrowser>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let picture = surface.read(cx).picture.clone();
    if picture.borrow().refresh.is_none() {
        surface.update(cx, |surface, cx| surface.ensure_picture_refresh(cx));
    }
    let covered = page_cover::covered(bounds, window);
    let mut state = picture.borrow_mut();
    for old in state.retired.drain(..) {
        window.drop_image(old).ok();
    }
    // A picture taken at another size or scale (before a resize, on another screen) would show
    // the page squeezed or shifted, so only one that fits is drawn.
    let scale = window.scale_factor();
    let fitting = state.image.clone().filter(|image| {
        let natural = image.size(0);
        (natural.width.0 as f32 / scale - bounds.size.width.as_f32()).abs() <= 1.0
            && (natural.height.0 as f32 / scale - bounds.size.height.as_f32()).abs() <= 1.0
    });
    if !covered
        && !state.covered
        && state
            .keyboard
            .is_none_or(|(_, checked)| checked.elapsed() >= KEYBOARD_CHECK_EVERY)
    {
        state.keyboard = Some((browser.owns_native_focus(), Instant::now()));
    }
    if covered != state.covered {
        state.covered = covered;
        if covered {
            state.uncovered_at = None;
            state.hide_asked = false;
            state.cover_since = Some(Instant::now());
            // Hiding a view drops the keyboard on every system (AppKit moves the first responder,
            // X11 reverts the focus of an unmapped window, Win32 of a hidden one).
            let had_keyboard =
                browser.owns_native_focus() || state.keyboard.is_some_and(|(had, _)| had);
            state.focus_restore = had_keyboard.then(|| window.focused(cx));
            crate::support_logs::append(
                crate::support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.cef.pageCovered",
                serde_json::json!({
                    "browserId": browser.identifier(),
                    "hadKeyboard": had_keyboard,
                    "picture": state.image.as_ref().map(|image| {
                        let natural = image.size(0);
                        [natural.width.0, natural.height.0]
                    }),
                    "pictureFits": fitting.is_some(),
                    "pictureAgeMs": state.taken_at.map(|taken| taken.elapsed().as_millis() as u64),
                    "page": [bounds.size.width.as_f32(), bounds.size.height.as_f32(), scale],
                }),
            );
        } else {
            state.cover_since = None;
            browser.set_covered(false);
            state.uncovered_at = Some(Instant::now());
            if let Some(focused_at_cover) = state.focus_restore.take() {
                give_focus_back(surface, browser, focused_at_cover, window);
            }
        }
    }
    // Under a new cover the page goes once a fitting picture is drawn in its place, or once it
    // has waited long enough for one; until then it stays up and is pictured.
    let mut picture_needed = false;
    if state.covered && !state.hide_asked {
        let waited = state
            .cover_since
            .is_none_or(|since| since.elapsed() >= PICTURE_WAIT);
        if fitting.is_some() || waited {
            state.hide_asked = true;
            state.cover_since = None;
            // Off screen once this frame (the picture and the cover) is on screen.
            let browser = browser.clone();
            let picture = picture.clone();
            window.on_next_frame(move |_, _| {
                if picture.borrow().covered {
                    browser.set_covered(true);
                }
            });
        } else {
            picture_needed = true;
            window.request_animation_frame();
        }
    }
    let holding = state
        .uncovered_at
        .is_some_and(|since| since.elapsed() < UNCOVER_HOLD);
    if holding {
        window.request_animation_frame();
    } else {
        state.uncovered_at = None;
    }
    let picture_out_of_date =
        picture_needed || (state.image.is_some() && fitting.is_none() && !state.covered);
    if (state.covered || holding)
        && let Some(image) = fitting
    {
        state.on_atlas = true;
        let corners =
            crate::app::element::work_area_frame_corner_radii(bounds, window).unwrap_or_default();
        window
            .paint_image(bounds, bounds, corners, image, 0, false)
            .ok();
    }
    drop(state);
    if picture_out_of_date {
        surface.update(cx, |surface, cx| {
            surface.take_picture_if_due(Duration::ZERO, cx)
        });
    }
    let surface = surface.downgrade();
    window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
        if phase.bubble()
            && !bounds.contains(&event.position)
            && !picture.borrow().covered
            && picture.borrow().due(POINTER_REFRESH_EVERY)
        {
            surface
                .update(cx, |surface, cx| {
                    surface.take_picture_if_due(POINTER_REFRESH_EVERY, cx)
                })
                .ok();
        }
    });
}
