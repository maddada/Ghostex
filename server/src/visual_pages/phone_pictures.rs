//! A page's pictures at the size a phone shows them. A phone asks for the page with
//! `?gx-pictures=1080`; each large picture in it then has `?w=1080` behind its address, and that
//! address answers a copy of that width. The picture itself stays in `data-gx-full`, for the phone's
//! viewer and for a page that is zoomed in.
//!
//! CDXC:LivePages 2026-12-31 WHY:
//! User: "Scrolling live page with images on my phone is slow man fix please!!" 63 of 100 pictures in finished pages are wider than a phone's screen and 41 of 100 wider than 1600 pixels: a 5120 x 2880 window takes 59 MB once it is unpacked, for a strip 1000 pixels wide, and the phone unpacks it while the reader scrolls to it. Nothing changes for a viewer that doesn't ask: the desktop, a browser, a shared page.
//! SEE-ALSO: src/chat/native/cards/PageSheet.tsx in the ghostex-mobile repo (asks), parts/look/gallery.js (`data-gx-near`).

use std::{io::Cursor, path::Path};

use axum::{
    body::Body,
    http::{header, HeaderValue, Response},
};
use bytes::Bytes;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};

use super::{
    assets, markup,
    prepare::{parse_start_tag, IMAGE_MAX_BYTES},
    serve::VISUAL_PAGE_ROUTE_PREFIX,
    videos::files,
};
use crate::server::RoutedResponse;

const PAGE_QUERY: &str = "gx-pictures=";
const PICTURE_QUERY: &str = "w=";
/// The widths there are, in the screen's own pixels: a few, so a picture is made a few times at most.
const WIDTHS: [u32; 3] = [720, 1080, 1440];
const LARGEST_SIDE: u32 = 16_000;
const LARGEST_MEMORY: u64 = 256 * 1024 * 1024;
/// Made at the same time: a picture is large while it is open.
static MAKING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

fn width(query: Option<&str>, name: &str) -> Option<u32> {
    let written = query?.split('&').find_map(|pair| pair.strip_prefix(name))?;
    WIDTHS
        .into_iter()
        .find(|width| written == width.to_string())
}

/// The width a viewer asks for with the page.
pub(super) fn asked(query: Option<&str>) -> Option<u32> {
    width(query, PAGE_QUERY)
}

/// Whether `address` is a picture's own, maybe through a linked computer (`/linked/<id>/visual/…`).
fn is_picture(address: &str) -> bool {
    address
        .find(VISUAL_PAGE_ROUTE_PREFIX)
        .filter(|at| address.starts_with('/') && !address[..*at].contains(['?', '#']))
        .is_some_and(|at| {
            files::is_video_route(&address[at..]) || assets::is_asset_route(&address[at..])
        })
}

/// `page` with its large pictures at `width`. One whose tag says it is small enough stays.
pub(super) fn sized(page: Vec<u8>, width: u32) -> Vec<u8> {
    let Ok(html) = std::str::from_utf8(&page) else {
        return page;
    };
    let mut out = String::with_capacity(html.len() + 4096);
    let mut from = 0;
    for token in markup::tokens(html) {
        let markup::Token::Start(tag) = token else {
            continue;
        };
        if tag.name != "img" {
            continue;
        }
        let Some(read) = parse_start_tag(html, tag.start) else {
            continue;
        };
        let small = read
            .attribute("width")
            .and_then(|wide| wide.parse::<u32>().ok())
            .is_some_and(|wide| !is_large(wide, width));
        if small {
            continue;
        }
        let name_end = tag.start + "<img".len();
        let source = read.attribute("src").unwrap_or_default();
        // A gallery's picture waits behind its preview until the reader is near it.
        if let Some(full) = read.attribute("data-gx-full") {
            if is_picture(full) {
                out.push_str(&html[from..name_end]);
                out.push_str(&format!(" data-gx-near=\"{full}?{PICTURE_QUERY}{width}\""));
                from = name_end;
            }
        } else if is_picture(source) {
            let tag_text = &html[tag.start..read.end];
            // Written once in the tag, or it is left alone.
            if tag_text.matches(source).count() == 1 {
                let end = tag.start + tag_text.find(source).unwrap_or_default() + source.len();
                out.push_str(&html[from..name_end]);
                out.push_str(&format!(" data-gx-full=\"{source}\""));
                out.push_str(&html[name_end..end]);
                out.push_str(&format!("?{PICTURE_QUERY}{width}"));
                from = end;
            }
        }
    }
    out.push_str(&html[from..]);
    out.into_bytes()
}

/// A copy pays from a quarter wider on.
fn is_large(wide: u32, width: u32) -> bool {
    wide > width + width / 4
}

/// `GET` of a picture's address with `?w=<width>`: the copy, or `None` for what its address answers
/// without it (not asked for, already small, moving, or not to be read here).
pub(crate) async fn serve(root: &Path, path: &str, query: Option<&str>) -> Option<RoutedResponse> {
    let width = width(query, PICTURE_QUERY)?;
    let kind = format!("w{width}");
    let (mime, bytes) = match assets::cached(path, &kind) {
        Some(kept) => kept,
        None => {
            let turn = MAKING.acquire().await.ok()?;
            let (root, path) = (root.to_path_buf(), path.to_string());
            tokio::task::spawn_blocking(move || {
                // Held until the work ends, also when the phone has hung up.
                let _turn = turn;
                if let Some(kept) = assets::cached(&path, &kind) {
                    return Some(kept);
                }
                let (mime, bytes) = smaller(&whole(&root, &path)?, width)?;
                let bytes = Bytes::from(bytes);
                assets::keep(&path, &kind, mime, bytes.clone());
                Some((mime, bytes))
            })
            .await
            .ok()??
        }
    };
    let mut response = Response::new(Body::from(bytes));
    for (name, value) in [
        (header::CONTENT_TYPE, mime),
        (header::CACHE_CONTROL, "private, max-age=86400"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox",
        ),
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        response
            .headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
    Some(RoutedResponse {
        endpoint_path: None,
        response,
    })
}

fn whole(root: &Path, path: &str) -> Option<Bytes> {
    if let Some((id, hash)) = assets::page_and_hash(path) {
        return assets::picture(root, &id, &hash).map(|(_, bytes)| bytes);
    }
    let file = files::resolve(path)?;
    let length = std::fs::metadata(&file).ok()?.len();
    (length <= IMAGE_MAX_BYTES)
        .then(|| std::fs::read(&file).ok().map(Bytes::from))
        .flatten()
}

/// JPEG, or PNG for a picture that is see-through.
fn smaller(bytes: &[u8], width: u32) -> Option<(&'static str, Vec<u8>)> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if moves(reader.format()?, bytes) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(LARGEST_SIDE);
    limits.max_image_height = Some(LARGEST_SIDE);
    limits.max_alloc = Some(LARGEST_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    // The limit above is for the decoder's own work, not for the picture it gives back.
    if decoder.total_bytes() > LARGEST_MEMORY {
        return None;
    }
    // A photo's file says how it is turned; the copy has to be turned itself.
    let turned = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(turned);
    if !is_large(picture.width(), width) {
        return None;
    }
    let height =
        (u64::from(picture.height()) * u64::from(width) / u64::from(picture.width())).max(1) as u32;
    let small = picture.resize_exact(width, height, image::imageops::FilterType::Triangle);
    let mut out = Cursor::new(Vec::new());
    let see_through =
        small.color().has_alpha() && small.to_rgba8().pixels().any(|pixel| pixel.0[3] < 255);
    if see_through {
        small.write_to(&mut out, ImageFormat::Png).ok()?;
        return Some(("image/png", out.into_inner()));
    }
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88);
    small.to_rgb8().write_with_encoder(encoder).ok()?;
    Some(("image/jpeg", out.into_inner()))
}

/// Whether the picture may be a moving one, which a copy would stop.
fn moves(format: ImageFormat, bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let holds = |name: &[u8]| head.windows(name.len()).any(|part| part == name);
    match format {
        ImageFormat::Png => holds(b"acTL"),
        ImageFormat::WebP => holds(b"ANIM"),
        ImageFormat::Jpeg => false,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    fn sized_text(html: &str) -> String {
        String::from_utf8(sized(html.as_bytes().to_vec(), 1080)).unwrap()
    }

    #[test]
    fn a_large_picture_is_asked_for_smaller_and_keeps_its_own_address() {
        let kept = format!("/visual/video/{TOKEN}/stream");
        let part = format!("/visual/{TOKEN}/asset/{TOKEN}");
        let linked = format!("/linked/S1u{kept}");
        for address in [&kept, &part, &linked] {
            assert_eq!(
                sized_text(&format!("<p><img src=\"{address}\" width=\"3840\"></p>")),
                format!(
                    "<p><img data-gx-full=\"{address}\" src=\"{address}?w=1080\" width=\"3840\"></p>"
                )
            );
        }
        assert_eq!(
            sized_text(&format!(
                "<img src=\"data:image/jpeg;base64,AA==\" data-gx-full=\"{kept}\">"
            )),
            format!("<img data-gx-near=\"{kept}?w=1080\" src=\"data:image/jpeg;base64,AA==\" data-gx-full=\"{kept}\">")
        );
    }

    #[test]
    fn small_pictures_other_addresses_and_scripts_stay() {
        let kept = format!("/visual/video/{TOKEN}/stream");
        for html in [
            format!("<img src=\"{kept}\" width=\"1100\">"),
            format!("<script>var a='<img src=\"{kept}\">'</script>"),
            format!("<video src=\"{kept}\"></video>"),
            "<img src=\"https://example.com/a.png\"><img alt=\"x\">".to_string(),
        ] {
            assert_eq!(sized_text(&html), html);
        }
    }

    #[test]
    fn only_known_widths_count() {
        assert_eq!(asked(Some("gx-assets=1&gx-pictures=1080")), Some(1080));
        for query in [
            None,
            Some(""),
            Some("gx-pictures=9999"),
            Some("gx-pictures=01080"),
        ] {
            assert_eq!(asked(query), None);
        }
    }

    #[test]
    fn a_copy_has_the_asked_width_and_a_small_or_moving_picture_none() {
        let png = |wide, high| {
            let mut out = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(wide, high)
                .write_to(&mut out, ImageFormat::Png)
                .unwrap();
            out.into_inner()
        };
        let (mime, copy) = smaller(&png(3840, 2160), 1080).unwrap();
        let copy = image::load_from_memory(&copy).unwrap();
        assert_eq!(
            (mime, copy.width(), copy.height()),
            ("image/jpeg", 1080, 607)
        );
        assert!(smaller(&png(1200, 700), 1080).is_none());
        let mut moving = png(3840, 2160);
        moving.splice(33..33, *b"\0\0\0\x08acTL\0\0\0\x02\0\0\0\0\0\0\0\0");
        assert!(smaller(&moving, 1080).is_none());
    }
}
