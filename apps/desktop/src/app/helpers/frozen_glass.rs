//! The one background of every dialog and card that opens over the app: the app's native dialogs
//! (window/modal_window_frame.rs draws it for all of them, notices and approvals included), an Inbox
//! card (native_chat/dock_ask_modal.rs), and the Docs and Canvas dialogs drawn inside the window. What
//! is behind the card shows through blurred, under the menus' own colour.
//!
//! CDXC:AppModal 2026-12-26 DECISION:
//! User, of the live pictures of the approval card: "i love for example the look of the inbox cards that appear in the inbox on macos ... can't we have the exact same bg but on linux/windows too not just on macos? i think this is the best one for dark mode. and for light mode just whitish with transparency is good." Then, of the Edit Project dialog, they want the same background for all dialogs ("make the bg look awesome for all dialogs"). Every dialog and card has the macOS Inbox card's look on every computer. On macOS, over a theme with an artwork, the artwork took the place of the blur behind that look on 2026-12-28 (CDXC:Theming on `glass_behind_window`). Supersedes the same day's "Like Settings" (Q2920, Q2921), which drew the Settings window's frosted artwork on the notices. Settings and the windows that share its look (the theme editor, the Agents Hub, GBot Settings), Live pages and the setup window keep their own backgrounds.
//!
//! CDXC:AppModal 2026-12-26 WHY:
//! Only macOS blurs behind a window the same way everywhere: a Linux compositor may not blur at all (CDXC:AppModal 2026-09-30 on `frosted_modal_alpha`) and Windows' acrylic adds its own grey. There the card takes one picture of the app as it opens (ghostex_capture/own_window.rs), blurred once in the background and drawn lined up with the window, so nothing is blurred again while the card is open.
//!
//! CDXC:AppModal 2026-12-26 WHY:
//! A dialog over a white web page turned mid-grey, because a third of what is behind it shows through. Behind a dark card nothing shows brighter than `MOST_LIGHT_ON_DARK`, and behind a light one nothing darker than `LEAST_LIGHT_ON_LIGHT`; everything else shows as it is, so over the app itself the card looks as the user picked it. macOS does it to the system's live blur (native/macos/GpuiCardGlass.m), the others to the picture (`hold_back`).

use gpui::{
    AnyElement, Bounds, Corners, Hsla, IntoElement as _, ParentElement as _, Pixels, RenderImage,
    Styled as _, point, px,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How much of the blur a frosted surface's tint covers in dark mode: 68%, clearly
/// translucent over blurred dark/art backdrops while keeping body text legible even over bright
/// wallpapers, well short of the near-solid 86% fill.
pub(crate) const FROSTED_PANEL_ALPHA_DARK: f32 = 0.68;

/// `FROSTED_PANEL_ALPHA_DARK` in light mode: translucent enough to let light/art backdrops softly
/// tint the surface while keeping dark ink crisp.
pub(crate) const FROSTED_PANEL_ALPHA_LIGHT: f32 = 0.78;

/// How many points of the app one pixel of the blurred picture covers. The blur is far wider, so
/// nothing is lost, and the blur itself takes a few milliseconds.
#[allow(dead_code)] // Only what takes the picture asks; a page and the previews never do.
pub(crate) const POINTS_PER_PIXEL: f32 = 4.0;

/// The brightest the blur may be behind a dark card, and the darkest behind a light one.
const MOST_LIGHT_ON_DARK: f32 = 0.25;
const LEAST_LIGHT_ON_LIGHT: f32 = 0.65;

/// Hey Ghostex's card holds a few large words over other apps, so it is clearer than a dialog: less
/// of the card's own colour, and more light behind a dark one.
const CLEAR_ALPHA_DARK: f32 = 0.46;
const CLEAR_ALPHA_LIGHT: f32 = 0.6;
const CLEAR_MOST_LIGHT_ON_DARK: f32 = 0.33;
/// From how a screen is told a colour to how bright it is.
#[allow(dead_code)] // See `POINTS_PER_PIXEL`.
const GAMMA: f32 = 2.2;

/// How much stronger macOS makes the colours of what it blurs.
#[allow(dead_code)] // See `POINTS_PER_PIXEL`.
const SATURATION: f32 = 1.8;

/// How long the picture takes to come up in the card once it is ready.
const REVEAL: Duration = Duration::from_millis(120);

/// A card stops waiting for a picture that has not come by then. Long, because a very busy computer
/// can take seconds to show the card's window at all, and the card is complete on its solid colour
/// meanwhile.
const GIVE_UP: Duration = Duration::from_secs(10);

/// One blurred picture of the app's window, taken as a card opens. Held in memory only, as long as
/// the card is open.
#[derive(Clone)]
pub(crate) struct FrozenGlass(Arc<Frozen>);

struct Frozen {
    /// Where the pictured window's content is, in screen points.
    frame: Bounds<Pixels>,
    /// The appearance the picture was toned for; the other one can't use it.
    light: bool,
    /// Whether the card's own window can be see-through at its corners.
    round: bool,
    /// Clearer than a dialog ([`FrozenGlass::clear`]).
    clear: bool,
    asked: Instant,
    picture: Mutex<Taken>,
    /// Whether the card's window is being woken for it ([`wake_for_picture`]).
    watched: AtomicBool,
}

#[derive(Clone)]
enum Taken {
    Waiting,
    Ready(Arc<RenderImage>, Instant),
    Failed,
}

#[allow(dead_code)] // Only what takes the picture makes one; a page and the previews never do.
impl FrozenGlass {
    pub(crate) fn waiting(frame: Bounds<Pixels>, light: bool, round: bool) -> Self {
        Self::new(frame, light, round, false)
    }

    /// The glass of a card that floats over other apps.
    pub(crate) fn clear(frame: Bounds<Pixels>, light: bool) -> Self {
        Self::new(frame, light, false, true)
    }

    fn new(frame: Bounds<Pixels>, light: bool, round: bool, clear: bool) -> Self {
        Self(Arc::new(Frozen {
            frame,
            light,
            round,
            clear,
            asked: Instant::now(),
            picture: Mutex::new(Taken::Waiting),
            watched: AtomicBool::new(false),
        }))
    }

    /// Blurs what `take` reads (opaque, blue first, the whole window at `POINTS_PER_PIXEL`) by `blur` points, on a thread
    /// of its own.
    pub(crate) fn take_in_background(
        &self,
        blur: f32,
        take: impl FnOnce() -> Option<image::RgbaImage> + Send + 'static,
    ) {
        let glass = self.clone();
        let started = std::thread::Builder::new()
            .name("card-glass".to_string())
            .spawn(move || {
                let picture = take().map(|pixels| glass.0.soften(&pixels, blur));
                glass.finish(picture);
            });
        if started.is_err() {
            self.finish(None);
        }
    }

    fn finish(&self, picture: Option<Arc<RenderImage>>) {
        if let Ok(mut slot) = self.0.picture.lock() {
            *slot = match picture {
                Some(picture) => Taken::Ready(picture, Instant::now()),
                None => Taken::Failed,
            };
        }
    }

    /// This glass as the first child of something in a window of its own with the corners `radii`,
    /// under `color`. `None` once there is no picture to wait for.
    pub(crate) fn behind(
        &self,
        color: Hsla,
        radii: Corners<Pixels>,
        light: bool,
    ) -> Option<AnyElement> {
        self.0
            .usable(light)
            .then(|| frozen_backdrop(self.0.clone(), color, radii, CardPlace::OwnWindow))
    }

    /// Frees the picture's texture in the window that drew it. A card in a window of its own needs
    /// no such call: the texture goes with the window.
    pub(crate) fn forget(self, cx: &mut gpui::App) {
        // Deferred: the window being updated is not among the windows `drop_image` reaches.
        cx.defer(move |cx| {
            if let Taken::Ready(picture, _) = self.0.taken() {
                cx.drop_image(picture, None);
            }
        });
    }
}

impl Frozen {
    /// Not one drawn for the other appearance (the theme editor changes it under an open card).
    fn usable(&self, light: bool) -> bool {
        self.light == light
            && match self.taken() {
                Taken::Waiting => self.asked.elapsed() < GIVE_UP,
                Taken::Ready(..) => true,
                Taken::Failed => false,
            }
    }

    fn taken(&self) -> Taken {
        self.picture
            .lock()
            .map_or(Taken::Failed, |taken| taken.clone())
    }

    #[allow(dead_code)] // See `POINTS_PER_PIXEL`.
    fn soften(&self, pixels: &image::RgbaImage, blur: f32) -> Arc<RenderImage> {
        let mut soft = image::imageops::fast_blur(pixels, (blur / POINTS_PER_PIXEL).max(0.1));
        for pixel in soft.pixels_mut() {
            if self.clear && !self.light {
                dim(&mut pixel.0);
            } else {
                hold_back(&mut pixel.0, self.light);
            }
        }
        Arc::new(RenderImage::new(vec![image::Frame::new(soft)]))
    }
}

/// Gives a blurred pixel macOS' stronger colours, then holds it to the brightness its card allows.
#[allow(dead_code)] // See `POINTS_PER_PIXEL`.
fn hold_back(pixel: &mut [u8; 4], light: bool) {
    let [b, g, r, _] = pixel.map(|channel| f32::from(channel) / 255.0);
    let grey = 0.0722 * b + 0.7152 * g + 0.2126 * r;
    for (channel, value) in pixel.iter_mut().zip([b, g, r]) {
        let value = grey + (value - grey) * SATURATION;
        let held = if light {
            value.clamp(LEAST_LIGHT_ON_LIGHT, 1.0)
        } else {
            value.clamp(0.0, MOST_LIGHT_ON_DARK)
        };
        *channel = (held * 255.0).round() as u8;
    }
}

/// The same for a clear card in dark mode, as a whole: held back channel by channel, every bright
/// colour turns the same grey, and the card looks muddy instead of like glass. How well text reads
/// on it follows from its brightness alone, so a strong colour stays strong.
#[allow(dead_code)] // See `POINTS_PER_PIXEL`.
fn dim(pixel: &mut [u8; 4]) {
    let [b, g, r, _] = pixel.map(|channel| f32::from(channel) / 255.0);
    let grey = 0.0722 * b + 0.7152 * g + 0.2126 * r;
    let strong = [b, g, r].map(|value| (grey + (value - grey) * SATURATION).clamp(0.0, 1.0));
    let [b, g, r] = strong.map(|value| value.powf(GAMMA));
    let bright = 0.0722 * b + 0.7152 * g + 0.2126 * r;
    let most = CLEAR_MOST_LIGHT_ON_DARK.powf(GAMMA);
    let held = (most / bright.max(most)).powf(1.0 / GAMMA);
    for (channel, value) in pixel.iter_mut().zip(strong) {
        *channel = (value * held * 255.0).round() as u8;
    }
}

/// The system blur of a card in a window of its own (macOS), held back like the picture. Call it
/// from the card's render: the blur follows the Menu blur setting while the card is open.
pub(crate) fn apply_card_blur(window: &gpui::Window) {
    super::apply_frosted_menu_blur(window);
    // Windows rounds a borderless window only when asked.
    #[cfg(all(target_os = "windows", not(ghostex_web)))]
    if super::window_glass_active() {
        window.set_background_corner_radius(px(SYSTEM_CARD_RADIUS));
    }
}

/// What every frosted window has behind its colour on macOS: the theme's blurred artwork, lined up
/// with the window it belongs to, and without an artwork the system blur, held back to nothing
/// brighter than `MOST_LIGHT_ON_DARK` in dark mode and nothing darker than `LEAST_LIGHT_ON_LIGHT` in
/// light mode. Without either the window turns light grey in a picture of the window
/// (CDXC:Theming 2026-12-28 in native/macos/GpuiCardGlass.m).
///
/// CDXC:Theming 2026-12-28 DECISION:
/// User, of the lists above the chat box coming out light grey in a picture of the window: "What's the best option to fix this always? ... we can even put the image in the background, really blurred, to make it look like it has glass, and use this everywhere in the app to fix this issue always please." Of four ways shown in the real app they picked "Theme artwork, everywhere" (Q3347): every menu, list and popover in a window of its own paints the theme's blurred artwork as the pieces inside the window do (CDXC:Theming 2026-11-29 in floating_glass.rs), and what has no artwork keeps the held back system blur. Asked whether dialogs and Inbox cards should too, although that replaces the Inbox card's look they had picked on 2026-12-26: "Artwork there too" (Q3350).
pub(crate) fn glass_behind_window(window: &gpui::Window) {
    lay_system_glass(window, menu_artwork_ready());
}

/// Hands the artwork on screen to the windows' native layer when it changed, and says whether they
/// have one.
#[cfg(all(target_os = "macos", not(ghostex_web)))]
fn menu_artwork_ready() -> bool {
    unsafe extern "C" {
        fn GhostexGpuiHasMenuArtwork(key: u64) -> bool;
        fn GhostexGpuiSetMenuArtwork(
            key: u64,
            bgra: *const u8,
            width: usize,
            height: usize,
            red: f64,
            green: f64,
            blue: f64,
        );
    }
    let Some(artwork) = super::MenuArtwork::on_screen() else {
        return false;
    };
    let key = artwork.key();
    // SAFETY: called on the main thread, like every caller of the native layer.
    if unsafe { GhostexGpuiHasMenuArtwork(key) } {
        return true;
    }
    let size = artwork.image.size(0);
    let (width, height) = (size.width.0 as usize, size.height.0 as usize);
    let Some(pixels) = artwork
        .pixels()
        .filter(|pixels| pixels.len() == width * height * 4)
    else {
        return false;
    };
    let base = artwork.base;
    // SAFETY: as above; the pixels outlive the call, which copies them.
    unsafe {
        GhostexGpuiSetMenuArtwork(
            key,
            pixels.as_ptr(),
            width,
            height,
            f64::from(base.r),
            f64::from(base.g),
            f64::from(base.b),
        );
        GhostexGpuiHasMenuArtwork(key)
    }
}

#[cfg(not(all(target_os = "macos", not(ghostex_web))))]
fn menu_artwork_ready() -> bool {
    false
}

fn lay_system_glass(window: &gpui::Window, artwork: bool) {
    #[cfg(all(target_os = "macos", not(ghostex_web)))]
    if let Ok(view) = super::cef_parent_native_view(window) {
        unsafe extern "C" {
            fn GhostexGpuiHoldBackCardGlass(
                view: *mut std::ffi::c_void,
                on: bool,
                artwork: bool,
                light: bool,
                shade: f64,
            );
        }
        let light = super::chrome_uses_light_appearance();
        let shade = if light {
            LEAST_LIGHT_ON_LIGHT
        } else {
            MOST_LIGHT_ON_DARK
        };
        // SAFETY: the window's own live view, on the main thread.
        unsafe {
            GhostexGpuiHoldBackCardGlass(
                view.cast(),
                super::window_glass_active(),
                artwork,
                light,
                f64::from(shade),
            );
        }
    }
    #[cfg(not(all(target_os = "macos", not(ghostex_web))))]
    let _ = (window, artwork);
}

/// The corners macOS gives the window of a card, which the card rounds itself on Linux, where the
/// system rounds none. Windows rounds the window its own way.
const SYSTEM_CARD_RADIUS: f32 = 16.0;

/// Where a card is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // The browser page and the previews draw only some of the cards.
pub(crate) enum CardPlace {
    /// In a window of its own over the app, which macOS blurs the app behind.
    OwnWindow,
    /// Inside the app's window.
    InWindow,
}

/// The background of a card while window glass is on. Round the card by `radius` and put `backdrop`
/// first in it (`relative`).
pub(crate) struct CardGlass {
    pub(crate) fill: Hsla,
    pub(crate) radius: Pixels,
    pub(crate) backdrop: Option<AnyElement>,
}

impl CardGlass {
    /// A flat card in a window of its own.
    pub(crate) fn solid(fill: Hsla) -> Self {
        Self {
            fill,
            radius: px(0.0),
            backdrop: None,
        }
    }
}

/// How the system backs the window of a card: Linux only lets its round corners be see-through,
/// because the card holds its own blur.
#[allow(dead_code)] // The browser page asks for no window background.
pub(crate) fn card_window_background() -> gpui::WindowBackgroundAppearance {
    if !super::window_glass_active() {
        gpui::WindowBackgroundAppearance::Opaque
    } else if cfg!(target_os = "linux") {
        gpui::WindowBackgroundAppearance::Transparent
    } else {
        gpui::WindowBackgroundAppearance::Blurred
    }
}

/// The corners a card in a window of its own ends up with: `drawn` where the card rounds itself, the
/// system's where that rounds the window.
#[allow(dead_code)] // The browser page has no such windows.
pub(crate) fn own_window_corners(drawn: Pixels) -> Pixels {
    /// Windows' own, whatever a window asks for.
    const WINDOWS_CORNERS: f32 = 8.0;
    if cfg!(target_os = "macos") {
        px(SYSTEM_CARD_RADIUS)
    } else if cfg!(target_os = "windows") && super::window_glass_active() {
        px(WINDOWS_CORNERS)
    } else {
        drawn
    }
}

/// A card's background: `color` is the menus' solid colour, `radius` the card's own corners. Of a
/// card in a window of its own only Linux takes them (none: `SYSTEM_CARD_RADIUS`), since the other
/// systems round the window themselves.
///
/// Without a picture (it could not be taken, a browser page, a dialog inside the window on macOS)
/// the theme's frosted artwork stands in, or the solid colour without an artwork.
pub(crate) fn card_glass(
    frozen: Option<&FrozenGlass>,
    color: Hsla,
    radius: Pixels,
    light: bool,
    place: CardPlace,
) -> CardGlass {
    let color = color.opacity(1.0);
    let tint = color.opacity(if light {
        FROSTED_PANEL_ALPHA_LIGHT
    } else {
        FROSTED_PANEL_ALPHA_DARK
    });
    if cfg!(all(target_os = "macos", not(ghostex_web))) && place == CardPlace::OwnWindow {
        return CardGlass {
            fill: tint,
            radius: px(0.0),
            backdrop: None,
        };
    }
    let rounds = cfg!(target_os = "linux")
        && place == CardPlace::OwnWindow
        && frozen.is_some_and(|frozen| frozen.0.round);
    let radius = match place {
        CardPlace::OwnWindow if !rounds => px(0.0),
        CardPlace::OwnWindow if radius == px(0.0) => px(SYSTEM_CARD_RADIUS),
        _ => radius,
    };
    let frozen = frozen
        .map(|frozen| &frozen.0)
        .filter(|frozen| frozen.usable(light));
    let Some(frozen) = frozen.cloned() else {
        return CardGlass {
            fill: color,
            radius,
            backdrop: super::art_window_glass_backdrop(Corners::all(radius), light)
                .map(|art| under_more_color(art, color, radius)),
        };
    };
    let tint = match (frozen.clear, light) {
        (false, _) => tint,
        (true, true) => color.opacity(CLEAR_ALPHA_LIGHT),
        (true, false) => color.opacity(CLEAR_ALPHA_DARK),
    };
    CardGlass {
        fill: color,
        radius,
        backdrop: Some(frozen_backdrop(frozen, tint, Corners::all(radius), place)),
    }
}

/// The theme's frosted artwork under more of the card's own colour: alone it is a window's
/// background, too lively and in light mode too dark for the small text of a card.
fn under_more_color(art: AnyElement, color: Hsla, radius: Pixels) -> AnyElement {
    gpui::div()
        .absolute()
        .inset_0()
        .child(art)
        .child(
            gpui::div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .bg(color.opacity(0.5)),
        )
        .into_any_element()
}

/// Draws the card's window again when its picture is there (or will not come), and until it has
/// faded in.
///
/// CDXC:AppModal 2026-12-26 WHY:
/// Not a chain of `request_animation_frame`: a frame that is drawn without painting this element again ends the chain, and about one card in seven then stayed on its solid colour until the mouse moved over it.
fn wake_for_picture(frozen: &Arc<Frozen>, window: &gpui::Window, cx: &gpui::App) {
    const EVERY: Duration = Duration::from_millis(16);
    if frozen.watched.swap(true, Ordering::Relaxed) {
        return;
    }
    let frozen = frozen.clone();
    window
        .spawn(cx, async move |cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let done = match frozen.taken() {
                    Taken::Ready(_, ready) => ready.elapsed() >= REVEAL,
                    Taken::Failed => true,
                    Taken::Waiting if frozen.asked.elapsed() < GIVE_UP => continue,
                    Taken::Waiting => true,
                };
                if cx.update(|window, _| window.refresh()).is_err() || done {
                    return;
                }
            }
        })
        .detach();
}

/// The picture, lined up with the app behind the card, under `tint`. It is placed again in every
/// frame, so it stays put while the card is moved or resized; a part of the card outside the app
/// shows the card's solid fill, and so does the whole card until the picture is there.
fn frozen_backdrop(
    frozen: Arc<Frozen>,
    tint: Hsla,
    radii: Corners<Pixels>,
    place: CardPlace,
) -> AnyElement {
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            wake_for_picture(&frozen, window, cx);
            let Taken::Ready(picture, ready) = frozen.taken() else {
                return;
            };
            let shown = (ready.elapsed().as_secs_f32() / REVEAL.as_secs_f32()).min(1.0);
            let origin = match place {
                CardPlace::OwnWindow => frozen.frame.origin - window.bounds().origin,
                CardPlace::InWindow => point(px(0.0), px(0.0)),
            };
            let placed = Bounds {
                origin,
                // Inside the window the card stays in its middle when the window is resized, and the
                // blur stretches with it.
                size: match place {
                    CardPlace::OwnWindow => frozen.frame.size,
                    CardPlace::InWindow => window.viewport_size(),
                },
            };
            let _ = window.paint_image(bounds, placed, radii, picture, 0, false);
            let tint = tint.alpha(1.0 - (1.0 - tint.a) * shown);
            window.paint_quad(gpui::fill(bounds, tint).corner_radii(radii));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}
