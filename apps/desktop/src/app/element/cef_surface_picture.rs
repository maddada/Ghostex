//! The picture a web page shows while something GPUI draws covers it (`page_cover.rs`): the
//! latest screenshot of the page, kept fresh while the page is on screen so the swap never waits
//! for one, and drawn by GPUI in the page's place until the cover goes.
//!
//! CDXC:CefRuntime 2026-11-29 WHY:
//! Pictures are taken ahead of time, because an overlay opening must not wait for a capture: a few hundred milliseconds after the page first shows, every few seconds while it stays on screen and uncovered, and at most once a second while the pointer moves over the window outside the page (it usually leaves the page to open a menu). Each is the page's own view at its own scale (DevTools `Page.captureScreenshot`), decoded off the main thread. The page goes off screen only after the frame with the picture and the cover is on screen, and the picture stays under the page for a moment after it comes back, so neither edge shows an empty area. Live content (video, animation) stands still under a cover; the user chose this knowing (Q229). A picture is drawn only when its size and scale still match the page's (within a pixel), never squeezed; without one the page's own background shows under the cover. The page goes the frame the cover comes either way: waiting for a fresh picture first kept a dialog invisible under the page for a few hundred milliseconds (Mac check of #887). A page hidden for a moment (a reconcile pass, a view switch and back) keeps its picture; one hidden for `FORGET_AFTER` drops it. Hiding a view drops the keyboard on every system, so a page that had it just before a cover came gets it back when the cover goes, unless GPUI focused something outside the page meanwhile. "Just before" is the page's last check while uncovered: a dialog moves GPUI focus to its own field as it opens, before its first frame, and on macOS that already takes the first responder from the page.
#[cfg(target_os = "macos")]
#[path = "cef_picture_idle.rs"]
mod idle;

use super::CefSurface;
use crate::app::element::page_cover;
use crate::cef::CefBrowser;
use gpui::{App, AppContext as _, Bounds, Context, FocusHandle, Pixels, RenderImage, Task, Window};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often a page on screen is pictured while actively changing and uncovered.
const REFRESH_EVERY: Duration = Duration::from_millis(2500);
/// While Ghostex has no active window, how often we re-check whether it became active again.
const INACTIVE_APP_CHECK_EVERY: Duration = Duration::from_secs(5);
/// The first picture after the page's view first paints, once it has had a moment to draw.
const FIRST_PICTURE_AFTER: Duration = Duration::from_millis(600);
/// At most this often when the pointer leaves the page or moves outside a focused page.
const POINTER_REFRESH_EVERY: Duration = Duration::from_secs(1);
/// A pause in GPUI mouse moves followed by a move near the page edge indicates the pointer just
/// crossed out of the native child view back into GPUI.
const POINTER_LEAVE_GAP: Duration = Duration::from_millis(120);
const POINTER_EDGE_MARGIN: f32 = 48.0;
/// How long the picture stays under the page after it comes back, while its view maps again.
const UNCOVER_HOLD: Duration = Duration::from_millis(150);
/// A capture not answered by then is given up on (a page that stopped drawing).
const CAPTURE_GIVE_UP: Duration = Duration::from_secs(5);
/// A page off screen this long drops its picture.
const FORGET_AFTER: Duration = Duration::from_secs(10);
/// How often an uncovered page checks whether it has the keyboard (on X11 that asks the server).
const KEYBOARD_CHECK_EVERY: Duration = Duration::from_millis(200);
/// A picture that came back another size than the page (taken while the page was resizing) is
/// retaken after this, at most `REFITS_PER_SIZE` times per page size.
const REFIT_AFTER: Duration = Duration::from_millis(250);
const REFITS_PER_SIZE: u8 = 3;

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
    /// Whether the page had the keyboard at its last check while uncovered, and when that was.
    keyboard: Option<(bool, Instant)>,
    /// The page had the keyboard when a cover came: what GPUI had focused then, so the page gets
    /// the keyboard back when the cover goes unless something else took it meanwhile.
    focus_restore: Option<Option<FocusHandle>>,
    /// The page's width, height and scale at its last paint.
    page_size: Option<PageSize>,
    /// Pictures asked for at this page size because the latest one did not fit it.
    refits: u8,
    /// Fast hash of the last decoded capture payload; an identical capture skips decode and atlas
    /// churn completely and backs off the idle refresh interval.
    last_capture_hash: Option<u64>,
    /// Consecutive captures whose payload matched `last_capture_hash`.
    unchanged_streak: u8,
    /// Tracks whether the pointer was recently seen inside the page, and whether we already took a
    /// capture after it left an unfocused page (so moving the mouse in another pane like Chat
    /// beside Browser/Code does not fire 1-second captures continuously).
    pointer_was_inside: bool,
    pointer_outside_captured: bool,
    last_mouse_move: Option<Instant>,
    refresh: Option<Task<()>>,
}

/// A page's width and height in GPUI pixels, and the window's scale.
type PageSize = (f32, f32, f32);

/// Whether a picture shows the page at its current size and scale (within a pixel): one taken at
/// another size or scale (before a resize, on another screen) would show the page squeezed or
/// shifted, so only one that fits is drawn.
fn fits(image: &RenderImage, (width, height, scale): PageSize) -> bool {
    let natural = image.size(0);
    (natural.width.0 as f32 / scale - width).abs() <= 1.0
        && (natural.height.0 as f32 / scale - height).abs() <= 1.0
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
        self.last_capture_hash = None;
        self.unchanged_streak = 0;
        self.pointer_outside_captured = false;
    }

    /// The page navigated to a new URL: reset dedupe and backoff so the next capture refreshes it.
    pub(super) fn invalidate(&mut self) {
        self.taken_at = None;
        self.last_capture_hash = None;
        self.unchanged_streak = 0;
        self.pointer_outside_captured = false;
    }

    /// Adaptive periodic interval: stays at 2.5 s while the page is changing, and backs off while
    /// consecutive captures are identical so static Browser/Code/Live pages do not churn GPU/CPU.
    fn refresh_interval(&self, focused: bool) -> Duration {
        match self.unchanged_streak {
            0 => REFRESH_EVERY,
            1 => Duration::from_secs(5),
            2 => Duration::from_secs(10),
            _ if focused => Duration::from_secs(15),
            _ => Duration::from_secs(30),
        }
    }

    /// A capture may start: none on its way, and the last one `every` old.
    fn due(&self, every: Duration) -> bool {
        self.in_flight
            .is_none_or(|asked| asked.elapsed() >= CAPTURE_GIVE_UP)
            && self.taken_at.is_none_or(|taken| taken.elapsed() >= every)
    }
}

impl CefSurface {
    /// The latest picture, if it shows the page at the size it has now: for a card that carries its
    /// page along, which the page's own view can't follow in step.
    pub(crate) fn current_picture(&self) -> Option<Arc<RenderImage>> {
        let picture = self.picture.borrow();
        let page = picture.page_size?;
        picture.image.clone().filter(|image| fits(image, page))
    }

    /// Starts the loop that keeps this page's picture fresh, once. Exits cleanly once hidden for
    /// `FORGET_AFTER` so parked/hidden pages never wake the main thread; `paint_page_picture`
    /// restarts it if the page is shown again.
    pub(super) fn ensure_picture_refresh(&mut self, cx: &mut Context<Self>) {
        if self.picture.borrow().refresh.is_some() {
            return;
        }
        let task = cx.spawn(async move |surface, cx| {
            cx.background_executor().timer(FIRST_PICTURE_AFTER).await;
            loop {
                let next_wait = surface.update(cx, |surface, cx| {
                    if let Some(hidden) = surface.hidden_for() {
                        if hidden >= FORGET_AFTER {
                            let mut picture = surface.picture.borrow_mut();
                            picture.forget();
                            picture.refresh = None;
                            return None;
                        }
                        return Some((FORGET_AFTER - hidden).max(Duration::from_millis(50)));
                    }
                    let (covered, interval, has_image) = {
                        let picture = surface.picture.borrow();
                        let focused = picture.keyboard.is_some_and(|(had, _)| had);
                        (
                            picture.covered,
                            picture.refresh_interval(focused),
                            picture.image.is_some(),
                        )
                    };
                    let app_active = cx.active_window().is_some();
                    if !covered && (app_active || !has_image) {
                        surface.take_picture_if_due(interval / 2, cx);
                    }
                    Some(if app_active {
                        interval
                    } else {
                        INACTIVE_APP_CHECK_EVERY
                    })
                });
                let Ok(Some(wait)) = next_wait else {
                    return;
                };
                cx.background_executor().timer(wait).await;
            }
        });
        self.picture.borrow_mut().refresh = Some(task);
    }

    /// Pictures the page when its view is on screen and uncovered and its last picture is `every`
    /// old.
    pub(crate) fn take_picture_if_due(&mut self, every: Duration, cx: &mut Context<Self>) {
        let Some(browser) = self.browser.as_ref() else {
            return;
        };
        if !self.visible
            || !browser.is_shown()
            || browser.is_covered()
            || !self.picture.borrow().due(every)
        {
            return;
        }
        #[cfg(target_os = "macos")]
        if idle::paused() {
            return;
        }
        let Some(shot) = browser.capture_viewport() else {
            return;
        };
        let prev_hash = {
            let mut picture = self.picture.borrow_mut();
            picture.in_flight = Some(Instant::now());
            let fits_now = picture
                .image
                .as_deref()
                .zip(picture.page_size)
                .is_some_and(|(image, page)| fits(image, page));
            fits_now.then_some(picture.last_capture_hash).flatten()
        };
        let picture = self.picture.clone();
        let browser_id = browser.identifier();
        cx.spawn(async move |surface, cx| {
            // CDXC:CefRuntime 2026-11-30 WHY:
            // The whole screenshot is moved in, not only its answer: an `async move` closure that names only `shot.picture` captures that one field and drops the rest at once, the DevTools observer's registration with it, so CEF released the observer, its answer slot went, and every capture ended cancelled with no picture (Mac check of #887 at e4754d3c). Same trap as CDXC:SessionChat 2026-10-23 in cef_surface.rs.
            let mut shot = shot;
            let answer = (&mut shot.picture).await;
            drop(shot);
            enum CaptureDecode {
                Skipped,
                Unchanged,
                Decoded(Arc<RenderImage>, u64),
            }
            let (decoded, outcome) = match answer {
                Err(_) => (CaptureDecode::Skipped, json!({ "result": "cancelled" })),
                Ok(None) => (CaptureDecode::Skipped, json!({ "result": "refused" })),
                Ok(Some(data)) => {
                    let length = data.len();
                    match cx
                        .background_spawn(async move {
                            let hash = hash_capture_data(&data);
                            if prev_hash == Some(hash) {
                                return Ok(None);
                            }
                            decode(&data).map(|image| Some((image, hash)))
                        })
                        .await
                    {
                        Ok(None) => (
                            CaptureDecode::Unchanged,
                            json!({
                                "result": "unchanged",
                                "base64Length": length,
                            }),
                        ),
                        Ok(Some((image, hash))) => {
                            let size = image.size(0);
                            (
                                CaptureDecode::Decoded(image, hash),
                                json!({
                                    "result": "picture",
                                    "base64Length": length,
                                    "size": [size.width.0, size.height.0],
                                }),
                            )
                        }
                        Err(error) => (
                            CaptureDecode::Skipped,
                            json!({
                                "result": "undecodable",
                                "base64Length": length,
                                "error": error,
                            }),
                        ),
                    }
                }
            };
            crate::support_logs::append(
                crate::support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.cef.pagePicture",
                json!({ "browserId": browser_id, "capture": outcome }),
            );
            let (drawn_now, refit) = {
                let mut picture = picture.borrow_mut();
                picture.in_flight = None;
                picture.taken_at = Some(Instant::now());
                let arrived = match decoded {
                    CaptureDecode::Unchanged => {
                        picture.unchanged_streak = picture.unchanged_streak.saturating_add(1);
                        false
                    }
                    CaptureDecode::Decoded(image, hash) => {
                        picture.unchanged_streak = 0;
                        picture.last_capture_hash = Some(hash);
                        if let Some(old) = picture.image.replace(image)
                            && std::mem::take(&mut picture.on_atlas)
                        {
                            picture.retired.push(old);
                        }
                        true
                    }
                    CaptureDecode::Skipped => false,
                };
                let misfit = arrived
                    && !picture.covered
                    && picture.refits < REFITS_PER_SIZE
                    && picture
                        .image
                        .as_deref()
                        .zip(picture.page_size)
                        .is_some_and(|(image, page)| !fits(image, page));
                if misfit {
                    picture.refits += 1;
                }
                (
                    arrived && (picture.covered || picture.uncovered_at.is_some()),
                    misfit,
                )
            };
            // CDXC:CefRuntime 2026-12-03 WHY:
            // Only a picture GPUI is drawing right now (under a cover, or in the moment after one goes) redraws the window; a fresh one for an uncovered page waits for the next paint. Redrawing for every picture repainted the whole window every 2.5 seconds while a page sat idle on screen, and on Linux every repaint of the window under XWayland can briefly show its own pixels where the page is (issue #1066: a Browser that flickers while nothing happens). That redraw was also how a picture taken mid-resize got retaken (the paint saw it did not fit and asked again), a loop that drew nonstop for as long as pictures came back another size; now such a picture asks again itself a moment later, a few times per page size, without drawing anything.
            if drawn_now {
                surface.update(cx, |_, cx| cx.notify()).ok();
            }
            if refit {
                cx.background_executor().timer(REFIT_AFTER).await;
                surface
                    .update(cx, |surface, cx| {
                        surface.take_picture_if_due(Duration::ZERO, cx)
                    })
                    .ok();
            }
        })
        .detach();
    }
}

fn hash_capture_data(data: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    data.as_bytes().hash(&mut hasher);
    hasher.finish()
}

/// Base64 JPEG (or PNG) to the BGRA picture GPUI's atlas takes. Converts RGB to BGRA in a single
/// pass without an intermediate RGBA allocation.
pub(crate) fn decode(data: &str) -> Result<Arc<RenderImage>, String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|error| format!("base64: {error}"))?;
    let dynamic = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
        .or_else(|_| image::load_from_memory(&bytes))
        .map_err(|error| format!("image: {error}"))?;
    let pixels = match dynamic {
        image::DynamicImage::ImageRgb8(rgb) => {
            let (width, height) = rgb.dimensions();
            let raw = rgb.into_raw();
            let mut bgra = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for px in raw.chunks_exact(3) {
                bgra.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
            image::RgbaImage::from_raw(width, height, bgra)
                .ok_or_else(|| "bgra buffer size mismatch".to_string())?
        }
        other => {
            let mut rgba = other.into_rgba8();
            for pixel in rgba.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            rgba
        }
    };
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

fn point_near_bounds(pos: gpui::Point<Pixels>, bounds: Bounds<Pixels>, margin: f32) -> bool {
    let m = gpui::px(margin);
    pos.x >= bounds.origin.x - m
        && pos.x <= bounds.right() + m
        && pos.y >= bounds.origin.y - m
        && pos.y <= bounds.bottom() + m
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
    cover_bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let picture = surface.read(cx).picture.clone();
    if picture.borrow().refresh.is_none() {
        surface.update(cx, |surface, cx| surface.ensure_picture_refresh(cx));
    }
    // `cover_bounds` also holds DevTools beside the page, which goes off screen with it.
    // An agent resizing the page for a screenshot hides it behind its picture too
    // (cef/shell/agent_page_size.rs).
    let covered = page_cover::covered(cover_bounds, window)
        | crate::cef::agent_holds_page_size(browser.identifier());
    let mut state = picture.borrow_mut();
    for old in state.retired.drain(..) {
        window.drop_image(old).ok();
    }
    let page_size = (
        bounds.size.width.as_f32(),
        bounds.size.height.as_f32(),
        window.scale_factor(),
    );
    if state.page_size != Some(page_size) {
        state.page_size = Some(page_size);
        state.refits = 0;
        state.unchanged_streak = 0;
        state.last_capture_hash = None;
    }
    let fitting = state.image.clone().filter(|image| fits(image, page_size));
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
                    "page": [page_size.0, page_size.1, page_size.2],
                }),
            );
            // Off screen once this frame (the picture, or the page's background, and the cover)
            // is on screen.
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
    // The first paint at a new size asks for a picture that fits it; one that still comes back
    // another size asks again itself (`take_picture_if_due`).
    let picture_out_of_date =
        state.image.is_some() && fitting.is_none() && !state.covered && state.refits == 0;
    if picture_out_of_date {
        state.refits = 1;
    }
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
        if !phase.bubble() {
            return;
        }
        let inside = bounds.contains(&event.position);
        let should_capture = {
            let mut state = picture.borrow_mut();
            let gap = state
                .last_mouse_move
                .is_some_and(|last| last.elapsed() >= POINTER_LEAVE_GAP);
            state.last_mouse_move = Some(Instant::now());
            if inside {
                state.pointer_was_inside = true;
                state.pointer_outside_captured = false;
                false
            } else {
                let near_edge = point_near_bounds(event.position, bounds, POINTER_EDGE_MARGIN);
                if state.pointer_was_inside || (gap && near_edge) {
                    state.pointer_was_inside = false;
                    state.pointer_outside_captured = false;
                    state.unchanged_streak = 0;
                }
                let page_focused = state.keyboard.is_some_and(|(had, _)| had);
                if !state.covered
                    && (!state.pointer_outside_captured || page_focused)
                    && state.due(POINTER_REFRESH_EVERY)
                {
                    if !page_focused {
                        state.pointer_outside_captured = true;
                    }
                    true
                } else {
                    false
                }
            }
        };
        if should_capture {
            surface
                .update(cx, |surface, cx| {
                    surface.take_picture_if_due(POINTER_REFRESH_EVERY, cx)
                })
                .ok();
        }
    });
}
