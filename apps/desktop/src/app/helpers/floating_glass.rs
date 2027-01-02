//! The backdrop the pieces that float inside a window (menus, tooltips, the chat's floating
//! buttons, the Docs bars) draw behind themselves over an art theme: the theme's artwork, blurred,
//! lined up with the artwork around it, under the piece's own colour. Without an artwork they keep
//! their own solid colour.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User, of the menus, tooltips and dialogs drawn as windows of their own to look see-through: "in terms of transparency im fine if we jus show the art blurred in the bg of those modals/tooltips instead of showing them as separte windows". On the floating-windows survey page the user picked "blurred art" (Q228: floating pieces inside the window show the theme's blurred artwork behind them, the solid menu colour without an artwork), "picture" (Q229: a web page a piece covers is hidden behind a recent picture of it) and "inside" (Q230: a menu that does not fit stays inside the window, flipped or shrunk). Phase 1 moves the pieces that were windows only for glass (the sidebar's menus and usage strip, every tooltip, the terminal bar's menu, the board card and Notifications menus, Quick Access's pickers, dropdowns in dialogs, the chat's scroll pill and ↓ button, the Docs bars and note box) into their window on every platform. Supersedes the frosted-window rules of CDXC:Theming 2026-09-25 and 2026-09-27 (window/frosted_host.rs) for those pieces. With window transparency on and no artwork (Desktop and windows, Wallpaper only or Custom image behind the glass) a piece inside the window cannot show what is behind the window through the app's own content, so it takes its solid colour.
//! SEE-ALSO: app/helpers/window_art.rs (`window_art_floating_frost`, `frost_artwork`), app/window/frosted_host.rs (`frosted_hosting_active`), .dependencies/gpui-component/crates/component/src/tooltip.rs (`set_tooltip_backdrop`).

use gpui::{
    AnyElement, Bounds, Corners, Hsla, IntoElement as _, ObjectFit, ParentElement as _, Pixels,
    Point, RenderImage, Rgba, Size, Styled as _, Window, point, size,
};
use std::sync::Arc;

/// How much of the piece's own colour covers the frosted artwork: enough that text on it reads as
/// clearly as on the sidebar's tooltip, while the artwork's colours still show through.
const FLOATING_TINT_DARK: f32 = 0.74;
const FLOATING_TINT_LIGHT: f32 = 0.92;

/// Whether pieces floating inside `window` draw over the frosted artwork now: an art theme shows
/// and `window` is one that paints it (a workspace window and the windows that draw part of one).
pub(crate) fn floating_glass_active(window: &Window) -> bool {
    super::window_art_active() && super::window_glass_active_in(window)
}

/// The backdrop for a piece floating inside a workspace window, rounded by `radii`, under `fill`
/// (the piece's own colour, drawn at [`FLOATING_TINT_DARK`] or [`FLOATING_TINT_LIGHT`]): the
/// frosted artwork placed where the artwork itself is drawn, the window's own dimming of it, then
/// the tint. `None`
/// without an artwork or before it loads; the piece then paints `fill` itself. Put it first in the
/// piece (`relative`) and give the piece no fill of its own while it shows. Pieces inside a dialog's
/// window, which does not paint the artwork, never ask for it.
pub(crate) fn floating_glass_backdrop(
    radii: Corners<Pixels>,
    fill: Hsla,
    light: bool,
) -> Option<AnyElement> {
    floating_glass_backdrop_over(None, radii, fill, light)
}

/// [`floating_glass_backdrop`] for a piece in a window of its own laid over the main one: `main` is
/// the main window in this window's coordinates, so the artwork lines up with the one around it.
/// `None` for a piece inside the window that paints the artwork.
pub(crate) fn floating_glass_backdrop_over(
    main: Option<gpui::Bounds<Pixels>>,
    radii: Corners<Pixels>,
    fill: Hsla,
    light: bool,
) -> Option<AnyElement> {
    let (frost, wash) = super::window_art_floating_frost()?;
    let tint = fill.opacity(if light {
        FLOATING_TINT_LIGHT
    } else {
        FLOATING_TINT_DARK
    });
    Some(frost_under(
        radii,
        frost.image,
        vec![wash.opacity(frost.dim), tint],
        main,
    ))
}

/// What a menu's own window has behind its card on macOS (`glass_behind_window`): the frosted
/// artwork, prepared for the card's see-through fill (`frosted_menu_fill`) that comes on top.
#[cfg(all(target_os = "macos", not(ghostex_web)))]
pub(crate) struct MenuArtwork {
    pub(crate) image: Arc<RenderImage>,
    /// The artwork's dimming.
    wash: Rgba,
    /// The menu colour, which also stands in where a menu hangs over its window's edge.
    pub(crate) base: Rgba,
    /// How far each pixel goes toward `base`; below zero, away from it.
    toward_base: f32,
}

#[cfg(all(target_os = "macos", not(ghostex_web)))]
impl MenuArtwork {
    /// `None` without an artwork or before it loads.
    ///
    /// The menus the user picked from (CDXC:Theming 2026-12-28 on `glass_behind_window`) had their
    /// own fill at the floating pieces' tint, so half of the artwork showed in dark mode. The fill
    /// alone covers more than that, so the artwork behind it is that much stronger.
    pub(crate) fn on_screen() -> Option<Self> {
        let (frost, wash) = super::window_art_floating_frost()?;
        let tint = if super::chrome_uses_light_appearance() {
            FLOATING_TINT_LIGHT
        } else {
            FLOATING_TINT_DARK
        };
        let fill = super::frosted_menu_alpha();
        Some(Self {
            image: frost.image,
            wash: wash.opacity(frost.dim).into(),
            base: super::titlebar_popup_menu_background().opacity(1.0).into(),
            toward_base: 1.0 - (1.0 - fill * tint) / (1.0 - fill).max(0.01),
        })
    }

    /// Tells one artwork, dimming and colour from another.
    pub(crate) fn key(&self) -> u64 {
        use std::hash::{Hash as _, Hasher as _};
        let mut key = std::hash::DefaultHasher::new();
        self.image.id.hash(&mut key);
        let colors = [self.wash, self.base].map(|c| [c.r, c.g, c.b, c.a].map(f32::to_bits));
        (colors, self.toward_base.to_bits()).hash(&mut key);
        key.finish()
    }

    /// The prepared pixels, blue first, opaque.
    pub(crate) fn pixels(&self) -> Option<Vec<u8>> {
        let table = |wash: f32, base: f32| -> [u8; 256] {
            std::array::from_fn(|value| {
                let dimmed = value as f32 / 255.0 * (1.0 - self.wash.a) + wash * self.wash.a;
                let shown = dimmed + (base - dimmed) * self.toward_base;
                (shown * 255.0).round().clamp(0.0, 255.0) as u8
            })
        };
        let tables = [
            table(self.wash.b, self.base.b),
            table(self.wash.g, self.base.g),
            table(self.wash.r, self.base.r),
        ];
        let mut pixels = self.image.as_bytes(0)?.to_vec();
        for pixel in pixels.chunks_exact_mut(4) {
            for (channel, table) in pixel.iter_mut().zip(&tables) {
                *channel = table[usize::from(*channel)];
            }
            pixel[3] = 255;
        }
        Some(pixels)
    }
}

/// The backdrop of a menu in a small window of its own (the chat's menus and pickers): the first
/// child of the card, over the card's own solid colour. In the app that window has its glass behind
/// the card (`glass_behind_window`), so there is none.
///
/// CDXC:WebGpui 2026-12-25 DECISION:
/// User picked, of a menu in the browser with the chat's words shining through it: "The same as in the app. The blurred picture on themes with a picture, a solid menu on the others." A page cannot blur what is under such a menu, so the menu paints the theme's blurred artwork itself, lined up with the page's ([`artwork_place`]), and without an artwork its card stays solid (`ChatAppearance::menu_surface`).
pub(crate) fn popup_window_backdrop(
    radii: Corners<Pixels>,
    fill: Hsla,
    light: bool,
) -> Option<AnyElement> {
    if cfg!(ghostex_web) {
        floating_glass_backdrop(radii, fill, light)
    } else {
        None
    }
}

/// Where the main window's artwork lies, in `window`'s own coordinates. In the app that is the
/// window itself, unless the caller knows better (`main` in [`floating_glass_backdrop_over`]). In
/// the browser every window is a canvas laid over the page, so it is the page around it.
fn artwork_place(window: &Window, cx: &gpui::App) -> Bounds<Pixels> {
    let own = Bounds {
        origin: point(gpui::px(0.0), gpui::px(0.0)),
        size: window.viewport_size(),
    };
    if !cfg!(ghostex_web) {
        return own;
    }
    let Some(display) = window.display(cx) else {
        return own;
    };
    let at = window.bounds().origin;
    Bounds {
        origin: point(-at.x, -at.y),
        size: display.visible_bounds().size,
    }
}

/// The frosted artwork, placed where the artwork itself is drawn in the window, under `layers`
/// (bottom first), filling the piece it is the first child of.
fn frost_under(
    radii: Corners<Pixels>,
    image: std::sync::Arc<gpui::RenderImage>,
    layers: Vec<Hsla>,
    main: Option<gpui::Bounds<Pixels>>,
) -> AnyElement {
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let whole = main.unwrap_or_else(|| artwork_place(window, cx));
            let placed = ObjectFit::Cover.get_bounds(whole, image.size(0));
            let _ = window.paint_image(bounds, placed, radii, image.clone(), 0, false);
            for layer in &layers {
                window.paint_quad(gpui::fill(bounds, *layer).corner_radii(radii));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// The tint a Live page window lays over an artwork: the artwork's dimming wash (`dim` of black in
/// dark mode, white in light mode) and the work area's tint (`workspace` at `work_alpha`) as one
/// equivalent Source-Over layer. Keeping the dimming in the tint rather than baking it into the
/// picture also lets the reader flip a page's Dark / Light switch to the other appearance cleanly.
/// One definition for the Live page window (window/visual_page_modal/glass.rs) and for the pieces
/// inside the main window that take its look ([`live_page_glass_backdrop`]).
pub(crate) fn live_page_art_tint(workspace: Rgba, work_alpha: f32, dim: f32, light: bool) -> Rgba {
    let w = work_alpha.clamp(0.0, 1.0);
    let d = dim.clamp(0.0, 1.0);
    let alpha = 1.0 - (1.0 - w) * (1.0 - d);
    if alpha <= f32::EPSILON {
        return Rgba {
            r: workspace.r,
            g: workspace.g,
            b: workspace.b,
            a: 0.0,
        };
    }
    let wash = if light { 1.0 } else { 0.0 };
    let dim_weight = (1.0 - w) * d;
    Rgba {
        r: (workspace.r * w + wash * dim_weight) / alpha,
        g: (workspace.g * w + wash * dim_weight) / alpha,
        b: (workspace.b * w + wash * dim_weight) / alpha,
        a: alpha,
    }
}

/// The darkest and the brightest a softened picture gets, from 0 to 1, but for the last twentieth of
/// it at either end: what text on it has to stand out from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PictureRange {
    darkest: f32,
    brightest: f32,
}

impl PictureRange {
    /// Of `pixels`, four bytes each in the order GPUI paints them (blue first).
    pub(crate) fn of(pixels: &[u8]) -> Option<Self> {
        let mut counts = [0_u32; 256];
        let mut all = 0_u32;
        for pixel in pixels.chunks_exact(4) {
            let level =
                u32::from(pixel[0]) * 29 + u32::from(pixel[1]) * 150 + u32::from(pixel[2]) * 77;
            counts[(level >> 8) as usize] += 1;
            all += 1;
        }
        let end = |mut levels: Box<dyn Iterator<Item = usize>>| {
            let mut seen = 0;
            levels.find(|level| {
                seen += counts[*level];
                seen * 20 > all
            })
        };
        Some(Self {
            darkest: end(Box::new(0..256))? as f32 / 255.0,
            brightest: end(Box::new((0..256).rev()))? as f32 / 255.0,
        })
    }

    /// Of a picture drawn again and again, looked through once.
    fn of_image(image: &Arc<RenderImage>) -> Option<Self> {
        static LAST: std::sync::Mutex<Vec<(gpui::ImageId, Option<PictureRange>)>> =
            std::sync::Mutex::new(Vec::new());
        let mut last = LAST.lock().ok()?;
        if let Some((_, range)) = last.iter().find(|(id, _)| *id == image.id) {
            return *range;
        }
        let range = image.as_bytes(0).and_then(Self::of);
        if last.len() >= 4 {
            last.remove(0);
        }
        last.push((image.id, range));
        range
    }
}

/// The tint over the softened picture behind a Live page, from `tint`, the one that covers the
/// picture behind the chat as well.
///
/// CDXC:LivePages 2027-01-01 DECISION:
/// User: "the live page bg in the app itself is sort of ok now but needs a bit more to show the image behind the app". From drawn steps they picked "A bit more" (Q4175; a third of the picture in dark, half in light) with the note "issue is i think it's dimmed too much now vs the original?". So a page shows a little more than that step: about 42% of an art theme's picture in dark and 60% in light, where the chat's own tint leaves 13% and 28%. The chat itself keeps its tint. A theme that covers its picture more keeps a page darker too, and one that covers it fully still does.
/// Small grey text must stay readable (about 4.5 to 1) over the brightest part of the picture in dark and the darkest in light, so a picture that is very bright or very dark there is covered more, up to `tint`.
/// SEE-ALSO: `--gx-muted` under `data-gx-glass` in server/src/visual_pages/theme.rs, pageArtBackdrop.ts in the phone app.
pub(crate) fn live_page_tint(tint: Rgba, light: bool, picture: Option<PictureRange>) -> Rgba {
    /// The brightest a dark page may get under its small grey text, and the darkest a light one.
    const DARK_MOST: f32 = 0.253;
    const LIGHT_LEAST: f32 = 0.737;
    // Nothing says how bright the picture is, or the theme shows none of it.
    let Some(picture) = picture.filter(|_| tint.a < 0.995) else {
        return tint;
    };
    let own = tint.r * 0.299 + tint.g * 0.587 + tint.b * 0.114;
    let (wanted, readable) = if light {
        let over = (LIGHT_LEAST - picture.darkest) / (own - picture.darkest).max(f32::EPSILON);
        ((tint.a * 0.56).max(0.40), over)
    } else {
        let over = (picture.brightest - DARK_MOST) / (picture.brightest - own).max(f32::EPSILON);
        ((tint.a * 0.67).max(0.58), over)
    };
    Rgba {
        a: wanted.max(readable).min(tint.a),
        ..tint
    }
}

/// The tint where the app's own words stand on that picture, beside a Live page (Catch up's list and
/// buttons, a helper's card): `page`'s, as long as the theme's grey text reads well on it, else
/// darker or paler up to `chat`'s, which the same words have in the chat.
///
/// CDXC:LivePages 2027-01-02 WHY:
/// A Live page brings its own strong text. The app's words take the theme's colours, and in light mode over Hillside Farm its grey text fell to 1.7 to 1 under the page's thinner tint.
pub(crate) fn words_tint(
    page: Rgba,
    chat: Rgba,
    light: bool,
    picture: Option<PictureRange>,
) -> Rgba {
    const READS_WELL: f32 = 4.5;
    const STEPS: u8 = 16;
    let Some(picture) = picture else {
        return chat;
    };
    let words =
        crate::app::native_chat::appearance::ChatAppearance::current(&serde_json::Value::Null)
            .muted;
    let words = Rgba::from(words);
    let worst = if light {
        picture.darkest
    } else {
        picture.brightest
    };
    (0..STEPS)
        .map(|step| Rgba {
            a: page.a + (chat.a - page.a) * f32::from(step) / f32::from(STEPS),
            ..chat
        })
        .find(|tint| {
            let behind = |part: f32| part * tint.a + worst * (1.0 - tint.a);
            let behind = Rgba {
                r: behind(tint.r),
                g: behind(tint.g),
                b: behind(tint.b),
                a: 1.0,
            };
            crate::app::window::native_modal_kit::contrast_between(words, behind) >= READS_WELL
        })
        .unwrap_or(chat)
}

/// CDXC:SessionChat 2026-11-30 DECISION:
/// User, of the window that shows an Antigravity helper's work (a flat grey panel over the artwork): "I don't like the background here looking like this. Please fix it. It should be like a blurred background, like we have for the live pages exactly. Also, the settings have a better background than this. This one is a very bad-contrast background." A panel inside the main window that should read like a Live page window takes this: the blurred artwork, lined up with the artwork around it, under the tint a Live page window lays over it ([`live_page_art_tint`]: the artwork's dimming and the work area's own tint). `None` without an artwork or before it loads; the panel then keeps its own fill.
/// WHY: the Live page window softens the artwork itself for its own window (a CPU blur of a JPEG, desktop only); a piece inside the window uses the frosted copy every floating piece already draws ([`floating_glass_backdrop`]), which the web build has too, so the two differ only in how soft the picture is.
pub(crate) fn live_page_glass_backdrop(radii: Corners<Pixels>, light: bool) -> Option<AnyElement> {
    let (frost, _) = super::window_art_floating_frost()?;
    let column = super::workspace_column_background();
    let tint = live_page_art_tint(Rgba::from(column.opacity(1.0)), column.a, frost.dim, light);
    let picture = PictureRange::of_image(&frost.image);
    let tint = words_tint(live_page_tint(tint, light, picture), tint, light, picture);
    Some(frost_under(
        radii,
        frost.image,
        vec![Hsla::from(tint)],
        None,
    ))
}

/// The Live page background for a place inside a window that shows Live pages itself (Catch up): the
/// softened picture behind the app's glass, where it lies in the window, and the tint over it. The
/// place paints it with [`LivePageGlass::under`] and hands the very same picture to its page
/// ([`PageBackdrop`]), so window, card and page read as one surface with no seam.
#[derive(Clone)]
pub(crate) struct LivePageGlass {
    pub(crate) image: Arc<RenderImage>,
    /// The same picture, as the page takes it.
    pub(crate) jpeg: Arc<Vec<u8>>,
    pub(crate) rect: Bounds<Pixels>,
    /// Over the picture behind the page.
    pub(crate) tint: Rgba,
    /// Over the picture behind the app's own words ([`words_tint`]).
    pub(crate) words: Rgba,
}

impl LivePageGlass {
    pub(crate) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.image, &other.image)
            && self.rect == other.rect
            && self.tint == other.tint
            && self.words == other.words
    }

    /// For the card a page fills, `shown` as far as the page is in it: it ends as the page's own
    /// background, so the two have no seam.
    pub(crate) fn behind_page(&self, shown: f32) -> Self {
        Self {
            words: Rgba {
                a: self.words.a + (self.tint.a - self.words.a) * shown.clamp(0.0, 1.0),
                ..self.words
            },
            ..self.clone()
        }
    }

    /// The backdrop as the first child of a `relative` piece, lined up with the window wherever the
    /// piece is, under the tint and `wash` (a card's own lighter layer). `shown` fades them as one:
    /// an opacity on the piece would thin the tint by itself and let the bare artwork shine through.
    pub(crate) fn under(&self, radii: Corners<Pixels>, wash: Hsla, shown: f32) -> AnyElement {
        let glass = self.clone();
        let mut layer = layer_over(wash, self.words);
        // Only a div hands its opacity on to what is painted in it.
        let shine = if shown >= 1.0 {
            1.0
        } else {
            shown * (1.0 - layer.a) / (1.0 - layer.a * shown)
        };
        layer.a *= shown;
        let picture = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                // Where the picture does not reach (a window hanging off its screen, the first frame
                // of a bigger window) or can't be drawn, the tint's own colour stands in: the tint
                // alone would let what is behind the piece show through, sharp.
                let solid = Rgba {
                    a: 1.0,
                    ..glass.tint
                };
                let covered = bounds.intersect(&glass.rect) == bounds;
                if !covered {
                    window.paint_quad(gpui::fill(bounds, solid).corner_radii(radii));
                }
                let painted =
                    window.paint_image(bounds, glass.rect, radii, glass.image.clone(), 0, false);
                if painted.is_err() && covered {
                    window.paint_quad(gpui::fill(bounds, solid).corner_radii(radii));
                }
            },
        )
        .size_full();
        let layer = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                window.paint_quad(gpui::fill(bounds, layer).corner_radii(radii));
            },
        )
        .size_full();
        gpui::div()
            .absolute()
            .inset_0()
            .child(
                gpui::div()
                    .absolute()
                    .inset_0()
                    .opacity(shine)
                    .child(picture),
            )
            .child(gpui::div().absolute().inset_0().child(layer))
            .into_any_element()
    }
}

/// `top` over `bottom` as one layer.
pub(crate) fn layer_over(top: Hsla, bottom: Rgba) -> Rgba {
    let top = Rgba::from(top);
    let a = top.a + bottom.a * (1.0 - top.a);
    if a <= f32::EPSILON {
        return Rgba { a: 0.0, ..bottom };
    }
    let mix = |t: f32, b: f32| (t * top.a + b * bottom.a * (1.0 - top.a)) / a;
    Rgba {
        r: mix(top.r, bottom.r),
        g: mix(top.g, bottom.g),
        b: mix(top.b, bottom.b),
        a,
    }
}

/// What a page shown at `area` of a window paints behind itself: its part of the window's picture
/// under one tint, or one flat colour while the theme has no picture. In the page's own pixels.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PageBackdrop {
    Picture {
        size: Size<Pixels>,
        at: Point<Pixels>,
        tint: Rgba,
    },
    Flat(Rgba),
}

impl PageBackdrop {
    /// `wash` is the layer of the card the page fills, over the picture or over `flat`.
    pub(crate) fn new(
        glass: Option<&LivePageGlass>,
        flat: Hsla,
        wash: Hsla,
        area: Point<Pixels>,
        zoom: f32,
    ) -> Self {
        match glass {
            Some(glass) => Self::Picture {
                size: size(glass.rect.size.width / zoom, glass.rect.size.height / zoom),
                at: point(
                    (glass.rect.origin.x - area.x) / zoom,
                    (glass.rect.origin.y - area.y) / zoom,
                ),
                tint: layer_over(wash, glass.tint),
            },
            None => Self::Flat(layer_over(wash, Rgba::from(flat))),
        }
    }
}

/// A picture for [`LivePageGlass`] from its pixels as GPUI holds them (BGRA), softened so nothing
/// finer than `blur` pixels of the `width` wide copy shows, with its JPEG.
#[cfg(ghostex_web)]
pub(crate) fn soft_page_picture(
    picture: &RenderImage,
    width: u32,
    blur: f32,
) -> Option<(Arc<RenderImage>, Arc<Vec<u8>>)> {
    let natural = picture.size(0);
    let (full_width, full_height) = (natural.width.0 as u32, natural.height.0 as u32);
    let bgra = image::RgbaImage::from_raw(full_width, full_height, picture.as_bytes(0)?.to_vec())?;
    let height = (full_height * width / full_width.max(1)).max(1);
    let small =
        image::imageops::resize(&bgra, width, height, image::imageops::FilterType::Triangle);
    let soft = image::imageops::fast_blur(&small, blur);
    let mut rgb = image::RgbImage::new(width, height);
    for (from, to) in soft.pixels().zip(rgb.pixels_mut()) {
        to.0 = [from.0[2], from.0[1], from.0[0]];
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 88)
        .encode_image(&rgb)
        .ok()?;
    Some((
        Arc::new(RenderImage::new(vec![image::Frame::new(soft)])),
        Arc::new(jpeg),
    ))
}

/// Gives every tooltip bubble drawn inside its window the floating backdrop: over an art theme the
/// bubble shows the blurred artwork under the tooltips' own colour (`tooltip_background`).
pub(crate) fn install_tooltip_backdrop(cx: &mut gpui::App) {
    gpui_component::tooltip::set_tooltip_backdrop(
        |radii, window, _| {
            let fill = super::tooltip_background(super::titlebar_popup_menu_background());
            if !floating_glass_active(window) {
                return None;
            }
            floating_glass_backdrop(radii, fill, super::chrome_uses_light_appearance())
        },
        cx,
    );
}
