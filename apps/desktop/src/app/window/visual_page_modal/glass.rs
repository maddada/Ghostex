//! The picture behind the app's glass and the work area's tint over it, handed to the floating
//! window's page so the page's backdrop looks like the window it floats over: the reader's own
//! wallpaper or custom picture under the same tint (server/src/visual_pages/theme.rs paints it
//! under the page's glass cards). While the window is open it follows the app: a new wallpaper,
//! another glass setting, a new tint or the app's theme reach the page within a second, and a
//! move or resize of the window at once. The window paints the same picture, placed the same way,
//! behind its own header (`Backdrop`), so the header and the page read as one surface.
//!
//! CDXC:SessionChat 2026-11-02 DECISION:
//! User picked "A" on Q987: hand the page the picture behind its glass, so every page shows the reader's wallpaper (or their custom picture) the way the app's own glass does, instead of the painted dusk. Later the same day: "The bg of this isn't changing per different bg that I apply on my desktop" and "make it darker bg on dark mode": the live blur ("Desktop and windows") now hands over the desktop picture too, the page dims it with the work area's own tint (`windowGlassWorkAreaTintDark` / `Light` over the workspace colour) instead of a fixed purple, and the page follows changes while it is open. Video and live-style glass, glass off, the web build, the phone and pages opened elsewhere keep the painted dusk or dawn.
//! CDXC:SessionChat 2026-11-02 WHY:
//! The page can't be see-through (a windowed CEF browser always paints opaque), so it gets the main window's own blurred picture instead: GPUI's `background_wallpaper_snapshot`, a JPEG of a few dozen kilobytes, put into the page by a page script as a data URL. A gxserver address would be refused by the page's content policy (`img-src data: blob: https:`), and the picture belongs to this computer, not to the gxserver that serves the page. The picture is sent again only when its bytes change (GPUI keeps the last JPEG, so asking every second costs no encoding); the tint, placement and theme go in a small script of their own.
//! CDXC:SessionChat 2026-11-04 WHY:
//! User: "why are the bgs of inline htmls still not showing my real wallpaper but blurred like we agreed?". The scripts above never took: a script added for new documents (`Page.addScriptToEvaluateOnNewDocument`) runs before the parser has made `<html>`, so `document.documentElement` was null and both scripts threw (`TypeError: Cannot read properties of null (reading 'setAttribute')`, reproduced in Chromium with the same DevTools call), and the page kept the painted dusk. They were only ever sent again when the picture or the look changed, so the page window never showed the picture unless the wallpaper changed while it was open. Each script now waits for `<html>` (`on_root`), which still comes before the page's first script and first paint.
//! CDXC:SessionChat 2026-11-04 DECISION:
//! User: "can we make the titlebar part of the inline html instead of being a different color?" and "want to be able to resize and move them". The window paints the page's backdrop behind its header too: this picture under this tint at the same place on screen, or the page's own top colour without one (`PAGE_TOP_DARK` / `PAGE_TOP_LIGHT`). The picture is placed for the whole window and the page is told its part of it (`picture_rect`), so it runs on unbroken from the header into the page. While the window moves or is resized the new placement goes straight into the current page (`execute_app_owned_script`); the scripts kept for later documents are only added again on the once-a-second check, so a long drag does not pile them up.
//! CDXC:SessionChat 2026-11-05 DECISION:
//! User: "please make the bg more blurred (can't be changed by user basically), let's just set a heavier blur once here that we decide on". The main window's picture comes with the reader's own Blur setting (theirs is 3 points, so the picture was nearly sharp under the page's text), so the page window softens it once more itself: made small and blurred by a fixed `PICTURE_BLUR_POINTS` points of the screen (`soften`), the same for every reader. The window's band paints the same softened picture, so the two still match exactly.
//! CDXC:SessionChat 2026-11-22 DECISION:
//! User: "If we have Art selected, the background of these Live pages should be that art, but more blurred (like we do to the wallpaper)." Art themes (built-in artworks and Your image, `window_art.rs`) paint in an opaque GPUI window without a platform wallpaper snapshot, and Animated (`window_glass_live.rs`) previously returned `None`, leaving every Live page on Art or Animated with the flat dusk/dawn fill. `page_glass` now checks Art first (softening `window_art_snapshot` by `PICTURE_BLUR_POINTS` on top of `windowArtBlur` and combining `windowArtDim` with the work area tint in `art_tint`), then Animated (softening a frame of the active style in the current theme's colours from `live_backdrop.rs`), before falling through to Window transparency's Wallpaper / Custom image / Desktop snapshot.
//! SEE-ALSO: .dependencies/zed/crates/gpui_macos/src/window_wallpaper.rs (`jpeg`), app/helpers/window_art.rs (`window_art_snapshot`), server/src/visual_pages/theme.rs (`data-gx-glass`, `--gx-glass-tint-dark` / `-light`, `--gx-backdrop-top`).

use super::{
    CONTROL_INSET, GpuiVisualPageModalWindow, PAGE_BAND_HEIGHT, controls_side_attr,
    page_resize_edge,
};
use crate::app::helpers::{LivePageGlass, PageBackdrop};
use base64::Engine as _;
use gpui::{App, Bounds, Context, Pixels, Point, Rgba, Size, Window, point, px, size};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// The picture's largest width in pixels: under the glass's blur no finer detail survives.
const PICTURE_MAX_WIDTH: u32 = 640;

/// How soft the page's picture is: a blur of this many points on the screen, whatever the main
/// window's own Blur setting (CDXC:SessionChat 2026-11-05 DECISION above). Halved from 60 to 30 on
/// the user's "please reduce the blur on the inline html bg it's too much now (do it by half)".
const PICTURE_BLUR_POINTS: f32 = 30.0;

/// The softened picture's width in pixels. Under that blur nothing finer than a few points
/// survives, so a small picture scaled up looks the same, and blurring and encoding it is cheap.
const SOFT_PICTURE_WIDTH: u32 = 320;

/// How often the open window checks whether the app's glass or theme changed.
const GLASS_CHECK_EVERY: Duration = Duration::from_secs(1);
/// And again this soon while a new picture is being made.
pub(crate) const GLASS_LOOK_AGAIN: Duration = Duration::from_millis(30);

/// The top of the page's painted dusk (dark) and dawn (light), which the header paints when there
/// is no picture: `--gx-backdrop-top` in server/src/visual_pages/theme.rs, where the floating
/// window's page fades its backdrop into this colour at its top edge.
pub(crate) const PAGE_TOP_DARK: u32 = 0x131313;
pub(crate) const PAGE_TOP_LIGHT: u32 = 0xf0f0f0;

/// Cached glass picture source so 60–120 Hz window drag/resize events (`keep == false`) recompute
/// only `picture_rect` and `look_script` without hitting AppKit FFI, cloning JPEGs, or hashing.
struct CachedGlassSource {
    jpeg: Arc<Vec<u8>>,
    bgra: Option<Arc<image::RgbaImage>>,
    screen_size: Size<Pixels>,
    screen_origin_offset: Option<Point<Pixels>>,
    tint: Rgba,
    display_bounds: Option<Bounds<Pixels>>,
    fetched_at: Instant,
}

impl CachedGlassSource {
    /// The picture as it lies in a window at `bounds`.
    fn placed(&self, bounds: Bounds<Pixels>) -> Glass {
        let on_screen = self.screen_origin_offset.map(|delta| bounds.origin + delta);
        Glass {
            jpeg: Arc::clone(&self.jpeg),
            bgra: self.bgra.clone(),
            rect: picture_rect(bounds.size, self.screen_size, on_screen),
            tint: self.tint,
            screen_size: self.screen_size,
            screen_origin_offset: self.screen_origin_offset,
        }
    }
}

/// What the page was last handed.
#[derive(Default)]
pub(super) struct PageGlass {
    /// The picture's JPEG, empty for none; `None` before the first hand-over.
    picture: Option<Arc<Vec<u8>>>,
    /// The look script last added for the documents the page loads later.
    kept_look: Option<String>,
    /// The look the current document was last given.
    shown_look: Option<String>,
    /// What the window paints behind its header, while the page has a picture.
    pub(super) backdrop: Option<Backdrop>,
    /// Last resolved glass source, reused during drags/resizes on the same display and shown until
    /// the next one is ready.
    cached_source: Option<CachedGlassSource>,
    /// Looks again soon, while a new picture is being made.
    again: Option<gpui::Task<()>>,
    /// The app's theme as of the last check, which picks the header's colour without a picture.
    pub(super) light: bool,
    /// Whether the window's controls sat on the left at the last check (`close_buttons_on_left`).
    controls_on_left: bool,
}

/// The picture behind the header: the page's own, at the same place, under the same tint.
/// Kept as a decoded `RenderImage` so the top band paints it on the very first frame with no
/// async-decode flash against the page below.
pub(super) struct Backdrop {
    pub(super) image: Arc<gpui::RenderImage>,
    /// The JPEG `image` was built from, so an unchanged picture is not rebuilt.
    jpeg: Arc<Vec<u8>>,
    /// Where the picture lies, in the window's coordinates.
    pub(super) rect: Bounds<Pixels>,
    pub(super) tint: Rgba,
}

/// The glass the page gets: its picture and where it lies in the window, and the work area's tint.
struct Glass {
    jpeg: Arc<Vec<u8>>,
    /// Pre-swapped BGRA pixels built on the background thread beside `jpeg`, avoiding a second
    /// JPEG decode on the UI thread when creating the window's header `RenderImage`.
    bgra: Option<Arc<image::RgbaImage>>,
    rect: Bounds<Pixels>,
    tint: Rgba,
    screen_size: Size<Pixels>,
    screen_origin_offset: Option<Point<Pixels>>,
}

struct PendingSoften {
    key: u64,
    raw_jpeg: Arc<Vec<u8>>,
    screen_width: f32,
    remember_source: Option<String>,
}

/// CDXC:Coordinators 2026-12-26 DECISION:
/// User, of Catch up: "the background is blurred, but sometimes it becomes unblurred and then it goes back to being blurred. Please let's fix this. I don't like that." So a picture that can't be had this moment (being made, softened or read) is `Later`, not `None`: whoever shows one keeps it until the next is ready to take its place. `None` only says that the theme has no picture.
enum PageGlassLookup {
    Ready(Glass),
    Pending(PendingSoften),
    /// `soon`: a new one is on its way. Otherwise the check every second is soon enough.
    Later {
        soon: bool,
    },
    None,
}

impl PageGlass {
    /// Nothing handed yet, in the app's theme as the window opens (`light`).
    pub(super) fn new(light: bool) -> Self {
        Self {
            light,
            controls_on_left: crate::app::window::round_close_button::close_buttons_on_left(),
            ..Self::default()
        }
    }
}

impl GpuiVisualPageModalWindow {
    /// Hands the new page its glass and keeps it in step while the window is open.
    pub(super) fn follow_page_glass(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        PAGE_WINDOWS_OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.sync_page_glass(true, window, cx);
        self.start_glass_watch(window, cx);
        // CDXC:SessionChat 2026-11-26 WHY: PR #761 also held the picture still through a move and
        // placed it on release. That changed every Mac's page window, including ones whose drag
        // never lagged, against the 11-04 DECISION above (a move places it at once), so a move
        // still places it at once; the drag itself glides through `child_window_drag_region`.
        self._glass_bounds = Some(cx.observe_window_bounds(window, |this, window, cx| {
            if !this.hidden {
                this.sync_page_glass(false, window, cx);
            }
        }));
    }

    fn start_glass_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self._glass_watch.is_some() {
            return;
        }
        self._glass_watch = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(GLASS_CHECK_EVERY).await;
                // `cx.update` is the page's own window. `this.update_in` would be whichever window read
                // the page last while drawing (see `sync_catch_up_look`).
                let watched = cx.update(|window, cx| {
                    this.update(cx, |this, cx| {
                        // A hidden page is only ordered out: stop polling until `refresh_page_glass`
                        // restarts it when the window is shown again.
                        if this.hidden {
                            this._glass_watch = None;
                            return;
                        }
                        this.sync_page_glass(true, window, cx);
                    })
                });
                if !matches!(watched, Ok(Ok(()))) {
                    return;
                }
            }
        }));
    }

    /// Stops the once-a-second glass check while the page window is hidden (`set_hidden(true)`).
    pub(super) fn pause_page_glass(&mut self) {
        self._glass_watch = None;
        self.glass.again = None;
    }

    /// Brings a page shown again up to date at once (app/visual_page_hidden.rs): the glass check
    /// stops while it is hidden and restarts here.
    pub(crate) fn refresh_page_glass(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_page_glass(true, window, cx);
        self.start_glass_watch(window, cx);
    }

    /// `keep`: the look also goes into the documents the page loads later (a reload, Refresh);
    /// otherwise only into the current one. Before the page exists (the window's first frame,
    /// `GpuiVisualPageModalWindow::new`) only the window's own backdrop is painted, so the window
    /// opens on its glass rather than on the flat top colour.
    pub(super) fn sync_page_glass(
        &mut self,
        keep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let light = crate::app::helpers::chrome_uses_light_appearance();
        let controls_on_left = crate::app::window::round_close_button::close_buttons_on_left();
        let bounds = self.bounds_on_screen(window);
        let display_bounds = window.display(cx).map(|display| display.bounds());
        if self.glass.light != light {
            // The other appearance's picture can't stay under this one's text.
            self.glass.cached_source = None;
        }
        let glass = if !keep
            && crate::app::helpers::window_glass_active()
            && let Some(cached) = self.glass.cached_source.as_ref().filter(|cached| {
                cached.display_bounds == display_bounds
                    && cached.fetched_at.elapsed() < GLASS_CHECK_EVERY
            }) {
            Some(cached.placed(bounds))
        } else {
            match page_glass(bounds, window, cx) {
                PageGlassLookup::Ready(glass) => {
                    self.glass.cached_source = Some(CachedGlassSource {
                        jpeg: Arc::clone(&glass.jpeg),
                        bgra: glass.bgra.clone(),
                        screen_size: glass.screen_size,
                        screen_origin_offset: glass.screen_origin_offset,
                        tint: glass.tint,
                        display_bounds,
                        fetched_at: Instant::now(),
                    });
                    Some(glass)
                }
                PageGlassLookup::Pending(pending) => {
                    soften_in_background(pending, cx);
                    self.look_at_page_glass_soon(keep, window, cx);
                    self.shown_page_glass(bounds)
                }
                PageGlassLookup::Later { soon } => {
                    if soon {
                        self.look_at_page_glass_soon(keep, window, cx);
                    }
                    self.shown_page_glass(bounds)
                }
                PageGlassLookup::None => {
                    self.glass.cached_source = None;
                    None
                }
            }
        };
        if let Some(surface) = self.surface.clone() {
            let jpeg = glass
                .as_ref()
                .map(|glass| Arc::clone(&glass.jpeg))
                .unwrap_or_else(empty_picture_arc);
            // Page scripts run in the current document and in every one it loads later, in the
            // order they were added, so a reload ends on the latest of each.
            let same_picture = self
                .glass
                .picture
                .as_ref()
                .is_some_and(|prev| Arc::ptr_eq(prev, &jpeg) || prev.as_ref() == jpeg.as_ref());
            if !same_picture {
                surface.read(cx).add_page_script(&picture_script(&jpeg));
                self.glass.picture = Some(jpeg);
            }
            let look = look_script(
                if light { "light" } else { "dark" },
                controls_on_left,
                glass.as_ref().map(|glass| (glass.rect, glass.tint)),
                page_zoom_factor(surface.read(cx).zoom_level()),
                page_resize_edge(self.beside()),
            );
            if keep && self.glass.kept_look.as_ref() != Some(&look) {
                surface.read(cx).add_page_script(&look);
                self.glass.kept_look = Some(look.clone());
                self.glass.shown_look = Some(look);
            } else if self.glass.shown_look.as_ref() != Some(&look) {
                surface.update(cx, |surface, _| surface.execute_app_owned_script(&look));
                self.glass.shown_look = Some(look);
            }
        }
        let backdrop = glass.and_then(|glass| {
            let image = match &self.glass.backdrop {
                Some(backdrop)
                    if Arc::ptr_eq(&backdrop.jpeg, &glass.jpeg)
                        || backdrop.jpeg.as_ref() == glass.jpeg.as_ref() =>
                {
                    backdrop.image.clone()
                }
                _ => match &glass.bgra {
                    Some(bgra) => Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
                        (**bgra).clone(),
                    )])),
                    None => decode_backdrop_image(&glass.jpeg)?,
                },
            };
            Some(Backdrop {
                image,
                jpeg: glass.jpeg,
                rect: glass.rect,
                tint: glass.tint,
            })
        });
        let changed = match (&self.glass.backdrop, &backdrop) {
            (Some(old), Some(new)) => {
                old.rect != new.rect || old.tint != new.tint || !Arc::ptr_eq(&old.image, &new.image)
            }
            (None, None) => false,
            _ => true,
        } || self.glass.light != light
            || self.glass.controls_on_left != controls_on_left;
        let replaced_image = match (&self.glass.backdrop, &backdrop) {
            (Some(old), Some(new)) if !Arc::ptr_eq(&old.image, &new.image) => {
                Some(old.image.clone())
            }
            (Some(old), None) => Some(old.image.clone()),
            _ => None,
        };
        self.glass.backdrop = backdrop;
        self.glass.light = light;
        self.glass.controls_on_left = controls_on_left;
        if let Some(old_image) = replaced_image {
            let _ = window.drop_image(old_image);
        }
        if changed {
            cx.notify();
        }
    }

    /// Where the page's view lies on the screen: the page window, or its part of the main window.
    fn bounds_on_screen(&self, window: &Window) -> Bounds<Pixels> {
        let window_bounds = window.bounds();
        let area = self.page_area(window);
        if !self.beside() || area.size.width <= px(0.0) {
            return window_bounds;
        }
        Bounds::new(window_bounds.origin + area.origin, area.size)
    }

    /// The picture shown, while the next one can't take its place yet.
    fn shown_page_glass(&self, bounds: Bounds<Pixels>) -> Option<Glass> {
        self.glass
            .cached_source
            .as_ref()
            .map(|shown| shown.placed(bounds))
    }

    fn look_at_page_glass_soon(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.glass.again = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(GLASS_LOOK_AGAIN).await;
            let _ = cx.update(|window, cx| {
                this.update(cx, |this, cx| {
                    if !this.hidden {
                        this.sync_page_glass(keep, window, cx);
                    }
                })
            });
        }));
    }
}

/// The Live page background for a place inside `window` that shows pages itself (Catch up,
/// native_chat/inbox_catch_up/look.rs): the picture a Live page window here would have, placed for
/// this window. `last` keeps the decoded picture while its JPEG stays the same.
pub(crate) enum InWindowGlass {
    Ready(LivePageGlass),
    /// No picture to give this moment: the one shown stays. `soon`: ask again after
    /// `GLASS_LOOK_AGAIN`, a new one is on its way.
    Later {
        soon: bool,
    },
    /// The theme has no picture.
    None,
}

pub(crate) fn in_window_glass(
    last: Option<&LivePageGlass>,
    window: &Window,
    cx: &mut App,
) -> InWindowGlass {
    match page_glass(window.bounds(), window, cx) {
        PageGlassLookup::Ready(glass) => {
            let image = match last {
                Some(last)
                    if Arc::ptr_eq(&last.jpeg, &glass.jpeg)
                        || last.jpeg.as_ref() == glass.jpeg.as_ref() =>
                {
                    Some(last.image.clone())
                }
                _ => match &glass.bgra {
                    Some(bgra) => Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
                        (**bgra).clone(),
                    )]))),
                    None => decode_backdrop_image(&glass.jpeg),
                },
            };
            match image {
                Some(image) => InWindowGlass::Ready(LivePageGlass {
                    image,
                    jpeg: glass.jpeg,
                    rect: glass.rect,
                    tint: glass.tint,
                }),
                None => InWindowGlass::Later { soon: false },
            }
        }
        PageGlassLookup::Pending(pending) => {
            soften_in_background(pending, cx);
            InWindowGlass::Later { soon: true }
        }
        PageGlassLookup::Later { soon } => InWindowGlass::Later { soon },
        PageGlassLookup::None => InWindowGlass::None,
    }
}

/// The scripts that give a page inside a window its `backdrop`: the picture (only when it changed)
/// and how it lies behind the page.
pub(crate) fn in_window_picture_script(glass: Option<&LivePageGlass>) -> String {
    picture_script(glass.map_or(&[][..], |glass| glass.jpeg.as_slice()))
}

/// The background holds for the app's theme only, so a page whose reader picked the other one keeps
/// that theme's own colours behind its text.
pub(crate) fn in_window_look_script(backdrop: PageBackdrop, light: bool) -> String {
    let theme = if light { "light" } else { "dark" };
    let (place, look) = match backdrop {
        PageBackdrop::Picture { size, at, tint } => (
            format!(
                "s.setProperty(\"--gx-glass-size\",\"{}px {}px\");\
s.setProperty(\"--gx-glass-position\",\"{}px {}px\");",
                css_px(size.width),
                css_px(size.height),
                css_px(at.x),
                css_px(at.y),
            ),
            format!("--gx-glass-dim:{}", css_rgba(tint)),
        ),
        PageBackdrop::Flat(color) => (
            String::new(),
            format!("--gx-backdrop:none;--background:{}", css_rgba(color)),
        ),
    };
    on_root(&format!(
        "var s=d.style,h=window.__gxHostLook;{place}\
if(!h){{h=window.__gxHostLook=new CSSStyleSheet();\
document.adoptedStyleSheets=document.adoptedStyleSheets.concat(h);}}\
h.replaceSync(\"html[data-gx-theme={theme}]{{{look}}}\");{}",
        follow_theme(theme)
    ))
}

/// Gives the page the app's theme, unless its reader or the page itself chose one.
fn follow_theme(theme: &str) -> String {
    format!(
        "if(d.hasAttribute(\"data-gx-theme-from\")||d.getAttribute(\"data-gx-theme\")===\"{theme}\")return;\
d.setAttribute(\"data-gx-theme\",\"{theme}\");\
Array.prototype.forEach.call(document.querySelectorAll(\".gx-theme-switch [data-gx-set-theme]\"),function(b){{\
b.setAttribute(\"aria-pressed\",b.getAttribute(\"data-gx-set-theme\")===\"{theme}\"?\"true\":\"false\");}});"
    )
}

/// Decodes a softened backdrop JPEG into a BGRA `RenderImage` so GPUI paints the header band
/// synchronously on the first frame instead of flashing a solid top colour while decoding.
fn decode_backdrop_image(jpeg: &[u8]) -> Option<Arc<gpui::RenderImage>> {
    let mut rgba = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .into_rgba8();
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
        rgba,
    )])))
}

/// The picture behind the main window's backdrop (Art, Your image, Animated, or Window
/// transparency's wallpaper/picture), where it lies in the page window `window`, and the tint
/// over it; `None` while the window is solid or uses a custom video.
fn page_glass(bounds: Bounds<Pixels>, window: &Window, cx: &mut App) -> PageGlassLookup {
    if !crate::app::helpers::window_glass_active() {
        return PageGlassLookup::None;
    }
    let display_width = window
        .display(cx)
        .map(|display| f32::from(display.bounds().size.width))
        .unwrap_or_else(|| f32::from(bounds.size.width).max(1280.0));
    let workspace = Rgba::from(crate::app::helpers::workspace_background_color());
    let work_alpha = crate::app::helpers::work_area_glass_alpha();

    // Art (built-in artwork or Your image): painted by GPUI inside an opaque window rather than
    // through the platform wallpaper layer. Soften it by `PICTURE_BLUR_POINTS` on top of the main
    // window's art blur, and combine `windowArtDim` with the work area's tint so dark and light
    // text stay as readable as in the chat behind it. Never fall through to the desktop wallpaper
    // while Art is active.
    if crate::app::helpers::window_art_active() {
        use crate::app::helpers::WindowArtPreview;
        let art = match crate::app::helpers::window_art_snapshot(cx) {
            WindowArtPreview::Ready(art) => art,
            WindowArtPreview::Making => return PageGlassLookup::Later { soon: true },
            WindowArtPreview::None => return PageGlassLookup::None,
        };
        let key = softened_key(&art.jpeg, display_width);
        let Some((jpeg, bgra)) = softened_if_cached(key) else {
            return PageGlassLookup::Pending(PendingSoften {
                key,
                raw_jpeg: art.jpeg,
                screen_width: display_width,
                remember_source: None,
            });
        };
        let tint =
            crate::app::helpers::live_page_art_tint(workspace, work_alpha, art.dim, art.light);
        return PageGlassLookup::Ready(Glass {
            jpeg,
            bgra,
            rect: picture_rect(bounds.size, art.size, None),
            tint,
            screen_size: art.size,
            screen_origin_offset: None,
        });
    }

    let tint = Rgba {
        a: work_alpha,
        ..workspace
    };

    // Animated (Live): render a snapshot of the active animated style in the current theme's
    // colours and brightness and soften it like Wallpaper mode. Custom video keeps dusk/dawn.
    if crate::app::helpers::window_glass_live::window_glass_live_mode() {
        let Some(live) = crate::app::helpers::window_glass_live::window_glass_live() else {
            return PageGlassLookup::None;
        };
        let Some((raw_jpeg, art_size)) = super::live_backdrop::render_snapshot(&live) else {
            return PageGlassLookup::None;
        };
        let key = softened_key(&raw_jpeg, display_width);
        let Some((jpeg, bgra)) = softened_if_cached(key) else {
            return PageGlassLookup::Pending(PendingSoften {
                key,
                raw_jpeg,
                screen_width: display_width,
                remember_source: None,
            });
        };
        return PageGlassLookup::Ready(Glass {
            jpeg,
            bgra,
            rect: picture_rect(bounds.size, art_size, None),
            tint,
            screen_size: art_size,
            screen_origin_offset: None,
        });
    }

    let main = crate::app::helpers::main_window_handle(cx);
    let picture = |window: &Window| {
        (
            window.background_wallpaper_snapshot(PICTURE_MAX_WIDTH),
            window.bounds(),
        )
    };
    // Asked by a place in the main window itself, which can't be entered again.
    let snapshot = if main == Some(window.window_handle()) {
        Some(picture(window))
    } else {
        main.and_then(|main| main.update(cx, |_, window, _| picture(window)).ok())
    };
    // The main window is busy drawing.
    let Some((snapshot, main_bounds)) = snapshot else {
        return PageGlassLookup::Later { soon: false };
    };
    let desktop = desktop_picture_path(bounds.center());
    let source = picture_source(desktop.as_deref());
    let Some(snapshot) = snapshot else {
        return match stand_in_glass(bounds, window, cx, tint, desktop.as_deref(), &source) {
            StandInLookup::Ready(glass) => PageGlassLookup::Ready(glass),
            StandInLookup::Pending => match remembered_glass(bounds.size, tint, &source) {
                Some(glass) => PageGlassLookup::Ready(glass),
                None => PageGlassLookup::Later { soon: true },
            },
            StandInLookup::None => match remembered_glass(bounds.size, tint, &source) {
                Some(glass) => PageGlassLookup::Ready(glass),
                // Nothing names a desktop picture this moment, so none was changed either.
                None if source.is_empty() => PageGlassLookup::Later { soon: false },
                None => PageGlassLookup::None,
            },
        };
    };
    // Held against the screen (and always under the live blur, which is the screen behind the
    // window), the page window shows the part of the screen it sits over, like the main window
    // does; attached to the window, the picture covers the page window. The page window and the
    // main window share one screen and one coordinate space, so the page window sits on the
    // screen where the main window does, moved by their difference.
    let screen_origin_offset = (crate::app::helpers::window_glass_shows_live_blur()
        || crate::app::helpers::window_glass_picture_follows_screen())
    .then(|| snapshot.window.origin - main_bounds.origin);
    let on_screen = screen_origin_offset.map(|delta| bounds.origin + delta);
    let screen_width = f32::from(snapshot.screen.width);
    let key = softened_key(&snapshot.jpeg, screen_width);
    let Some((jpeg, bgra)) = softened_if_cached(key) else {
        return PageGlassLookup::Pending(PendingSoften {
            key,
            raw_jpeg: Arc::new(snapshot.jpeg),
            screen_width,
            remember_source: (!source.is_empty()).then_some(source),
        });
    };
    remember_picture_async(jpeg.clone(), source, cx.background_executor());
    PageGlassLookup::Ready(Glass {
        jpeg,
        bgra,
        rect: picture_rect(bounds.size, snapshot.screen, on_screen),
        tint,
        screen_size: snapshot.screen,
        screen_origin_offset,
    })
}

/// What the page window's picture is a picture of: the custom picture the glass shows, else the
/// desktop picture macOS names for the page window's display (`desktop`), else nothing. The kept
/// picture is used only for the same one (`remembered_glass`).
fn picture_source(desktop: Option<&std::path::Path>) -> String {
    let (kind, path) = match crate::app::helpers::window_glass_custom_image() {
        Some(custom) => ("custom", custom),
        None => match desktop {
            Some(desktop) => ("desktop", desktop.to_path_buf()),
            None => return String::new(),
        },
    };
    format!("{kind}|{}", path.display())
}

/// CDXC:SessionChat 2026-11-16 DECISION:
/// User: "why dont i see the bg show here in the ghostex page pls? we implemented this before but i dont see it now anymore". The page window's picture comes from the main window's snapshot of the desktop picture, and that snapshot is `None` whenever macOS names a desktop picture file that cannot be opened. That is what happened on 2026-11-16: a wallpaper changer left the desktop on `$TMPDIR/StaticWallpaper/<n>_static.jpg`, which was gone by the afternoon (the system log showed Ghostex's once-a-second check failing on it, "can't open ... fileExists == false"). So the last picture the page window was handed is kept (in memory, and in the cache folder for the next launch) and used while the desktop picture can't be read, placed covering the window; the real picture takes over again as soon as one can be read. A video or a live style is not this: there the glass shows no picture on purpose, so the page keeps the painted dusk or dawn.
/// CDXC:SessionChat 2026-11-20 WHY:
/// User: "why is this inline html using my old wallpaper? make it use my current one, at least on restart; I hate stale wallpaper, it's not matching". The kept picture was used for whatever desktop picture could not be read, including a different one set since, so a new wallpaper that Ghostex may not open showed the previous one, across restarts too. It is now kept with what it is a picture of (`picture_source`: the desktop picture's path, or the custom picture's) and used only while that is still what the glass shows.
fn remembered_glass(window_size: Size<Pixels>, tint: Rgba, source: &str) -> Option<Glass> {
    let (jpeg, screen) = remembered_picture(source)?;
    Some(Glass {
        jpeg,
        bgra: None,
        rect: picture_rect(window_size, screen, None),
        tint,
        screen_size: screen,
        screen_origin_offset: None,
    })
}

/// CDXC:SessionChat 2026-11-17 WHY:
/// User: "why is this not showing the blurred bg like it used to??? it's inline html in the macos app". The desktop is a Wallspace video wallpaper. Wallspace plays the video itself and names a still of it, `$TMPDIR/StaticWallpaper/<key>_static.jpg`, as the macOS desktop picture, and that file was gone again (the system log showed the main window's once-a-second read failing on it, "fileExists == false"). The fallback of 2026-11-16 above only helps once a picture has been seen, and none had been since the app started, so the page window painted the flat dusk top (`PAGE_TOP_DARK`). While the desktop picture can't be read, the page now uses Wallspace's own poster of the wallpaper it is playing (`wallspace_poster`), which is the same scene, placed as the main window's picture would be. The kept picture still comes after it, for any other desktop picture that disappears.
/// CDXC:SessionChat 2026-11-20 WHY:
/// User: "why is this inline html using my old wallpaper? make it use my current one". The user had moved from Wallspace to iWallpaper, whose desktop picture lies in its own sandbox, which macOS will not let Ghostex open (the system log: "could not open ... com.macosgame.iwallpaper/Data/Documents/DesktopImage/<uuid>.png", "Operation not permitted"). The poster was picked from Wallspace's preferences, which still named Wallspace's last wallpaper, so the page showed that old scene. The poster is now taken only when the desktop picture is a Wallspace still, and by that still's own key; any other desktop picture Ghostex can't open is read off the screen instead (`captured_desktop`), when Ghostex already may read the screen.
enum StandInPicture {
    Ready(Vec<u8>),
    Pending,
    Unavailable,
}

enum StandInLookup {
    Ready(Glass),
    Pending,
    None,
}

fn stand_in_glass(
    bounds: Bounds<Pixels>,
    window: &Window,
    cx: &App,
    tint: Rgba,
    desktop: Option<&std::path::Path>,
    source: &str,
) -> StandInLookup {
    let Some(display) = window.display(cx).map(|display| display.bounds()) else {
        return StandInLookup::None;
    };
    let picture = match desktop.and_then(wallspace_poster) {
        Some(poster) => match stand_in_picture(&poster, display.size, cx) {
            // While Wallspace's poster is decoding asynchronously, stay pending instead of
            // falling through to `captured_desktop` (which would capture and cache the screen
            // instead of the poster).
            StandInPicture::Unavailable => captured_desktop(display, source, cx),
            other => other,
        },
        None => captured_desktop(display, source, cx),
    };
    let jpeg = match picture {
        StandInPicture::Ready(jpeg) => Arc::new(jpeg),
        StandInPicture::Pending => return StandInLookup::Pending,
        StandInPicture::Unavailable => return StandInLookup::None,
    };
    remember_picture_async(
        Arc::clone(&jpeg),
        source.to_string(),
        cx.background_executor(),
    );
    let screen_origin_offset = (crate::app::helpers::window_glass_shows_live_blur()
        || crate::app::helpers::window_glass_picture_follows_screen())
    .then(|| point(-display.origin.x, -display.origin.y));
    let on_screen = screen_origin_offset.map(|delta| bounds.origin + delta);
    StandInLookup::Ready(Glass {
        jpeg,
        bgra: None,
        rect: picture_rect(bounds.size, display.size, on_screen),
        tint,
        screen_size: display.size,
        screen_origin_offset,
    })
}

/// The path of the desktop picture macOS names for the display that holds `point` (GPUI's global
/// space), whether or not Ghostex may open it.
#[cfg(target_os = "macos")]
fn desktop_picture_path(point: Point<Pixels>) -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStrExt as _;
    unsafe extern "C" {
        fn GhostexGpuiDesktopPicturePath(
            x: f64,
            y: f64,
            out: *mut std::ffi::c_char,
            capacity: usize,
        ) -> usize;
    }
    let mut out = [0u8; 4096];
    let length = unsafe {
        GhostexGpuiDesktopPicturePath(
            crate::app::app_zoom::system_points(f32::from(point.x)),
            crate::app::app_zoom::system_points(f32::from(point.y)),
            out.as_mut_ptr().cast(),
            out.len(),
        )
    };
    (length > 0).then(|| std::ffi::OsStr::from_bytes(&out[..length.min(out.len())]).into())
}

#[cfg(not(target_os = "macos"))]
fn desktop_picture_path(_point: Point<Pixels>) -> Option<std::path::PathBuf> {
    None
}

/// Counts the page windows opened, so each one reads the screen afresh (`captured_desktop`).
static PAGE_WINDOWS_OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How long a picture read off the screen is used before it is read again while a page window
/// stays open: a wallpaper app may change its picture without a new name.
#[cfg(target_os = "macos")]
const CAPTURE_KEPT_FOR: Duration = Duration::from_secs(30);

/// The desktop of the display at `display` as it is on screen, cut to the display's shape and
/// softened like the main window's picture (`softened`); `None` when Ghostex may not read the
/// screen (it never asks) or on another system. Read again for each page window, when the desktop
/// picture (`source`) or the display changes, and every `CAPTURE_KEPT_FOR`.
#[cfg(target_os = "macos")]
fn captured_desktop(display: Bounds<Pixels>, source: &str, cx: &App) -> StandInPicture {
    type Key = (String, [u32; 4], u64);
    #[derive(Default)]
    struct DesktopCapture {
        last: Option<(Key, std::time::Instant, Vec<u8>)>,
        last_failed: Option<(Key, std::time::Instant)>,
        pending: bool,
    }
    static CAPTURE: std::sync::LazyLock<std::sync::Mutex<DesktopCapture>> =
        std::sync::LazyLock::new(Default::default);
    let key: Key = (
        source.to_string(),
        [
            f32::from(display.origin.x).to_bits(),
            f32::from(display.origin.y).to_bits(),
            f32::from(display.size.width).to_bits(),
            f32::from(display.size.height).to_bits(),
        ],
        PAGE_WINDOWS_OPENED.load(std::sync::atomic::Ordering::Relaxed),
    );
    let Ok(mut capture) = CAPTURE.lock() else {
        return StandInPicture::Unavailable;
    };
    let current = capture
        .last
        .as_ref()
        .filter(|(last_key, _, _)| *last_key == key);
    let recently_failed = capture
        .last_failed
        .as_ref()
        .is_some_and(|(failed_key, failed_at)| {
            *failed_key == key && failed_at.elapsed() < CAPTURE_KEPT_FOR
        });
    let needs_refresh =
        !recently_failed && current.is_none_or(|(_, taken, _)| taken.elapsed() >= CAPTURE_KEPT_FOR);
    let current = current.map(|(_, _, jpeg)| jpeg.clone());
    if needs_refresh && !capture.pending {
        capture.pending = true;
        // The glass watch re-checks shortly and swaps the capture in once ScreenCaptureKit finishes.
        cx.background_executor()
            .spawn(async move {
                let center = display.center();
                let jpeg = screen_capture_jpeg(
                    crate::app::app_zoom::system_points(f32::from(center.x)),
                    crate::app::app_zoom::system_points(f32::from(center.y)),
                )
                .and_then(|capture| screen_shaped_jpeg(&capture, display.size));
                let picture = jpeg.map(|jpeg| softened(&jpeg, f32::from(display.size.width)));
                if let Ok(mut capture) = CAPTURE.lock() {
                    if let Some(picture) = picture {
                        capture.last = Some((key, std::time::Instant::now(), picture));
                        capture.last_failed = None;
                    } else {
                        capture.last_failed = Some((key, std::time::Instant::now()));
                    }
                    capture.pending = false;
                }
            })
            .detach();
    }
    match current {
        Some(jpeg) => StandInPicture::Ready(jpeg),
        None if capture.pending => StandInPicture::Pending,
        None => StandInPicture::Unavailable,
    }
}

#[cfg(not(target_os = "macos"))]
fn captured_desktop(_display: Bounds<Pixels>, _source: &str, _cx: &App) -> StandInPicture {
    StandInPicture::Unavailable
}

/// What the desktop of the display holding (`x`, `y`) shows, as a JPEG (the native shim's
/// `GhostexGpuiDesktopCaptureJpeg`).
#[cfg(target_os = "macos")]
fn screen_capture_jpeg(x: f64, y: f64) -> Option<Vec<u8>> {
    unsafe extern "C" {
        fn GhostexGpuiDesktopCaptureJpeg(x: f64, y: f64, length: *mut usize) -> *mut u8;
        fn GhostexGpuiFreeBytes(bytes: *mut u8);
    }
    let mut length = 0usize;
    let bytes = unsafe { GhostexGpuiDesktopCaptureJpeg(x, y, &mut length) };
    if bytes.is_null() {
        return None;
    }
    let jpeg = unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec();
    unsafe { GhostexGpuiFreeBytes(bytes) };
    Some(jpeg)
}

/// Wallspace's poster of the wallpaper whose still is the desktop picture `desktop`
/// (`<key>_static.jpg` in its `StaticWallpaper` folder), when there is one.
#[cfg(target_os = "macos")]
fn wallspace_poster(desktop: &std::path::Path) -> Option<std::path::PathBuf> {
    let key = wallspace_key(desktop)?;
    let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
    let poster = home
        .join("Library/Caches/Wallspace/images/posters")
        .join(format!("{key}.webp"));
    poster.is_file().then_some(poster)
}

#[cfg(not(target_os = "macos"))]
fn wallspace_poster(_desktop: &std::path::Path) -> Option<std::path::PathBuf> {
    None
}

/// The wallpaper's key in the name of Wallspace's still `desktop`, `StaticWallpaper/<key>_static.*`.
/// Only digits, letters, `-` and `_`, since it names a file.
#[cfg(any(target_os = "macos", test))]
fn wallspace_key(desktop: &std::path::Path) -> Option<String> {
    let folder = desktop.parent()?.file_name()?.to_str()?;
    if folder != "StaticWallpaper" {
        return None;
    }
    let key = desktop.file_stem()?.to_str()?.strip_suffix("_static")?;
    (!key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'))
    .then(|| key.to_string())
}

/// The picture at `path`, cut to the shape of a screen `screen` points in size (the middle of it,
/// as a desktop fills the screen) and softened like the main window's (`softened`). Made again on
/// the background executor only when the file or the screen changes so decoding and blurring never
/// stall the GPUI drawing thread.
fn stand_in_picture(path: &std::path::Path, screen: Size<Pixels>, cx: &App) -> StandInPicture {
    type Key = (std::path::PathBuf, std::time::SystemTime, u32, u32);
    #[derive(Default)]
    struct StandInCache {
        last: Option<(Key, Vec<u8>)>,
        pending: Option<Key>,
        failed: Option<Key>,
    }
    static LAST: std::sync::LazyLock<std::sync::Mutex<StandInCache>> =
        std::sync::LazyLock::new(Default::default);
    let Ok(modified) = std::fs::metadata(path).and_then(|m| m.modified()) else {
        return StandInPicture::Unavailable;
    };
    let key: Key = (
        path.to_path_buf(),
        modified,
        f32::from(screen.width).to_bits(),
        f32::from(screen.height).to_bits(),
    );
    let Ok(mut cache) = LAST.lock() else {
        return StandInPicture::Unavailable;
    };
    if let Some((last_key, jpeg)) = cache.last.as_ref()
        && *last_key == key
    {
        return StandInPicture::Ready(jpeg.clone());
    }
    if cache.failed.as_ref() == Some(&key) {
        return StandInPicture::Unavailable;
    }
    if cache.pending.as_ref() != Some(&key) {
        cache.pending = Some(key.clone());
        let path = path.to_path_buf();
        cx.background_executor()
            .spawn(async move {
                let soft = std::fs::read(&path)
                    .ok()
                    .and_then(|bytes| screen_shaped_jpeg(&bytes, screen))
                    .map(|jpeg| softened(&jpeg, f32::from(screen.width)));
                if let Ok(mut cache) = LAST.lock() {
                    if let Some(soft) = soft {
                        cache.last = Some((key.clone(), soft));
                        if cache.failed.as_ref() == Some(&key) {
                            cache.failed = None;
                        }
                    } else {
                        cache.failed = Some(key.clone());
                    }
                    if cache.pending.as_ref() == Some(&key) {
                        cache.pending = None;
                    }
                }
            })
            .detach();
    }
    StandInPicture::Pending
}

/// `bytes`, a picture in any format the app reads, cut to the shape of `screen` around its middle
/// and made at most `PICTURE_MAX_WIDTH` pixels wide, as a JPEG.
fn screen_shaped_jpeg(bytes: &[u8], screen: Size<Pixels>) -> Option<Vec<u8>> {
    let picture = image::load_from_memory(bytes).ok()?.to_rgb8();
    let (width, height) = (picture.width(), picture.height());
    if width == 0 || height == 0 {
        return None;
    }
    let shape = f32::from(screen.width) / f32::from(screen.height).max(1.0);
    let (cut_width, cut_height) = if width as f32 / height as f32 > shape {
        (
            ((height as f32 * shape).round() as u32).clamp(1, width),
            height,
        )
    } else {
        (
            width,
            ((width as f32 / shape).round() as u32).clamp(1, height),
        )
    };
    let cut = image::imageops::crop_imm(
        &picture,
        (width - cut_width) / 2,
        (height - cut_height) / 2,
        cut_width,
        cut_height,
    )
    .to_image();
    let out_width = cut_width.min(PICTURE_MAX_WIDTH);
    let out_height =
        ((cut_height as f32 * out_width as f32 / cut_width as f32).round() as u32).max(1);
    let small = image::imageops::resize(
        &cut,
        out_width,
        out_height,
        image::imageops::FilterType::Triangle,
    );
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&small)
        .ok()?;
    Some(out)
}

/// The last picture the page window was handed, what it is a picture of (`picture_source`) and
/// its size (only its shape matters, to cover the window); read from the cache folder once per
/// launch.
struct Remembered {
    jpeg: Arc<Vec<u8>>,
    source: String,
    screen: Size<Pixels>,
}

static REMEMBERED: std::sync::Mutex<Option<Option<Remembered>>> = std::sync::Mutex::new(None);

fn empty_picture_arc() -> Arc<Vec<u8>> {
    static EMPTY: std::sync::OnceLock<Arc<Vec<u8>>> = std::sync::OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| Arc::new(Vec::new())))
}

fn remembered_path() -> std::path::PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .cache_dir
        .join("page-window-glass.jpg")
}

/// Where the kept picture's `source` is written, beside it. A picture kept without one (before
/// 2026-11-20) belongs to no source, so it is never shown.
fn remembered_source_path() -> std::path::PathBuf {
    remembered_path().with_extension("source")
}

fn remember_picture_async(
    jpeg: Arc<Vec<u8>>,
    source: String,
    background: &gpui::BackgroundExecutor,
) {
    if source.is_empty() {
        return;
    }
    if let Ok(remembered) = REMEMBERED.lock()
        && matches!(
            &*remembered,
            Some(Some(known))
                if known.source == source
                    && (Arc::ptr_eq(&known.jpeg, &jpeg) || known.jpeg.as_ref() == jpeg.as_ref())
        )
    {
        return;
    }
    background
        .spawn(async move {
            remember_picture(&jpeg, &source);
        })
        .detach();
}

/// Keeps `jpeg`, a picture of `source`, for the times that can't be read; written only when it
/// changed.
fn remember_picture(jpeg: &Arc<Vec<u8>>, source: &str) {
    let Ok(mut remembered) = REMEMBERED.lock() else {
        return;
    };
    if matches!(
        &*remembered,
        Some(Some(known))
            if known.source == source
                && (Arc::ptr_eq(&known.jpeg, jpeg) || known.jpeg.as_ref() == jpeg.as_ref())
    ) {
        return;
    }
    let Some(screen) = picture_size(jpeg) else {
        return;
    };
    *remembered = Some(Some(Remembered {
        jpeg: Arc::clone(jpeg),
        source: source.to_string(),
        screen,
    }));
    drop(remembered);
    let path = remembered_path();
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    for (path, bytes) in [
        (path.clone(), jpeg.as_slice()),
        (remembered_source_path(), source.as_bytes()),
    ] {
        let partial = path.with_extension("partial");
        if std::fs::write(&partial, bytes).is_ok() {
            let _ = std::fs::rename(&partial, &path);
        }
    }
}

/// The kept picture, from memory or else from the cache folder, while it is a picture of
/// `source`.
fn remembered_picture(source: &str) -> Option<(Arc<Vec<u8>>, Size<Pixels>)> {
    if source.is_empty() {
        return None;
    }
    let mut remembered = REMEMBERED.lock().ok()?;
    let known = remembered.get_or_insert_with(|| {
        let source = std::fs::read_to_string(remembered_source_path()).ok()?;
        let jpeg = std::fs::read(remembered_path()).ok()?;
        let screen = picture_size(&jpeg)?;
        Some(Remembered {
            jpeg: Arc::new(jpeg),
            source,
            screen,
        })
    });
    known
        .as_ref()
        .filter(|known| known.source == source)
        .map(|known| (Arc::clone(&known.jpeg), known.screen))
}

fn picture_size(jpeg: &[u8]) -> Option<Size<Pixels>> {
    let picture = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?;
    Some(size(
        px(picture.width() as f32),
        px(picture.height() as f32),
    ))
}

struct SoftenedEntry {
    key: u64,
    jpeg: Arc<Vec<u8>>,
    bgra: Option<Arc<image::RgbaImage>>,
}

/// The softened pictures kept, the last used at the end. More than one: windows on displays of
/// different widths each ask for their own copy every second, and with room for only one they would
/// push each other's out and soften the picture again and again.
struct SoftenedCache {
    kept: Vec<SoftenedEntry>,
    in_flight: Vec<u64>,
}

const SOFTENED_KEEP: usize = 4;

static SOFTENED_CACHE: std::sync::Mutex<SoftenedCache> = std::sync::Mutex::new(SoftenedCache {
    kept: Vec::new(),
    in_flight: Vec::new(),
});

fn softened_key(jpeg: &[u8], screen_width: f32) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    jpeg.hash(&mut hasher);
    screen_width.to_bits().hash(&mut hasher);
    hasher.finish()
}

fn softened_if_cached(key: u64) -> Option<(Arc<Vec<u8>>, Option<Arc<image::RgbaImage>>)> {
    let mut cache = SOFTENED_CACHE.lock().ok()?;
    let at = cache.kept.iter().position(|entry| entry.key == key)?;
    let entry = cache.kept.remove(at);
    let found = (entry.jpeg.clone(), entry.bgra.clone());
    cache.kept.push(entry);
    Some(found)
}

fn claim_soften_in_flight(key: u64) -> bool {
    let Ok(mut cache) = SOFTENED_CACHE.lock() else {
        return false;
    };
    if cache.kept.iter().any(|entry| entry.key == key) || cache.in_flight.contains(&key) {
        return false;
    }
    cache.in_flight.push(key);
    true
}

fn store_softened_entry(entry: SoftenedEntry) {
    if let Ok(mut cache) = SOFTENED_CACHE.lock() {
        cache.in_flight.retain(|key| *key != entry.key);
        cache.kept.retain(|kept| kept.key != entry.key);
        cache.kept.push(entry);
        let over = cache.kept.len().saturating_sub(SOFTENED_KEEP);
        cache.kept.drain(..over);
    }
}

fn compute_softened_entry(key: u64, jpeg: &[u8], screen_width: f32) -> SoftenedEntry {
    match soften_with_bgra(jpeg, screen_width, PICTURE_BLUR_POINTS) {
        Some((soft_jpeg, bgra)) => SoftenedEntry {
            key,
            jpeg: Arc::new(soft_jpeg),
            bgra: Some(Arc::new(bgra)),
        },
        None => SoftenedEntry {
            key,
            jpeg: Arc::new(jpeg.to_vec()),
            bgra: None,
        },
    }
}

/// Softens the picture asked for off the UI thread, unless that runs already. It is in the cache
/// when done, also if whoever asked is gone by then.
fn soften_in_background(pending: PendingSoften, cx: &App) {
    if !claim_soften_in_flight(pending.key) {
        return;
    }
    cx.background_executor()
        .spawn(async move {
            let entry =
                compute_softened_entry(pending.key, &pending.raw_jpeg, pending.screen_width);
            if let Some(source) = pending.remember_source.as_deref() {
                remember_picture(&entry.jpeg, source);
            }
            store_softened_entry(entry);
        })
        .detach();
}

/// Pre-softens a raw backdrop JPEG off the UI thread (called as soon as the active window art
/// finishes encoding its preview) so opening a Live page hits the softened cache on frame 0.
pub(crate) fn warm_page_glass_picture(raw_jpeg: Arc<Vec<u8>>, screen_width: f32, cx: &mut App) {
    soften_in_background(
        PendingSoften {
            key: softened_key(&raw_jpeg, screen_width),
            raw_jpeg,
            screen_width,
            remember_source: None,
        },
        cx,
    );
}

/// `jpeg`, the main window's picture of a screen `screen_width` points wide, softened for the page
/// (`soften_with_bgra`). The last one is kept, so the check every second costs nothing while the
/// picture stays the same; a picture that can't be read is handed over as it is.
fn softened(jpeg: &[u8], screen_width: f32) -> Vec<u8> {
    let key = softened_key(jpeg, screen_width);
    if let Some((soft, _)) = softened_if_cached(key) {
        return soft.as_ref().clone();
    }
    let entry = compute_softened_entry(key, jpeg, screen_width);
    let out = entry.jpeg.as_ref().clone();
    store_softened_entry(entry);
    out
}

/// `jpeg`, a picture of a whole screen `screen_width` points wide, made at most
/// `SOFT_PICTURE_WIDTH` pixels wide and blurred by `blur_points` points of that screen, returning
/// both the JPEG for CEF and a pre-swapped BGRA image for GPUI's header band.
fn soften_with_bgra(
    jpeg: &[u8],
    screen_width: f32,
    blur_points: f32,
) -> Option<(Vec<u8>, image::RgbaImage)> {
    let picture = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .to_rgb8();
    let width = picture.width().clamp(1, SOFT_PICTURE_WIDTH);
    let height = ((picture.height() as f32 * width as f32 / picture.width().max(1) as f32).round()
        as u32)
        .max(1);
    let small = image::imageops::resize(
        &picture,
        width,
        height,
        image::imageops::FilterType::Triangle,
    );
    let sigma = blur_points * width as f32 / screen_width.max(1.0);
    let soft = image::imageops::fast_blur(&small, sigma);
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&soft)
        .ok()?;
    let mut bgra = image::RgbaImage::new(soft.width(), soft.height());
    for (dst, src) in bgra.pixels_mut().zip(soft.pixels()) {
        *dst = image::Rgba([src.0[2], src.0[1], src.0[0], 255]);
    }
    Some((out, bgra))
}

#[cfg(test)]
fn soften(jpeg: &[u8], screen_width: f32, blur_points: f32) -> Option<Vec<u8>> {
    soften_with_bgra(jpeg, screen_width, blur_points).map(|(jpeg, _)| jpeg)
}

/// Where a picture laid out on a whole screen of `screen` lies in a window of `window_size`, in
/// the window's coordinates: held against the screen when the window's top-left corner is
/// `on_screen` there, else covering the window, centred.
fn picture_rect(
    window_size: Size<Pixels>,
    screen: Size<Pixels>,
    on_screen: Option<Point<Pixels>>,
) -> Bounds<Pixels> {
    if let Some(origin) = on_screen {
        return Bounds::new(point(-origin.x, -origin.y), screen);
    }
    let scale = (f32::from(window_size.width) / f32::from(screen.width).max(1.0))
        .max(f32::from(window_size.height) / f32::from(screen.height).max(1.0));
    let picture = size(screen.width * scale, screen.height * scale);
    Bounds::new(
        point(
            (window_size.width - picture.width) / 2.0,
            (window_size.height - picture.height) / 2.0,
        ),
        picture,
    )
}

/// Runs `body` with `d` set to the page's `<html>`, as soon as there is one. A script added for
/// new documents runs before the parser has made it (CDXC:SessionChat 2026-11-04 WHY above); the
/// observer's callback still runs before the page's first script.
fn on_root(body: &str) -> String {
    format!(
        "(function(){{function run(d){{{body}}}var d=document.documentElement;if(d){{run(d);return;}}\
new MutationObserver(function(_,o){{var d=document.documentElement;if(d){{o.disconnect();run(d);}}}})\
.observe(document,{{childList:true}});}})();"
    )
}

/// Shows `jpeg` behind the page, or takes the picture away when it is empty.
fn picture_script(jpeg: &[u8]) -> String {
    if jpeg.is_empty() {
        return on_root(
            "d.removeAttribute(\"data-gx-glass\");d.style.removeProperty(\"--gx-glass-picture\");",
        );
    }
    let picture = base64::engine::general_purpose::STANDARD.encode(jpeg);
    on_root(&format!(
        "d.setAttribute(\"data-gx-glass\",\"\");\
d.style.setProperty(\"--gx-glass-picture\",'url(\"data:image/jpeg;base64,{picture}\")');"
    ))
}

/// Chromium's page zoom factor for a CEF zoom level (each step is 1.2 times the last, the factor
/// the browser toolbar shows as a percentage), in the window's points: a page does not grow with
/// the app's zoom.
pub(crate) fn page_zoom_factor(zoom_level: f64) -> f32 {
    let factor = 1.2_f64.powf(zoom_level) as f32 / crate::app::app_zoom::app_zoom();
    if factor.is_finite() && factor > 0.0 {
        factor
    } else {
        1.0
    }
}

/// The app's theme (unless the reader or the page itself chose one, `data-gx-theme-from`, kit.rs),
/// which side of the band holds the window controls and their inset (`CONTROL_INSET`), and with a
/// picture where it lies (`rect`, in the window's coordinates; the page starts under the header and `edge` from the side)
/// and the tint for that theme; the other theme's tint is left to the page's default.
///
/// CDXC:SessionChat 2026-11-29 WHY:
/// The user on Windows: a darker band covered the bottom of every Live page window, over the page's own cards. The page had been zoomed out (Ctrl and the mouse wheel zoom a page on Windows and Linux, and Chromium keeps the zoom for the page's address), and the picture's size and place were handed over in the window's pixels, which the page reads as CSS pixels. Below 100% a CSS pixel is smaller than a window pixel, so the picture covered only part of the page, and the rest showed the flat page colour under the tint. Every length handed to the page is now divided by the page's zoom (`zoom`, `page_zoom_factor`), and a zoom change reaches the page with the next glass check.
fn look_script(
    theme: &str,
    controls_on_left: bool,
    glass: Option<(Bounds<Pixels>, Rgba)>,
    zoom: f32,
    edge: f32,
) -> String {
    let other = if theme == "light" { "dark" } else { "light" };
    let controls = controls_side_attr(controls_on_left);
    let page_px = |value: Pixels| css_px(value / zoom);
    let controls_inset = page_px(px(CONTROL_INSET));
    let glass = match glass {
        Some((rect, tint)) => format!(
            "s.setProperty(\"--gx-glass-size\",\"{}px {}px\");s.setProperty(\"--gx-glass-position\",\"{}px {}px\");\
s.setProperty(\"--gx-glass-tint-{theme}\",\"{}\");s.removeProperty(\"--gx-glass-tint-{other}\");",
            page_px(rect.size.width),
            page_px(rect.size.height),
            page_px(rect.origin.x - px(edge)),
            page_px(rect.origin.y - px(PAGE_BAND_HEIGHT)),
            css_rgba(tint),
        ),
        None => "s.removeProperty(\"--gx-glass-tint-light\");s.removeProperty(\"--gx-glass-tint-dark\");"
            .to_string(),
    };
    on_root(&format!(
        "var s=d.style;d.setAttribute(\"data-gx-controls\",\"{controls}\");\
s.setProperty(\"--gx-controls-inset\",\"{controls_inset}px\");{glass}\
{}",
        follow_theme(theme)
    ))
}

fn css_px(value: Pixels) -> String {
    format!("{}", (f32::from(value) * 100.0).round() / 100.0)
}

fn css_rgba(tint: Rgba) -> String {
    format!(
        "rgba({},{},{},{:.3})",
        (tint.r * 255.0).round(),
        (tint.g * 255.0).round(),
        (tint.b * 255.0).round(),
        tint.a
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_held_against_the_screen_sits_where_the_window_is_on_it() {
        let rect = picture_rect(
            size(px(900.0), px(700.0)),
            size(px(1728.0), px(1117.0)),
            Some(point(px(400.0), px(150.0))),
        );
        assert_eq!(rect.origin, point(px(-400.0), px(-150.0)));
        assert_eq!(rect.size, size(px(1728.0), px(1117.0)));
    }

    #[test]
    fn a_picture_attached_to_the_window_covers_it_centred() {
        // A tall window over a wide screen: the height decides, the sides are cut evenly.
        let rect = picture_rect(
            size(px(600.0), px(1000.0)),
            size(px(1600.0), px(1000.0)),
            None,
        );
        assert_eq!(rect.size, size(px(1600.0), px(1000.0)));
        assert_eq!(rect.origin, point(px(-500.0), px(0.0)));
        // A wide window: the width decides, top and bottom are cut evenly.
        let rect = picture_rect(
            size(px(2000.0), px(500.0)),
            size(px(1000.0), px(1000.0)),
            None,
        );
        assert_eq!(rect.size, size(px(2000.0), px(2000.0)));
        assert_eq!(rect.origin, point(px(0.0), px(-750.0)));
    }

    #[test]
    fn the_page_is_told_its_part_of_the_window_picture() {
        let look = look_script(
            "dark",
            false,
            Some((
                Bounds::new(point(px(-400.0), px(-150.0)), size(px(1728.0), px(1117.0))),
                Rgba {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.77,
                },
            )),
            1.0,
            6.0,
        );
        // The page starts under the header (and inside the resize edge), so its picture starts
        // that much higher (and further left).
        let left = -406.0;
        let top = -150.0 - PAGE_BAND_HEIGHT;
        assert!(
            look.contains(&format!("\"--gx-glass-position\",\"{left}px {top}px\"")),
            "{look}"
        );
        assert!(
            look.contains("\"--gx-glass-size\",\"1728px 1117px\""),
            "{look}"
        );
        assert!(
            look.contains("\"--gx-glass-tint-dark\",\"rgba(0,0,0,0.770)\""),
            "{look}"
        );
    }

    /// A picture of hard black and white stripes, `width` x `height`, as a JPEG.
    fn stripes(width: u32, height: u32) -> Vec<u8> {
        let picture = image::RgbImage::from_fn(width, height, |x, _| {
            if (x / 4) % 2 == 0 {
                image::Rgb([0, 0, 0])
            } else {
                image::Rgb([255, 255, 255])
            }
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
            .encode_image(&picture)
            .unwrap();
        out
    }

    /// How far a picture's pixels stray from its mean brightness.
    fn spread(jpeg: &[u8]) -> f32 {
        let picture = image::load_from_memory(jpeg).unwrap().to_luma8();
        let values: Vec<f32> = picture
            .pixels()
            .map(|pixel| f32::from(pixel.0[0]))
            .collect();
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        (values
            .iter()
            .map(|value| (value - mean).powi(2))
            .sum::<f32>()
            / values.len() as f32)
            .sqrt()
    }

    #[test]
    fn the_page_picture_is_softened_small_whatever_the_window_blur() {
        let sharp = stripes(640, 360);
        let soft = soften(&sharp, 1728.0, PICTURE_BLUR_POINTS).unwrap();
        let picture = image::load_from_memory(&soft).unwrap();
        assert_eq!(
            (picture.width(), picture.height()),
            (SOFT_PICTURE_WIDTH, 180)
        );
        // Stripes 4 pixels wide are gone: what is left is close to an even grey.
        assert!(spread(&sharp) > 100.0);
        assert!(spread(&soft) < 15.0, "{}", spread(&soft));
    }

    #[test]
    fn a_heavier_blur_leaves_less_of_the_picture() {
        let picture = image::RgbImage::from_fn(640, 360, |x, y| {
            image::Rgb([
                (x % 256) as u8,
                (y % 256) as u8,
                ((x / 64 + y / 64) % 2 * 255) as u8,
            ])
        });
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode_image(&picture)
            .unwrap();
        let light = spread(&soften(&jpeg, 1728.0, 10.0).unwrap());
        let heavy = spread(&soften(&jpeg, 1728.0, 90.0).unwrap());
        assert!(heavy < light, "{heavy} < {light}");
    }

    #[test]
    fn a_stand_in_picture_is_cut_to_the_screen_shape_around_its_middle() {
        // A 16:9 poster on a 16:10 screen loses its sides; on a 4:3 screen it loses more of them.
        let poster = stripes(1280, 720);
        let cut = screen_shaped_jpeg(&poster, size(px(1728.0), px(1080.0))).unwrap();
        let cut = image::load_from_memory(&cut).unwrap();
        assert_eq!((cut.width(), cut.height()), (PICTURE_MAX_WIDTH, 400));
        let cut = screen_shaped_jpeg(&poster, size(px(1024.0), px(768.0))).unwrap();
        let cut = image::load_from_memory(&cut).unwrap();
        assert_eq!((cut.width(), cut.height()), (PICTURE_MAX_WIDTH, 480));
        // A tall screen loses the top and bottom of a square picture instead.
        let cut = screen_shaped_jpeg(&stripes(400, 400), size(px(800.0), px(1600.0))).unwrap();
        let cut = image::load_from_memory(&cut).unwrap();
        assert_eq!((cut.width(), cut.height()), (200, 400));
        assert!(screen_shaped_jpeg(b"not a picture", size(px(800.0), px(600.0))).is_none());
    }

    #[test]
    fn wallspace_names_its_wallpaper_by_the_key_in_its_still() {
        use std::path::Path;
        let still = Path::new("/var/folders/x/T/StaticWallpaper/816347559438864_static.jpg");
        assert_eq!(wallspace_key(still).as_deref(), Some("816347559438864"));
        // Another app's desktop picture is not Wallspace's, whatever Wallspace last played.
        let other = Path::new(
            "/Users/me/Library/Containers/com.macosgame.iwallpaper/Data/Documents/DesktopImage/D270FA36.png",
        );
        assert_eq!(wallspace_key(other), None);
        assert_eq!(
            wallspace_key(Path::new("/Pictures/816347559438864_static.jpg")),
            None
        );
        // A key that would leave the posters folder is refused.
        assert_eq!(
            wallspace_key(Path::new("/T/StaticWallpaper/.._static.jpg")),
            None
        );
    }

    #[test]
    fn a_picture_that_cannot_be_read_is_handed_over_as_it_is() {
        assert_eq!(softened(b"not a jpeg", 1728.0), b"not a jpeg".to_vec());
    }

    #[test]
    fn every_page_script_waits_for_the_html_element() {
        for script in [
            picture_script(b"jpeg"),
            picture_script(&[]),
            look_script("light", true, None, 1.0, 0.0),
        ] {
            assert!(script.contains("var d=document.documentElement;if(d){run(d);return;}"));
            assert!(script.contains("new MutationObserver"));
            // Nothing touches `<html>` outside the function that is handed it.
            let outside = script.split_once("function run(d){").map(|(head, _)| head);
            assert_eq!(outside, Some("(function(){"));
        }
    }
}
