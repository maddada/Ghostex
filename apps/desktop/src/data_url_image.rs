//! Images drawn from `data:` URLs (project icons, agent logos, favicons): the decoders, one
//! bounded cache, and how a small one is drawn sharp. Standalone, so the Settings preview binary (bin/native_modal_demo.rs) and the
//! web build (apps/gpui-web) compile the same code the app does.
use gpui::{
    App, Asset, Bounds, Canvas, Corners, DevicePixels, Image, ImageFormat, RenderImage,
    SvgRenderer, SvgSize, Window, canvas, point, px, size,
};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::Arc;

/// The most bytes one decoded image may hold.
pub(crate) const BROWSER_FAVICON_IMAGE_MAX_BYTES: usize = 64 * 1024;

#[derive(Default)]
struct ImageCache {
    images: HashMap<String, Arc<Image>>,
    order: VecDeque<String>,
    source_bytes: usize,
}

thread_local! {
    static IMAGES: RefCell<[ImageCache; 2]> = RefCell::default();
}

pub(crate) fn image(value: &str, monochrome: bool) -> Option<Arc<Image>> {
    let value = value.trim();
    if value.len() > 4 * 1024 * 1024 {
        return None;
    }
    // CDXC:Sidebar 2026-09-17 WHY:
    // Scroll and spinner frames reuse the same icon data; decoding and hashing new GPUI images on every row render wastes UI-thread time.
    // Bound retained source data and entries independently, including separate light-theme artwork.
    IMAGES.with_borrow_mut(|caches| {
        let cache = &mut caches[usize::from(monochrome)];
        if let Some(image) = cache.images.get(value) {
            return Some(image.clone());
        }
        let image = decode_image(value, monochrome)?;
        while cache.images.len() >= 128 || cache.source_bytes + value.len() > 4 * 1024 * 1024 {
            let oldest = cache.order.pop_front()?;
            cache.source_bytes -= oldest.len();
            cache.images.remove(&oldest);
        }
        cache.source_bytes += value.len();
        cache.order.push_back(value.to_owned());
        cache.images.insert(value.to_owned(), image.clone());
        Some(image)
    })
}

/// `image` drawn whole in the middle of its element (give it a size), sharp however small that is.
/// `inset` answers, for the window's scale, how many device pixels stay free on each side.
///
/// CDXC:Icons 2026-12-29 WHY:
/// gpui's `img` uploads a picture at its full size and has the graphics card shrink it, which mixes only the 4 nearest pixels. A 128px logo in a 16px row lost most of its pixels that way and looked blocky at 100% (issue #3190). So it is shrunk here to the device pixels it covers, and painted exactly on them.
pub(crate) fn sharp_picture(
    image: Arc<Image>,
    radius: f32,
    inset: impl Fn(f32) -> f32 + 'static,
) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            let scale = window.scale_factor();
            // The edges gpui gives a box drawn at these bounds.
            let edge = |at: gpui::Pixels| (f32::from(at) * scale - 0.5).ceil();
            let inset = inset(scale);
            let (left, right) = (edge(bounds.left()) + inset, edge(bounds.right()) - inset);
            let (top, bottom) = (edge(bounds.top()) + inset, edge(bounds.bottom()) - inset);
            let side = (right - left).min(bottom - top);
            if side < 1.0 {
                return;
            }
            let Some(picture) = shrunk_picture(image, side as u32, window, cx) else {
                return;
            };
            let (wide, high) = fitted(picture.size(0), side as u32);
            let x = left + ((right - left - wide as f32) / 2.0).floor();
            let y = top + ((bottom - top - high as f32) / 2.0).floor();
            let target = Bounds {
                origin: point(px(x / scale), px(y / scale)),
                size: size(px(wide as f32 / scale), px(high as f32 / scale)),
            };
            let _ = window.paint_image(target, target, Corners::all(px(radius)), picture, 0, false);
        },
    )
}

/// `source`'s shape, as large as fits in a square of `side`.
fn fitted(source: gpui::Size<DevicePixels>, side: u32) -> (u32, u32) {
    let (wide, high) = (source.width.0.max(1) as f32, source.height.0.max(1) as f32);
    let scale = side as f32 / wide.max(high);
    let fit = |length: f32| ((length * scale).round() as u32).clamp(1, side);
    (fit(wide), fit(high))
}

/// `image` at `side` device pixels. While a new size is being made (the sidebar was zoomed, the
/// window moved to another screen) the one before it, so the picture never blinks.
fn shrunk_picture(
    image: Arc<Image>,
    side: u32,
    window: &mut Window,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    thread_local! {
        static LAST: RefCell<HashMap<u64, Arc<RenderImage>>> = RefCell::default();
    }
    let id = image.id();
    match window.use_asset::<ShrunkPicture>(&(image, side), cx) {
        Some(ready) => {
            let ready = ready?;
            LAST.with_borrow_mut(|last| last.insert(id, ready.clone()));
            Some(ready)
        }
        None => LAST.with_borrow(|last| last.get(&id).cloned()),
    }
}

/// A picture shrunk off the UI thread, kept as gpui keeps the ones `img` decodes.
enum ShrunkPicture {}

impl Asset for ShrunkPicture {
    type Source = (Arc<Image>, u32);
    type Output = Option<Arc<RenderImage>>;

    fn load(
        (image, side): Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move {
            match image.format() {
                ImageFormat::Svg => drawn_svg(image.bytes(), side, &renderer),
                _ => shrink(image.to_image_data(renderer).ok()?, side),
            }
        }
    }
}

/// An SVG drawn several times larger and shrunk like a picture, which keeps thin lines clearer than
/// drawing it this small.
fn drawn_svg(bytes: &[u8], side: u32, renderer: &SvgRenderer) -> Option<Arc<RenderImage>> {
    let svg = renderer.parse_svg(bytes).ok()?;
    let large = side * 8;
    let at_width = |width: u32| {
        let width = DevicePixels(width as i32);
        let drawn = renderer.render_parsed(&svg, SvgSize::Size(size(width, width)));
        drawn.ok()
    };
    let mut drawn = at_width(large)?;
    if drawn.size(0).height.0 > large as i32 {
        drawn = at_width(fitted(drawn.size(0), large).0)?;
    }
    shrink(drawn, side)
}

/// A picture larger than `side` shrunk to it; a smaller one as it is.
fn shrink(picture: Arc<RenderImage>, side: u32) -> Option<Arc<RenderImage>> {
    let source = picture.size(0);
    let (wide, high) = fitted(source, side);
    if source.width.0 <= wide as i32 && source.height.0 <= high as i32 {
        return Some(picture);
    }
    let mut pixels = image::RgbaImage::from_raw(
        source.width.0 as u32,
        source.height.0 as u32,
        picture.as_bytes(0)?.to_vec(),
    )?;
    // Colours are weighed by how solid they are, or the hidden colour of see-through pixels
    // leaves a dark edge around a logo.
    for pixel in pixels.pixels_mut() {
        let [a, b, c, alpha] = pixel.0;
        let weigh = |color: u8| ((u32::from(color) * u32::from(alpha) + 127) / 255) as u8;
        pixel.0 = [weigh(a), weigh(b), weigh(c), alpha];
    }
    let filter = image::imageops::FilterType::Lanczos3;
    let mut small = image::imageops::resize(&pixels, wide, high, filter);
    for pixel in small.pixels_mut() {
        let [a, b, c, alpha] = pixel.0;
        let solid = u32::from(alpha.max(1));
        let full = |color: u8| ((u32::from(color) * 255 + solid / 2) / solid).min(255) as u8;
        pixel.0 = [full(a), full(b), full(c), alpha];
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(small)])))
}

fn decode_image(value: &str, monochrome: bool) -> Option<Arc<Image>> {
    let (metadata, payload) = value.strip_prefix("data:")?.split_once(',')?;
    let (format, encoded) = if metadata.split(';').next()? == "image/svg+xml" {
        (
            ImageFormat::Svg,
            metadata
                .split(';')
                .any(|part| part.eq_ignore_ascii_case("base64")),
        )
    } else {
        browser_favicon_data_url_metadata(metadata)?
    };
    let bytes = browser_favicon_percent_decode(payload, 4 * 1024 * 1024)?;
    let bytes = if encoded {
        browser_favicon_decode_base64(&bytes)?
    } else {
        bytes
    };
    if bytes.is_empty() {
        return None;
    }
    let bytes = if monochrome && format == ImageFormat::Svg {
        let mut svg = String::from_utf8(bytes).ok()?;
        let start = svg.find("<svg")?;
        let content = start + svg[start..].find('>')? + 1;
        let end = svg.rfind("</svg>")?;
        svg.insert_str(end, "</g>");
        svg.insert_str(content, r##"<defs><filter id="native-sidebar-monochrome" color-interpolation-filters="sRGB"><feColorMatrix type="matrix" values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1 0"/></filter></defs><g filter="url(#native-sidebar-monochrome)">"##);
        svg.into_bytes()
    } else {
        bytes
    };
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

pub(crate) fn browser_favicon_data_url_metadata(metadata: &str) -> Option<(ImageFormat, bool)> {
    let mut parts = metadata.split(';');
    let mime_type = parts.next()?.trim();
    let format = browser_favicon_image_format_for_mime(mime_type)?;
    let is_base64 = parts.any(|part| part.trim().eq_ignore_ascii_case("base64"));
    Some((format, is_base64))
}

pub(crate) fn browser_favicon_image_format_for_mime(mime_type: &str) -> Option<ImageFormat> {
    match mime_type.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" | "image/jpg" => Some(ImageFormat::Jpeg),
        "image/webp" => Some(ImageFormat::Webp),
        "image/gif" => Some(ImageFormat::Gif),
        "image/bmp" => Some(ImageFormat::Bmp),
        "image/ico" | "image/x-icon" | "image/vnd.microsoft.icon" => Some(ImageFormat::Ico),
        _ => None,
    }
}

pub(crate) fn browser_favicon_percent_decode(value: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len().min(max_bytes));
    let mut index = 0;
    while index < bytes.len() {
        if decoded.len() >= max_bytes {
            return None;
        }
        let byte = bytes[index];
        if byte == b'%' {
            let high = *bytes.get(index + 1)?;
            let low = *bytes.get(index + 2)?;
            let high = browser_hex_value(high)?;
            let low = browser_hex_value(low)?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(byte);
            index += 1;
        }
    }
    Some(decoded)
}

pub(crate) fn browser_favicon_decode_base64(encoded: &[u8]) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity((encoded.len() / 4).saturating_mul(3));
    let mut quartet = [0_u8; 4];
    let mut quartet_len = 0_usize;
    let mut finished = false;

    for byte in encoded.iter().copied() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if finished {
            return None;
        }

        quartet[quartet_len] = if byte == b'=' {
            64
        } else {
            browser_base64_value(byte)?
        };
        quartet_len += 1;

        if quartet_len == quartet.len() {
            finished = browser_favicon_decode_base64_quartet(&quartet, &mut decoded)?;
            quartet_len = 0;
        }
    }

    match quartet_len {
        0 => Some(decoded),
        1 => None,
        2 => {
            if quartet[0] == 64 || quartet[1] == 64 {
                return None;
            }
            browser_favicon_push_decoded_byte(&mut decoded, (quartet[0] << 2) | (quartet[1] >> 4))?;
            Some(decoded)
        }
        3 => {
            if quartet[0] == 64 || quartet[1] == 64 || quartet[2] == 64 {
                return None;
            }
            browser_favicon_push_decoded_byte(&mut decoded, (quartet[0] << 2) | (quartet[1] >> 4))?;
            browser_favicon_push_decoded_byte(&mut decoded, (quartet[1] << 4) | (quartet[2] >> 2))?;
            Some(decoded)
        }
        _ => None,
    }
}

pub(crate) fn browser_favicon_decode_base64_quartet(
    quartet: &[u8; 4],
    decoded: &mut Vec<u8>,
) -> Option<bool> {
    if quartet[0] == 64 || quartet[1] == 64 || (quartet[2] == 64 && quartet[3] != 64) {
        return None;
    }

    browser_favicon_push_decoded_byte(decoded, (quartet[0] << 2) | (quartet[1] >> 4))?;
    if quartet[2] != 64 {
        browser_favicon_push_decoded_byte(decoded, (quartet[1] << 4) | (quartet[2] >> 2))?;
        if quartet[3] != 64 {
            browser_favicon_push_decoded_byte(decoded, (quartet[2] << 6) | quartet[3])?;
        }
    }

    Some(quartet[2] == 64 || quartet[3] == 64)
}

pub(crate) fn browser_favicon_push_decoded_byte(decoded: &mut Vec<u8>, byte: u8) -> Option<()> {
    if decoded.len() >= BROWSER_FAVICON_IMAGE_MAX_BYTES {
        return None;
    }
    decoded.push(byte);
    Some(())
}

pub(crate) fn browser_base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

pub(crate) fn browser_hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
