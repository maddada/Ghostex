//! The picture a web page shows while something GPUI draws covers it (`page_cover.rs`): the
//! latest screenshot of the page, kept fresh while the page is on screen so the swap never waits
//! for one, and drawn by GPUI in the page's place until the cover goes.
//!
//! CDXC:CefRuntime 2026-11-29 WHY:
//! Pictures are taken ahead of time, because an overlay opening must not wait for a capture: a few hundred milliseconds after the page first shows, every few seconds while it stays on screen and uncovered, and at most once a second while the pointer moves over the window outside the page (it usually leaves the page to open a menu). Each is the page's own view at its own scale (DevTools `Page.captureScreenshot`), decoded off the main thread. The page goes off screen only after the frame with the picture and the cover is on screen, and the picture stays under the page for a moment after it comes back, so neither edge shows an empty area. Live content (video, animation) stands still under a cover; the user chose this knowing (Q229). A picture is drawn only when its size and scale still match the page's (within a pixel); otherwise the page's own background shows under the cover, never a squeezed picture. Hiding a view drops the keyboard on every system, so a page that had it when a cover came gets it back when the cover goes, unless GPUI focused something else meanwhile.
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
    uncovered_at: Option<Instant>,
    /// The page had the keyboard when a cover came: what GPUI had focused then, so the page gets
    /// the keyboard back when the cover goes unless something else took it meanwhile.
    focus_restore: Option<Option<FocusHandle>>,
    refresh: Option<Task<()>>,
}

pub(crate) type SharedPagePicture = Rc<RefCell<PagePicture>>;

impl PagePicture {
    /// The page went off screen: its picture would be out of date when it comes back, and a page
    /// in a background tab should not hold one.
    pub(super) fn forget(&mut self) {
        if let Some(image) = self.image.take()
            && std::mem::take(&mut self.on_atlas)
        {
            self.retired.push(image);
        }
        self.taken_at = None;
        self.focus_restore = None;
    }

    fn due(&self, every: Duration) -> bool {
        self.in_flight
            .is_none_or(|asked| asked.elapsed() >= CAPTURE_GIVE_UP)
            && !self.covered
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
                        surface.take_picture_if_due(REFRESH_EVERY / 2, cx)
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

    /// Pictures the page when it is on screen, uncovered and its last picture is `every` old.
    pub(super) fn take_picture_if_due(&mut self, every: Duration, cx: &mut Context<Self>) {
        if !self.visible || !self.browser.is_shown() || !self.picture.borrow().due(every) {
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
/// user clicked): GPUI focus is then neither what it was when the cover came, nor gone (the
/// cover's own focus closed with it), nor the page's.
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
            focused.is_none() || focused == focused_at_cover || focused.as_ref() == Some(&page);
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
    if covered != state.covered {
        state.covered = covered;
        if covered {
            state.uncovered_at = None;
            // Hiding a view drops the keyboard on every system (AppKit moves the first responder,
            // X11 reverts the focus of an unmapped window, Win32 of a hidden one).
            state.focus_restore = browser.owns_native_focus().then(|| window.focused(cx));
            // Off screen once this frame (the picture and the cover) is on screen.
            let browser = browser.clone();
            let picture = picture.clone();
            window.on_next_frame(move |_, _| {
                if picture.borrow().covered {
                    browser.set_covered(true);
                }
            });
        } else {
            browser.set_covered(false);
            state.uncovered_at = Some(Instant::now());
            if let Some(focused_at_cover) = state.focus_restore.take() {
                give_focus_back(surface, browser, focused_at_cover, window);
            }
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
    // A picture taken at another size or scale (before a resize, on another screen) would show
    // the page squeezed or shifted: under a cover the page's own background shows instead, and
    // an uncovered page is pictured again.
    let scale = window.scale_factor();
    let fitting = state.image.clone().filter(|image| {
        let natural = image.size(0);
        (natural.width.0 as f32 / scale - bounds.size.width.as_f32()).abs() <= 1.0
            && (natural.height.0 as f32 / scale - bounds.size.height.as_f32()).abs() <= 1.0
    });
    let picture_out_of_date = state.image.is_some() && fitting.is_none() && !state.covered;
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
