//! Art themes: an artwork painted behind the sidebar and the work area of an opaque window
//! (`windowArt`, `windowArtDim`, `windowArtBlur`). The window never lets the desktop through; the
//! surfaces over the artwork take the glass tints, so every view that already knows how to sit on
//! glass (`window_glass_active`) sits on the artwork the same way. The desktop and the GPUI web
//! build both compile this file (apps/gpui-web/src/app/helpers/window_art.rs is a link to it).
//!
//! CDXC:Theming 2026-11-21 WHY:
//! The picture backdrop Glass already has (Behind the glass > Picture) is drawn by each platform's window backend behind a see-through window, so it needs window glass, never reaches the web build, and lets the desktop show through wherever a surface is clear. Art is painted by GPUI itself as the window's bottom layer instead: one decoded bitmap per artwork, drawn as a single image quad and a dimming quad each frame, the same on macOS, Windows, Linux and in the browser.
//!
//! CDXC:Theming 2026-11-21 WHY:
//! No artwork ships inside the app (CDXC:Theming 2026-11-21 DECISION on `ARTWORKS` in packages/settings-catalog/src/data/themes.rs). gxserver downloads and keeps it (server/src/theme/art.rs); the desktop reads the file gxserver names, the web build gets its bytes in the answer. It is decoded (and blurred, when `windowArtBlur` asks) off the main thread; a few recent ones are kept (CDXC:Theming 2026-11-28 DECISION below), and all of them are freed once no artwork shows. Until the first one is here the window shows the theme's own colour, solid, and the artwork fades in when it arrives (at once with Reduce Motion); when it can't be downloaded (offline, or gxserver not up yet) the window stays solid and it is asked for again after a while (`retry_artwork_later`), or at once on a change of artwork or appearance. Dark mode paints `windowArt`, light mode `windowArtLight`.
//!
//! CDXC:Theming 2026-11-28 DECISION:
//! User: "When I change a wallpaper and blur and other settings like that, the art goes away and then fades in after a while. Please make it instant and not take time to load, unless we're loading the image from remote the first time, then that's ok I guess." Each change of artwork, blur, style, Black and white, theme colour or appearance used to fetch the file from gxserver again, decode it again, show the solid colour meanwhile and then fade the new artwork in over 450 ms. Now the last few finished artworks are kept (`ART_KEEP`), with the decoded picture of the artwork in use (`ART_SOURCE`) and the files of recent artworks (`ART_FILES`), so a change only redraws what it has to, off the main thread, while the artwork on screen stays until the new one is ready and swaps in at once. Only an artwork that appears where the window was solid (the first download, startup, art turned on) fades in. To keep each change short, a blurred Picture is made at half size (`HALF_SIZE_BLUR`) and the Live page window's preview is made only when that window asks (`window_art_snapshot`).
//! SEE-ALSO: app/helpers/window_glass.rs (`refresh_window_glass`, `window_glass_background_appearance`), packages/settings-catalog/src/data/themes.rs (the artworks and the themes' Art backgrounds), apps/gpui-web/src/app/helpers/web.rs.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, IntoElement, ObjectFit, ParentElement as _,
    RenderImage, Styled as _, StyledImage as _, div, img,
};

use super::window_art_style::{
    ArtChoice, ArtKey, ArtStyle, ArtTone, art_choice, art_surface_percents, blur_artwork,
    decode_artwork_rgba, stylise_artwork,
};

/// How long an artwork that appears over the solid window takes to fade in.
const ART_FADE_IN: Duration = Duration::from_millis(450);

/// How many finished artworks are kept (about 17.6 MB CPU + 17.6 MB GPU atlas each for a 2560 by
/// 1440 artwork plus its half-size frosted copy). Keeping 2 (active + previous) preserves instant
/// switching between the current artwork and the previous appearance/blur/artwork while cutting
/// worst-case decoded artwork memory by one full slot (~35 MB combined CPU+GPU).
const ART_KEEP: usize = 2;

/// How long the decoded unblurred source bitmap (`ART_SOURCE`, ~14 MB at 2560x1440) stays warm
/// after a decode completes so blur/style slider dragging remains instant, before being released
/// when idle (compressed bytes stay in `ART_FILES` so re-decoding needs no gxserver RPC).
const ART_SOURCE_IDLE_TTL: Duration = Duration::from_secs(30);

/// How many artwork files are kept in memory (100 to 400 KB each), so going back to an artwork asks
/// gxserver for nothing.
const ART_FILES_KEEP: usize = 6;

/// A small JPEG of the active artwork (toned and blurred as the main window draws it), for the
/// floating Live page window to soften further (`visual_page_modal/glass.rs`).
#[cfg(not(ghostex_web))]
pub(crate) struct WindowArtSnapshot {
    pub(crate) jpeg: Arc<Vec<u8>>,
    pub(crate) size: gpui::Size<gpui::Pixels>,
    pub(crate) dim: f32,
    pub(crate) light: bool,
}

/// What `window_art_snapshot` has for a Live page's background.
#[cfg(not(ghostex_web))]
pub(crate) enum WindowArtPreview {
    Ready(WindowArtSnapshot),
    /// The artwork or its preview is being made.
    Making,
    /// The window is solid: no artwork, or one that could not be had.
    None,
}

#[cfg(not(ghostex_web))]
const ART_PREVIEW_MAX_WIDTH: u32 = 640;

/// The Live page window's preview (`window_art_snapshot`), made only when that window asks: the
/// last one made (its artwork, JPEG and the artwork's size) and the artwork one is being made for.
#[cfg(not(ghostex_web))]
struct ArtPreview {
    made: Option<(ArtKey, Arc<Vec<u8>>, (u32, u32))>,
    making: Option<ArtKey>,
}

#[cfg(not(ghostex_web))]
static ART_PREVIEW: Mutex<ArtPreview> = Mutex::new(ArtPreview {
    made: None,
    making: None,
});

/// From this blur (points) on, a Picture is blurred and kept at half size: the blur leaves nothing
/// a full-size bitmap would show, and it takes a quarter of the time and the memory.
const HALF_SIZE_BLUR: u8 = 8;

static WINDOW_ART: Mutex<Option<ArtChoice>> = Mutex::new(None);
/// An artwork is chosen for the appearance the app shows.
static WINDOW_ART_ACTIVE: AtomicBool = AtomicBool::new(false);
/// The sidebar's and the work area's tint over the artwork, percent (the dark glass tints).
static ART_SIDEBAR_PERCENT: AtomicU8 = AtomicU8::new(88);
static ART_WORK_AREA_PERCENT: AtomicU8 = AtomicU8::new(88);

/// A finished artwork: decoded, blurred and drawn in its style for one `ArtKey`.
struct ReadyArt {
    key: ArtKey,
    image: Arc<RenderImage>,
    /// The same artwork blurred, grained and at half size, for glass surfaces over it: the
    /// ASCII and Dither surfaces (`window_art_frosted`) and, over every style, the pieces that
    /// float inside the window (`window_art_floating_frost`).
    frosted: Option<Arc<RenderImage>>,
    /// Whether nothing shows through the artwork: a picture of the user's own may be transparent.
    solid: bool,
}

/// The finished artworks kept (least recently drawn first), the one on screen, the ones being made
/// (one at a time per artwork, so dragging the blur slider makes only the latest value next; a
/// slow download of one artwork never holds up another) and the last one that could not be had
/// (tried again after a wait when its file could not be had, else only when another is asked for).
struct Decoded {
    ready: Vec<ReadyArt>,
    shown: Option<ArtKey>,
    pending: Vec<ArtKey>,
    failed: Option<ArtKey>,
}

static DECODED: Mutex<Decoded> = Mutex::new(Decoded {
    ready: Vec::new(),
    shown: None,
    pending: Vec::new(),
    failed: None,
});

/// An artwork's file: its id, Your image's picture, and for Your image the appearance (an artwork's
/// file is the same in both).
type SourceKey = (&'static str, u64, bool);

fn source_key(choice: ArtChoice) -> SourceKey {
    art_source_key(choice.key())
}

fn art_source_key((id, picture, _, _, light): ArtKey) -> SourceKey {
    (
        id,
        picture,
        id == ghostex_settings_catalog::YOUR_IMAGE_ART_ID && light,
    )
}

/// The artwork in use decoded and unblurred, so a change of blur, style or colour skips fetching
/// and decoding it. Released after [`ART_SOURCE_IDLE_TTL`] of inactivity once the finished artwork
/// is cached.
static ART_SOURCE: Mutex<Option<(SourceKey, Arc<image::RgbaImage>)>> = Mutex::new(None);
/// Generation counter bumped whenever `ART_SOURCE` is touched so idle release only drops it after
/// no decode has used it for [`ART_SOURCE_IDLE_TTL`].
static ART_SOURCE_GEN: AtomicU64 = AtomicU64::new(0);

/// Recent artwork files, least recently used first.
static ART_FILES: Mutex<Vec<(SourceKey, Arc<Vec<u8>>)>> = Mutex::new(Vec::new());

/// Tries in a row that could not get the artwork's file, which spaces the next ones out
/// (`art_retry_wait`).
static ART_MISSES: AtomicU32 = AtomicU32::new(0);
/// The latest retry asked for: an earlier one still waiting does nothing.
static ART_RETRY: AtomicU64 = AtomicU64::new(0);

/// The fade of an artwork appearing over the solid window: its number while it runs, else 0.
static ART_FADE: AtomicU64 = AtomicU64::new(0);
static ART_FADE_COUNT: AtomicU64 = AtomicU64::new(0);

/// Reads the art settings. Call after the appearance is known (`CHROME_LIGHT_APPEARANCE`).
/// Returns whether art turned on or off.
pub(crate) fn refresh_window_art(object: &serde_json::Map<String, serde_json::Value>) -> bool {
    let light = crate::CHROME_LIGHT_APPEARANCE.load(Ordering::Relaxed);
    let choice = art_choice(object, light);
    let (sidebar, work_area) = art_surface_percents(object, light);
    ART_SIDEBAR_PERCENT.store(sidebar, Ordering::Relaxed);
    ART_WORK_AREA_PERCENT.store(work_area, Ordering::Relaxed);
    if let Ok(mut art) = WINDOW_ART.lock()
        && *art != choice
    {
        *art = choice;
        ART_MISSES.store(0, Ordering::Relaxed);
        // A change of artwork or appearance tries an artwork that could not be had again; with no
        // artwork the window is solid, so the next one to appear fades in.
        if let Ok(mut decoded) = DECODED.lock() {
            decoded.failed = None;
            if choice.is_none() {
                decoded.shown = None;
            }
        }
    }
    let active = choice.is_some();
    WINDOW_ART_ACTIVE.swap(active, Ordering::Relaxed) != active
}

/// Whether the window paints an artwork behind its surfaces now.
pub(crate) fn window_art_active() -> bool {
    WINDOW_ART_ACTIVE.load(Ordering::Relaxed)
}

/// Whether the artwork on screen is drawn as ASCII or Dither (`windowArtStyle`), the styles the
/// chat's reading panel and the frosted glass surfaces are made for; a Picture draws the window as
/// it was before them (CDXC:Theming 2026-11-25 DECISION on `stylise_artwork`).
pub(crate) fn window_art_stylised() -> bool {
    window_art_active()
        && WINDOW_ART
            .lock()
            .ok()
            .and_then(|art| *art)
            .is_some_and(|art| art.tone.style != ArtStyle::Picture)
}

/// The calm ground small text sits on over an ASCII or Dither artwork: the work area's colour at 70%
/// (the strength is the user's, CDXC:Theming 2026-11-25 DECISION on `art_reading_panel` in
/// native_chat/render.rs). `None` over a Picture and without an artwork.
///
/// CDXC:Theming 2026-12-26 DECISION:
/// User, of the Session details panel, where the artwork's dots ran brighter than behind the chat: "the bg here is annoying to read man, in the cht it's darker and it's easier to read". The panels beside a chat (Session details, Work, Files, Changes) lay the chat's own wash over the artwork, edge to edge.
pub(crate) fn art_reading_wash() -> Option<gpui::Hsla> {
    const STRENGTH: f32 = 0.7;
    window_art_stylised()
        .then(|| crate::app::helpers::workspace_background_color().opacity(STRENGTH))
}

/// The ground of a whole pane or view: the chat's calm wash over an ASCII or Dither artwork, clear
/// over any other glass, `solid` in an opaque window. Whoever draws the pane paints it, once; what
/// lies inside stays clear (`glass_clear`), because a second wash would hide the artwork.
///
/// CDXC:Theming 2026-12-28 DECISION:
/// User, of the "Open a view" pane beside a chat: "this area here is showing tons of dots and it's hard to read text, please make this bg for the view match how it looks like for the chat!!" Every pane and view on the window's artwork takes the chat's wash from here: Open a view (whose cards let no dots through at all), all views of the side panel and of a Flow pane, their loading, sleeping and error states, and terminals (`terminal_pane_ground`).
pub(crate) fn pane_ground(solid: gpui::Hsla) -> gpui::Hsla {
    art_reading_wash().unwrap_or_else(|| crate::app::helpers::glass_clear(solid))
}

/// How much of the artwork the sidebar's tint covers.
pub(crate) fn window_art_sidebar_alpha() -> f32 {
    f32::from(ART_SIDEBAR_PERCENT.load(Ordering::Relaxed)) / 100.0
}

/// How much of the artwork the work area's tint covers.
pub(crate) fn window_art_work_area_alpha() -> f32 {
    f32::from(ART_WORK_AREA_PERCENT.load(Ordering::Relaxed)) / 100.0
}

/// Changes whenever what the backdrop draws changes, for views that redraw on their own key.
pub(crate) fn window_art_redraw_key() -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    window_art_active().hash(&mut hasher);
    if let Ok(art) = WINDOW_ART.lock() {
        art.map(|art| (art.key(), art.dim)).hash(&mut hasher);
    }
    ART_SIDEBAR_PERCENT
        .load(Ordering::Relaxed)
        .hash(&mut hasher);
    ART_WORK_AREA_PERCENT
        .load(Ordering::Relaxed)
        .hash(&mut hasher);
    hasher.finish()
}

/// The finished artwork `image` (BGRA) laid on the work area colour `base` (0xRRGGBB), at most
/// [`ART_PREVIEW_MAX_WIDTH`] pixels wide, as a JPEG for the floating Live page window
/// (`window_art_snapshot`), with the artwork's size.
#[cfg(not(ghostex_web))]
fn encode_art_preview(image: &RenderImage, base: u32) -> Option<(Vec<u8>, (u32, u32))> {
    let size = image.size(0);
    let (width, height) = (size.width.0.max(0) as u32, size.height.0.max(0) as u32);
    if width == 0 || height == 0 {
        return None;
    }
    let bgra = image.as_bytes(0)?;
    let base = [(base >> 16) as u8, (base >> 8) as u8, base as u8].map(f32::from);
    let mut flat = image::RgbImage::new(width, height);
    for (pixel, bgra) in flat.pixels_mut().zip(bgra.chunks_exact(4)) {
        let a = f32::from(bgra[3]) / 255.0;
        for (channel, under) in base.iter().enumerate() {
            pixel.0[channel] = (under + (f32::from(bgra[2 - channel]) - under) * a).round() as u8;
        }
    }
    let out_width = width.min(ART_PREVIEW_MAX_WIDTH);
    let out_height = ((height as f32 * out_width as f32 / width as f32).round() as u32).max(1);
    if out_width != width || out_height != height {
        flat = image::imageops::resize(
            &flat,
            out_width,
            out_height,
            image::imageops::FilterType::Triangle,
        );
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&flat)
        .ok()?;
    Some((out, (width, height)))
}

/// Draws the decoded artwork `source` into the BGRA bitmap GPUI draws, blurred by `blur` points
/// first (a Picture blurred by [`HALF_SIZE_BLUR`] or more at half size) and drawn in its style
/// (`stylise_artwork`), with its frosted copy. An artwork is WebP; Your image is any picture format
/// gxserver accepted (server/src/theme/art.rs), scaled down when huge (`decode_artwork_rgba`).
type DecodedArtwork = (Arc<RenderImage>, Option<Arc<RenderImage>>, bool);

fn decode_artwork(
    source: &image::RgbaImage,
    blur: u8,
    tone: ArtTone,
    light: bool,
) -> Option<DecodedArtwork> {
    let picture = tone.style == ArtStyle::Picture;
    let mut rgba = if picture && blur >= HALF_SIZE_BLUR {
        let half = image::imageops::resize(
            source,
            (source.width() / 2).max(1),
            (source.height() / 2).max(1),
            image::imageops::FilterType::Triangle,
        );
        image::imageops::fast_blur(&half, f32::from(blur) * 0.75)
    } else {
        blur_artwork(source, blur)
    };
    stylise_artwork(&mut rgba, tone, light);
    // The frosted copy starts from the artwork laid on the work area colour. ASCII and Dither draw
    // it behind their glass surfaces (`window_art_frosted`); every style draws it behind the pieces
    // that float inside the window (`window_art_floating_frost`).
    let frosted = Some({
        let mut flat = rgba.clone();
        let base = [
            (tone.base >> 16) as u8,
            (tone.base >> 8) as u8,
            tone.base as u8,
        ];
        for pixel in flat.pixels_mut() {
            let a = f32::from(pixel.0[3]) / 255.0;
            for channel in 0..3 {
                let under = f32::from(base[channel]);
                pixel.0[channel] =
                    (under + (f32::from(pixel.0[channel]) - under) * a).round() as u8;
            }
            pixel.0[3] = 255;
        }
        frost_artwork(&flat)
    });
    let solid = rgba.pixels().all(|pixel| pixel.0[3] == 255);
    // GPUI RenderImage expects BGRA.
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]));
    Some((image, frosted, solid))
}

/// The frosted copy's blur (in pixels of the half-size copy, so about 15 points on screen for a
/// 2560-pixel artwork on a 1920-point window) and its grain (luma steps either way).
const FROST_BLUR: f32 = 10.0;
const FROST_GRAIN: f32 = 6.0;

/// `flat` (the artwork on the work area colour) at half size, blurred and lightly grained, as the
/// BGRA bitmap a glass surface draws behind itself so it reads as frosted glass over the artwork.
fn frost_artwork(flat: &image::RgbaImage) -> Arc<RenderImage> {
    let (width, height) = ((flat.width() / 2).max(1), (flat.height() / 2).max(1));
    let small = image::imageops::resize(flat, width, height, image::imageops::FilterType::Triangle);
    let mut soft = image::imageops::fast_blur(&small, FROST_BLUR);
    for (x, y, pixel) in soft.enumerate_pixels_mut() {
        let hash =
            (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177);
        let grain = (((hash >> 16) & 0xff) as f32 / 255.0 * 2.0 - 1.0) * FROST_GRAIN;
        for channel in 0..3 {
            pixel.0[channel] = (f32::from(pixel.0[channel]) + grain)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
        pixel.0[3] = 255;
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(soft)]))
}

/// The frosted copy of the artwork on screen and its dimming, for a glass surface over it (the chat
/// box, native_chat/composer.rs), or `None` without an ASCII or Dither artwork (a Picture keeps the
/// surfaces as they were) or while it loads. Draw it where the
/// artwork itself is drawn (the window, cropped to fill) clipped to the surface, then the dimming
/// in the work area colour, then the surface's own tint.
pub(crate) struct FrostedArt {
    pub(crate) image: Arc<RenderImage>,
    pub(crate) dim: f32,
}

pub(crate) fn window_art_frosted() -> Option<FrostedArt> {
    if !window_art_stylised() {
        return None;
    }
    let choice = (*WINDOW_ART.lock().ok()?)?;
    let decoded = DECODED.lock().ok()?;
    let ready = on_screen(&decoded, choice.key())?;
    Some(FrostedArt {
        image: ready.frosted.clone()?,
        dim: f32::from(choice.dim) / 100.0,
    })
}

/// The frosted copy of the artwork on screen in any style, Picture included, its dimming and the
/// colour it dims toward (the same wash `window_art_backdrop` lays over the artwork itself), for
/// the pieces that float inside the window over it (`floating_glass_backdrop` in
/// helpers/floating_glass.rs), or `None` without an artwork or while it loads.
pub(crate) fn window_art_floating_frost() -> Option<(FrostedArt, gpui::Hsla)> {
    if !window_art_active() {
        return None;
    }
    let choice = (*WINDOW_ART.lock().ok()?)?;
    let decoded = DECODED.lock().ok()?;
    let ready = on_screen(&decoded, choice.key())?;
    let wash = art_wash(choice);
    Some((
        FrostedArt {
            image: ready.frosted.clone()?,
            dim: f32::from(choice.dim) / 100.0,
        },
        wash,
    ))
}

/// What an artwork is dimmed toward (`window_art_backdrop`).
fn art_wash(choice: ArtChoice) -> gpui::Hsla {
    match choice.tone.style {
        ArtStyle::Picture if choice.light => gpui::white(),
        ArtStyle::Picture => gpui::black(),
        ArtStyle::Ascii | ArtStyle::Dither => {
            crate::app::helpers::workspace_background_color().opacity(1.0)
        }
    }
}

/// The artwork as the window shows it, and the dimming over it, for a piece that has to look like the
/// bare window (Gx Air's fade under its header).
#[cfg(not(ghostex_web))]
pub(crate) fn window_art_on_screen() -> Option<(Arc<RenderImage>, gpui::Hsla)> {
    if !window_art_active() {
        return None;
    }
    let choice = (*WINDOW_ART.lock().ok()?)?;
    let decoded = DECODED.lock().ok()?;
    let image = on_screen(&decoded, choice.key())?.image.clone();
    let wash = art_wash(choice);
    Some((image, wash.opacity(f32::from(choice.dim) / 100.0)))
}

/// A dark, blurred glass backdrop for a window of its own laid over the artwork (Settings, GBot
/// Settings, the theme editor), rounded by `radii`, in every artwork style, Picture included: the frosted artwork, the
/// dimming the main window lays over the artwork itself (black or white for a Picture, the theme's
/// colour for ASCII and Dither), black smoke (dark mode) and the work area colour. `None` without
/// an artwork or while it loads.
///
/// CDXC:SessionChat 2026-11-25 DECISION:
/// User, after PR 757: "pls revert the chat box to look similar to the inbox above it: 1- wider pills bar that doesn't end before end of the chat box itself 2- bg color. also please make the scrolling in the chat transcript not bring the chat transcript behind my inbox and chat box (like we used to have before i merged this from jay)". The chat box's frosted glass, its pills tray and its floating over the transcript are gone (native_chat/composer.rs, render.rs); the box has its own solid fill with the pills along its top again, and the transcript ends above the Inbox and the box. This backdrop stays for Settings (the floating sidebar card it also drew went with the Floating sidebar layout, CDXC:Workarea 2026-12-12).
pub(crate) fn art_window_glass_backdrop(
    radii: gpui::Corners<gpui::Pixels>,
    light: bool,
) -> Option<AnyElement> {
    let (frost, wash) = window_art_floating_frost()?;
    Some(dark_frost(frost, wash, radii, light))
}

/// Whether [`art_window_glass_backdrop`] draws now.
pub(crate) fn art_window_glass_ready() -> bool {
    window_art_floating_frost().is_some()
}

/// The frosted artwork filling the surface it is the first child of, lined up with the artwork,
/// under its dimming toward `wash`, black smoke (dark mode) and the work area colour.
fn dark_frost(
    frost: FrostedArt,
    wash: gpui::Hsla,
    radii: gpui::Corners<gpui::Pixels>,
    light: bool,
) -> AnyElement {
    let base = crate::app::helpers::workspace_background_color().opacity(1.0);
    let smoke = gpui::black().opacity(if light { 0.0 } else { 0.6 });
    let tint = base.opacity(0.6);
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let whole = gpui::Bounds {
                origin: gpui::point(gpui::px(0.0), gpui::px(0.0)),
                size: window.viewport_size(),
            };
            let placed = ObjectFit::Cover.get_bounds(whole, frost.image.size(0));
            let _ = window.paint_image(bounds, placed, radii, frost.image.clone(), 0, false);
            for fill in [wash.opacity(frost.dim), smoke, tint] {
                window.paint_quad(gpui::fill(bounds, fill).corner_radii(radii));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// The artwork's bytes from gxserver, which downloads it the first time (server/src/theme/art.rs):
/// on the desktop the file it keeps, in the browser the bytes in its answer. Your image is the
/// picture gxserver keeps for the appearance `light` names.
async fn fetch_artwork(id: &'static str, light: bool) -> Option<Vec<u8>> {
    fetch_artwork_with(id, light, None).await
}

pub(crate) async fn fetch_artwork_with(
    id: &'static str,
    light: bool,
    background: Option<&gpui::BackgroundExecutor>,
) -> Option<Vec<u8>> {
    let inline = cfg!(ghostex_web);
    let answer = crate::app::gx_store::gx_rpc(
        None,
        "/api/theme",
        serde_json::json!({ "op": "art", "id": id, "light": light, "inline": inline }),
    )
    .await
    .ok()?;
    if inline {
        let _ = background;
        use base64::Engine as _;
        return base64::engine::general_purpose::STANDARD
            .decode(answer.get("bytesBase64")?.as_str()?)
            .ok();
    }
    #[cfg(not(ghostex_web))]
    {
        let path = answer.get("path")?.as_str()?.to_string();
        if let Some(background) = background {
            return background
                .spawn(async move { std::fs::read(path).ok() })
                .await;
        }
        return std::fs::read(path).ok();
    }
    #[allow(unreachable_code)]
    None
}

/// The setup window's picture of the backdrop the settings in `object` give the `light` or dark
/// appearance (`art_style_preview` with gxserver's artwork), for its Appearance card's Window art
/// tiles and its Native Chat preview.
#[cfg(not(ghostex_web))]
pub(crate) fn window_art_style_preview(
    object: &serde_json::Map<String, serde_json::Value>,
    light: bool,
    cx: &mut App,
) -> Option<super::window_art_style::ArtStylePreview> {
    super::window_art_style::art_style_preview(object, light, fetch_artwork, cx)
}

/// The finished artwork for `key`, else (unless `key` could not be had) the one on screen, which
/// stays there while `key` is being made.
fn on_screen(decoded: &Decoded, key: ArtKey) -> Option<&ReadyArt> {
    let find = |key: ArtKey| decoded.ready.iter().find(|ready| ready.key == key);
    find(key).or_else(|| {
        if decoded.failed == Some(key) {
            None
        } else {
            decoded.shown.and_then(find)
        }
    })
}

/// The artwork to draw for `choice`: its finished artwork when kept; else the artwork already on
/// screen while this one is made (that starts here, one at a time, and every window redraws when it
/// is ready), or `None` while the window is solid or when it could not be had.
fn artwork_image(choice: ArtChoice, cx: &mut App) -> Option<(Arc<RenderImage>, bool)> {
    let key = choice.key();
    let mut decoded = DECODED.lock().ok()?;
    if let Some(at) = decoded.ready.iter().position(|ready| ready.key == key) {
        if at + 1 != decoded.ready.len() {
            let ready = decoded.ready.remove(at);
            decoded.ready.push(ready);
        }
        decoded.shown = Some(key);
        return decoded
            .ready
            .last()
            .map(|ready| (ready.image.clone(), ready.solid));
    }
    if decoded.failed == Some(key) {
        return None;
    }
    let file = art_source_key(key);
    let start = !decoded
        .pending
        .iter()
        .any(|pending| art_source_key(*pending) == file);
    if start {
        decoded.pending.push(key);
        decoded.failed = None;
    }
    let showing = on_screen(&decoded, key).map(|ready| (ready.image.clone(), ready.solid));
    drop(decoded);
    if start {
        make_artwork(choice, cx);
    }
    showing
}

/// The artwork file for `choice`: kept in memory, else from gxserver (`fetch_artwork_with`).
async fn artwork_file(
    choice: ArtChoice,
    background: &gpui::BackgroundExecutor,
) -> Option<Arc<Vec<u8>>> {
    let key = source_key(choice);
    if let Ok(mut files) = ART_FILES.lock()
        && let Some(at) = files.iter().position(|(kept, _)| *kept == key)
    {
        let file = files.remove(at);
        let bytes = file.1.clone();
        files.push(file);
        return Some(bytes);
    }
    let bytes = Arc::new(fetch_artwork_with(choice.id, choice.light, Some(background)).await?);
    if let Ok(mut files) = ART_FILES.lock() {
        files.retain(|(kept, _)| *kept != key);
        files.push((key, bytes.clone()));
        let over = files.len().saturating_sub(ART_FILES_KEEP);
        files.drain(..over);
    }
    Some(bytes)
}

/// Makes the artwork `choice` asks for off the main thread: decodes its file (unless it is the
/// artwork in use, already decoded), then blurs and draws it in its style.
fn make_artwork(choice: ArtChoice, cx: &mut App) {
    let key = choice.key();
    let file_key = source_key(choice);
    let yours = choice.id == ghostex_settings_catalog::YOUR_IMAGE_ART_ID;
    let background = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let kept = ART_SOURCE.lock().ok().and_then(|source| {
            source
                .as_ref()
                .filter(|(kept, _)| *kept == file_key)
                .map(|(_, source)| {
                    ART_SOURCE_GEN.fetch_add(1, Ordering::Relaxed);
                    source.clone()
                })
        });
        let mut file_read = false;
        let source = match kept {
            Some(source) => Some(source),
            None => match artwork_file(choice, &background).await {
                Some(bytes) => {
                    file_read = true;
                    let source = background
                        .spawn(async move { decode_artwork_rgba(&bytes, yours).map(Arc::new) })
                        .await;
                    if let (Some(source), Ok(mut kept)) = (&source, ART_SOURCE.lock()) {
                        ART_SOURCE_GEN.fetch_add(1, Ordering::Relaxed);
                        *kept = Some((file_key, source.clone()));
                    }
                    source
                }
                None => None,
            },
        };
        // A file that is there but can't be drawn stays that way; one that could not be had may come.
        let missing = source.is_none() && !file_read;
        let result = match source {
            Some(source) => {
                background
                    .spawn(async move {
                        decode_artwork(&source, choice.blur, choice.tone, choice.light)
                    })
                    .await
            }
            None => None,
        };
        let _ = cx.update(|cx| {
            keep_artwork(key, result, cx);
            if missing {
                retry_artwork_later(key, cx);
            } else {
                ART_MISSES.store(0, Ordering::Relaxed);
            }
        });
    })
    .detach();
}

/// How long to wait before the artwork's file is asked for again, after `misses` tries that did not
/// get it: 1 second, doubling up to 5 minutes.
fn art_retry_wait(misses: u32) -> Duration {
    Duration::from_secs(1_u64 << misses.saturating_sub(1).min(9)).min(Duration::from_secs(300))
}

/// Asks for the artwork `key` again later while it is still the chosen one.
///
/// CDXC:Theming 2026-12-26 WHY:
/// User, of a flat grey Live page on an art theme: "this live page i saw has no effect from the app's background please fix". After an install gxserver came up 23 s after the app, past the 20 s a call waits for it (`GXSERVER_BACKGROUND_RESTART_WAIT`), so the one request for the artwork's file failed, and an artwork that failed was not asked for again until the theme changed: the window stayed solid and every Live page flat for the rest of the run. The file is asked for again until it comes (gxserver up, or the computer online).
fn retry_artwork_later(key: ArtKey, cx: &mut App) {
    let misses = ART_MISSES.fetch_add(1, Ordering::Relaxed) + 1;
    let retry = ART_RETRY.fetch_add(1, Ordering::Relaxed) + 1;
    let timer = cx.background_executor().timer(art_retry_wait(misses));
    cx.spawn(async move |cx| {
        timer.await;
        if ART_RETRY.load(Ordering::Relaxed) != retry {
            return;
        }
        match DECODED.lock() {
            Ok(mut decoded) if decoded.failed == Some(key) => decoded.failed = None,
            _ => return,
        }
        // The next frame of a window with the artwork starts it.
        let _ = cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// Keeps the artwork made for `key` (or notes that it could not be had), drops the least recently
/// drawn one past [`ART_KEEP`], fades it in when it appears where the window was solid, and redraws
/// every window, which also starts the artwork asked for meanwhile.
fn keep_artwork(key: ArtKey, result: Option<DecodedArtwork>, cx: &mut App) {
    let current = WINDOW_ART
        .lock()
        .ok()
        .and_then(|art| art.map(|art| art.key()));
    let had_result = result.is_some();
    let (evicted, fade, preview_image) = {
        let Ok(mut decoded) = DECODED.lock() else {
            return;
        };
        decoded.pending.retain(|pending| *pending != key);
        match result {
            None => {
                // Offline or refused: the window stays solid in the theme's colour.
                decoded.failed = Some(key);
                (Vec::new(), false, None)
            }
            Some((image, frosted, solid)) => {
                let preview_image = (current == Some(key)).then(|| image.clone());
                let entry = ReadyArt {
                    key,
                    image,
                    frosted,
                    solid,
                };
                let fade = decoded.shown.is_none() && current == Some(key);
                decoded.ready.retain(|ready| ready.key != key);
                decoded.ready.push(entry);
                let mut evicted = Vec::new();
                while decoded.ready.len() > ART_KEEP {
                    let shown = decoded.shown;
                    let Some(at) = decoded.ready.iter().position(|ready| {
                        Some(ready.key) != shown && Some(ready.key) != current && ready.key != key
                    }) else {
                        break;
                    };
                    evicted.push(decoded.ready.remove(at));
                }
                (evicted, fade, preview_image)
            }
        }
    };
    #[cfg(not(ghostex_web))]
    if let Some(image) = preview_image {
        warm_art_preview(key, image, cx);
    }
    #[cfg(ghostex_web)]
    let _ = preview_image;
    for old in evicted {
        cx.drop_image(old.image, None);
        if let Some(frosted) = old.frosted {
            cx.drop_image(frosted, None);
        }
    }
    if had_result {
        let source_gen = ART_SOURCE_GEN.fetch_add(1, Ordering::Relaxed) + 1;
        let timer = cx.background_executor().timer(ART_SOURCE_IDLE_TTL);
        cx.spawn(async move |_| {
            timer.await;
            if ART_SOURCE_GEN.load(Ordering::Relaxed) == source_gen
                && let Ok(mut source) = ART_SOURCE.lock()
            {
                *source = None;
            }
        })
        .detach();
    }
    if fade && !crate::app::helpers::gpui_macos_reduce_motion_enabled() {
        let number = ART_FADE_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
        ART_FADE.store(number, Ordering::Relaxed);
        let timer = cx
            .background_executor()
            .timer(ART_FADE_IN + Duration::from_millis(250));
        cx.spawn(async move |_| {
            timer.await;
            let _ = ART_FADE.compare_exchange(number, 0, Ordering::Relaxed, Ordering::Relaxed);
        })
        .detach();
    }
    cx.refresh_windows();
}

/// Encodes the Live page preview JPEG off the UI thread and immediately pre-warms its softened
/// copy so opening a Live page never encodes, blurs or decodes the artwork on the UI thread.
#[cfg(not(ghostex_web))]
fn warm_art_preview(key: ArtKey, image: Arc<RenderImage>, cx: &mut App) {
    let Ok(mut previews) = ART_PREVIEW.lock() else {
        return;
    };
    if previews.made.as_ref().is_some_and(|made| made.0 == key) || previews.making == Some(key) {
        return;
    }
    previews.making = Some(key);
    drop(previews);
    let base = key.3.base;
    // One copy for each display's width: the window that asks may be on any of them.
    let mut widths: Vec<f32> = Vec::new();
    for display in cx.displays() {
        let width = f32::from(display.bounds().size.width);
        if !widths.contains(&width) {
            widths.push(width);
        }
    }
    let job = cx
        .background_executor()
        .spawn(async move { encode_art_preview(&image, base) });
    cx.spawn(async move |cx| {
        let made = job.await;
        let warmed_jpeg = if let Ok(mut previews) = ART_PREVIEW.lock() {
            if previews.making == Some(key) {
                previews.making = None;
            }
            if let Some((jpeg, size)) = made {
                let jpeg = Arc::new(jpeg);
                let copy = Arc::clone(&jpeg);
                previews.made = Some((key, jpeg, size));
                Some(copy)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(jpeg) = warmed_jpeg {
            let _ = cx.update(|cx| {
                for width in widths {
                    crate::app::window::visual_page_modal::warm_page_glass_picture(
                        Arc::clone(&jpeg),
                        width,
                        cx,
                    );
                }
            });
        }
    })
    .detach();
}

/// The active artwork's JPEG preview, aspect size, dimming and appearance, for the floating Live
/// page window (`visual_page_modal/glass.rs`, which asks every second while it is open). Starts
/// making the artwork and its preview off the main thread if not ready yet, never blocking the UI
/// thread with JPEG encoding. An earlier artwork's preview is never handed out for this one: it
/// would come under this one's dimming and be swapped a moment later.
#[cfg(not(ghostex_web))]
pub(crate) fn window_art_snapshot(cx: &mut App) -> WindowArtPreview {
    let choice = WINDOW_ART.lock().ok().and_then(|art| *art);
    let Some(choice) = choice.filter(|_| window_art_active()) else {
        return WindowArtPreview::None;
    };
    let key = choice.key();
    // Starts the artwork when it is not kept.
    let _ = artwork_image(choice, cx);
    let image = {
        let Ok(decoded) = DECODED.lock() else {
            return WindowArtPreview::Making;
        };
        if decoded.failed == Some(key) {
            return WindowArtPreview::None;
        }
        match decoded.ready.iter().find(|ready| ready.key == key) {
            Some(ready) => ready.image.clone(),
            None => return WindowArtPreview::Making,
        }
    };
    if let Ok(previews) = ART_PREVIEW.lock()
        && let Some((_, jpeg, (width, height))) =
            previews.made.as_ref().filter(|made| made.0 == key)
    {
        return WindowArtPreview::Ready(WindowArtSnapshot {
            jpeg: Arc::clone(jpeg),
            size: gpui::size(gpui::px(*width as f32), gpui::px(*height as f32)),
            dim: f32::from(choice.dim) / 100.0,
            light: choice.light,
        });
    }
    warm_art_preview(key, image, cx);
    WindowArtPreview::Making
}

/// Frees the kept artworks, the decoded picture and the Live page preview once no artwork shows
/// (the files stay, so turning art back on asks gxserver for nothing).
fn forget_artworks(cx: &mut App) {
    let ready = match DECODED.lock() {
        Ok(mut decoded) if !decoded.ready.is_empty() => std::mem::take(&mut decoded.ready),
        _ => return,
    };
    for old in ready {
        cx.drop_image(old.image, None);
        if let Some(frosted) = old.frosted {
            cx.drop_image(frosted, None);
        }
    }
    if let Ok(mut source) = ART_SOURCE.lock() {
        *source = None;
    }
    #[cfg(not(ghostex_web))]
    if let Ok(mut previews) = ART_PREVIEW.lock() {
        previews.made = None;
    }
}

/// The window's bottom layer while an artwork shows: the theme's own colour, the artwork covering
/// the window (centred, cropped to fill; fading in when it appears where the window was solid,
/// `keep_artwork`), and the dimming over
/// it (black in dark mode and white in light mode for a Picture, the theme's own colour for ASCII
/// and Dither, so only the characters or dots fade). Put it first in a window's root (`relative`),
/// under everything else.
pub(crate) fn window_art_backdrop(cx: &mut App) -> Option<AnyElement> {
    if !window_art_active() {
        forget_artworks(cx);
        return None;
    }
    let choice = (*WINDOW_ART.lock().ok()?)?;
    let image = artwork_image(choice, cx);
    let base = crate::app::helpers::workspace_background_color().opacity(1.0);
    // A picture dims under black (dark mode) or white (light mode); an ASCII or Dither artwork
    // dims toward the theme's own colour, so the window around the characters or dots stays it.
    let wash = match choice.tone.style {
        ArtStyle::Picture if choice.light => gpui::white(),
        ArtStyle::Picture => gpui::black(),
        ArtStyle::Ascii | ArtStyle::Dither => base,
    };
    let fade = ART_FADE.load(Ordering::Relaxed);
    let dim = f32::from(choice.dim) / 100.0;
    // CDXC:Theming 2026-12-27 WHY: a solid artwork under a wash of `dim` is the same picture as the
    // artwork at the rest of its strength over the wash's colour, which leaves out the theme's colour
    // under it. Each of these layers is as large as the window, and a graphics card at rest needs
    // two milliseconds for one: with four of them the first 200 ms of any scroll stuttered.
    if let Some((image, true)) = &image
        && fade == 0
    {
        return Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .overflow_hidden()
                .bg(wash.opacity(1.0))
                .child(
                    img(image.clone())
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .opacity(1.0 - dim),
                )
                .into_any_element(),
        );
    }
    let picture = image.map(|(image, _)| {
        let picture = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(
                img(image)
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(wash.opacity(dim)),
            );
        if fade == 0 {
            picture.into_any_element()
        } else {
            // Keyed by the fade, not the artwork, so a change made while it runs neither restarts
            // it nor fades the next artwork in.
            picture
                .with_animation(
                    gpui::ElementId::Name(format!("window-art-fade-{fade}").into()),
                    Animation::new(ART_FADE_IN),
                    |picture, delta| picture.opacity(delta),
                )
                .into_any_element()
        }
    });
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_hidden()
            .bg(base)
            .children(picture)
            .into_any_element(),
    )
}
