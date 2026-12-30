//! Page card pictures: a small PNG of a published page, taken by the desktop app from the page
//! while the user has it open (or, for a page published since 2026-11-02, in a hidden browser once
//! its card is on screen) and stored here, so the chat card on every client (desktop, the GPUI
//! web build, the phone) shows the same picture.
//!
//! CDXC:SessionChat 2026-10-11 DECISION:
//! User picked "B · Window preview" for the card a published page gets in the chat (docs/2026-10-10/chat-cards-questions/01-page-card.html): a window bar with dots and the file name, a scaled-down picture of the page fading out at its bottom, then the title, "Interactive page · file.html" and Open; the green Answered pill stays. For the picture the user chose "the desktop app snapshots it". An answered page is pictured again the next time it is opened (a republished page is a new page with a new id). Until a page has a picture its card shows a plain placeholder: the window bar, the file name and a page icon.
//! CDXC:SessionChat 2026-11-02 DECISION:
//! User: "we don't show the preview until after i open it. let's please open it in the bg just to capture the screenshot (if cef is already installed). but only do this for new ones that come into view in the active session basically not old ones before this update so we dont go and capture a ton of old ones and slow the machine". This supersedes the 2026-10-11 rule that a page is pictured only from the floating page window the user opened (no hidden browser, no runtime start for it): a page published since this change carries `pictureInBackground` in its record, and while it has no picture this read answers `backgroundPicture: true`, which the desktop takes as leave to load the page in a hidden browser and picture it once its card is drawn in the chat on screen (apps/desktop/src/app/visual_page_background_pictures.rs). Pages published before carry no mark and are still pictured only when opened.
//! Since 2026-12-27 gxserver takes the picture itself, once per published page and again when a card is on screen after the two-week clean-up (picture_maker.rs); the desktop app's hidden browser is left for a computer where gxserver has none.
//! CDXC:SessionChat 2026-10-11 SEE-ALSO:
//! The capture is apps/desktop/src/app/visual_page_thumbnails.rs (with apps/desktop/src/cef/shell/page_screenshot.rs); the card's asking rules are packages/gx-chat-core/src/transcript/page_thumbnails.rs and visual/page-card.json; the cards are drawn by apps/desktop/src/app/native_chat/page_card.rs and apps/mobile/app/src/chat/native/transcript/PageCard.tsx.
//! CDXC:ServerApi 2026-10-11 WHY:
//! Both calls stay on the loopback listener (protocol.rs) and behind the auth token, not under `/visual/<id>/` with the page's own routes: the page's content policy lets it reach its own routes, and a page must not be able to replace its own picture.

use std::{fs, io::Cursor, path::Path};

use axum::http::StatusCode;
use base64::Engine as _;
use serde_json::{json, Value};

use crate::{
    domain::{read_domain_rpc_params, DomainStateError},
    protocol::rpc_success,
    server::{domain_error_response, routed_json, AppState, RoutedResponse},
};

use super::picture_maker::{self, Asked};
use super::store::{is_page_id, note_thumbnail, read_record, visual_pages_dir, StoreAnswersError};

pub(crate) const READ_VISUAL_PAGE_THUMBNAIL_ENDPOINT: &str = "/api/readVisualPageThumbnail";
pub(crate) const STORE_VISUAL_PAGE_THUMBNAIL_ENDPOINT: &str = "/api/storeVisualPageThumbnail";

/// A picture larger than this is refused; the desktop stores up to a 1600×1000 PNG, well under it.
/// As base64 in a JSON body it still fits the general 1 MiB request limit.
pub(super) const THUMBNAIL_MAX_BYTES: usize = 600 * 1024;
/// The largest picture side accepted, in pixels.
const THUMBNAIL_MAX_SIDE: u32 = 2000;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

fn thumbnail_png_path(gxserver_state_dir: &Path, id: &str) -> std::path::PathBuf {
    visual_pages_dir(gxserver_state_dir).join(format!("{id}.png"))
}

fn themed_thumbnail_png_path(
    gxserver_state_dir: &Path,
    id: &str,
    theme: &str,
) -> std::path::PathBuf {
    visual_pages_dir(gxserver_state_dir).join(format!("{id}.{theme}.png"))
}

fn thumbnail_webp_path(gxserver_state_dir: &Path, id: &str) -> std::path::PathBuf {
    visual_pages_dir(gxserver_state_dir).join(format!("{id}.webp"))
}

fn themed_thumbnail_webp_path(
    gxserver_state_dir: &Path,
    id: &str,
    theme: &str,
) -> std::path::PathBuf {
    visual_pages_dir(gxserver_state_dir).join(format!("{id}.{theme}.webp"))
}

fn existing_fallback_thumbnail_path(
    gxserver_state_dir: &Path,
    id: &str,
) -> Option<std::path::PathBuf> {
    let webp = thumbnail_webp_path(gxserver_state_dir, id);
    if webp.is_file() {
        return Some(webp);
    }
    let png = thumbnail_png_path(gxserver_state_dir, id);
    png.is_file().then_some(png)
}

/// The stored picture of page `id`, for the Library's list. `None` while Broadcast mode is on, as
/// for every other reader ([`broadcasting`]).
pub(crate) fn stored_picture(
    paths: &crate::paths::GxserverPaths,
    id: &str,
) -> Option<std::path::PathBuf> {
    if crate::session_chat_notice::screenshot_mode_on_at(paths) {
        return None;
    }
    existing_fallback_thumbnail_path(&paths.root_dir, id).or_else(|| {
        ["light", "dark"]
            .iter()
            .find_map(|theme| existing_themed_thumbnail_path(&paths.root_dir, id, theme))
    })
}

fn existing_themed_thumbnail_path(
    gxserver_state_dir: &Path,
    id: &str,
    theme: &str,
) -> Option<std::path::PathBuf> {
    let webp = themed_thumbnail_webp_path(gxserver_state_dir, id, theme);
    if webp.is_file() {
        return Some(webp);
    }
    let png = themed_thumbnail_png_path(gxserver_state_dir, id, theme);
    png.is_file().then_some(png)
}

fn theme_param(params: &serde_json::Map<String, Value>) -> Option<&'static str> {
    match params.get("theme").and_then(Value::as_str) {
        Some("dark") => Some("dark"),
        Some("light") => Some("light"),
        _ => None,
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let temporary = std::path::PathBuf::from(tmp);
    fs::write(&temporary, bytes).and_then(|()| fs::rename(&temporary, path))
}

fn encode_webp_rgb(rgb: &image::RgbImage) -> Option<Vec<u8>> {
    use image::ImageEncoder as _;
    let mut out = Cursor::new(Vec::new());
    image::codecs::webp::WebPEncoder::new_lossless(&mut out)
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .ok()?;
    Some(out.into_inner())
}

fn encode_webp_rgba(rgba: &image::RgbaImage) -> Option<Vec<u8>> {
    use image::ImageEncoder as _;
    let mut out = Cursor::new(Vec::new());
    image::codecs::webp::WebPEncoder::new_lossless(&mut out)
        .write_image(
            rgba.as_raw(),
            rgba.width(),
            rgba.height(),
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(out.into_inner())
}

fn encode_png_from_dynamic(decoded: &image::DynamicImage) -> Option<Vec<u8>> {
    use image::ImageEncoder as _;
    let mut out = Cursor::new(Vec::new());
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut out,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    if decoded.color().has_alpha() {
        let rgba = decoded.to_rgba8();
        encoder
            .write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .ok()?;
    } else {
        let rgb = decoded.to_rgb8();
        encoder
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .ok()?;
    }
    Some(out.into_inner())
}

/// Converts a stored WebP thumbnail back to PNG for older clients (including phones at 11.2.1+)
/// that do not advertise `acceptWebp: true`.
fn transcode_webp_to_png(webp: &[u8]) -> Option<Vec<u8>> {
    let decoded = image::load_from_memory_with_format(webp, image::ImageFormat::WebP).ok()?;
    encode_png_from_dynamic(&decoded)
}

/// Composites a transparent image onto a clean solid surface matching `theme` so older clients
/// that read the unthemed fallback without specifying a theme (including phones at 11.2.1+) always
/// receive an opaque, legible preview even when their own theme differs from the capture theme.
fn flatten_transparent_image(decoded: &image::DynamicImage, theme: &str) -> image::RgbImage {
    let rgba = decoded.to_rgba8();
    let bg: [u8; 3] = if theme == "light" {
        [0xf0, 0xf0, 0xf0]
    } else {
        [0x13, 0x13, 0x13]
    };
    let (width, height) = rgba.dimensions();
    let mut rgb = image::RgbImage::new(width, height);
    for (x, y, px) in rgba.enumerate_pixels() {
        let [r, g, b, a] = px.0;
        let alpha = u16::from(a);
        let inv = 255 - alpha;
        let blend = |fg: u8, bg_c: u8| -> u8 {
            ((u16::from(fg) * alpha + u16::from(bg_c) * inv + 127) / 255) as u8
        };
        rgb.put_pixel(
            x,
            y,
            image::Rgb([blend(r, bg[0]), blend(g, bg[1]), blend(b, bg[2])]),
        );
    }
    rgb
}

fn encode_stored_webp(decoded: &image::DynamicImage, preserve_alpha: bool) -> Option<Vec<u8>> {
    if preserve_alpha && decoded.color().has_alpha() {
        encode_webp_rgba(&decoded.to_rgba8())
    } else {
        encode_webp_rgb(&decoded.to_rgb8())
    }
    .filter(|bytes| bytes.len() <= THUMBNAIL_MAX_BYTES)
}

/// The page was answered, or refreshed from its file (`source.rs`), after its picture was taken.
fn answered_since_picture(record: &Value) -> bool {
    (is_answered(record) && record.get("thumbnailAnswered").and_then(Value::as_bool) != Some(true))
        || is_outdated(record)
}

/// The page was refreshed from its file since its picture.
fn is_outdated(record: &Value) -> bool {
    record.get("thumbnailOutdated").and_then(Value::as_bool) == Some(true)
}

/// Whether gxserver should picture page `id` itself (picture_maker.rs): a picture is missing in
/// either theme, or shows what the page was before a refresh.
pub(super) fn wants_picture(state_dir: &Path, id: &str, record: &Value) -> bool {
    record.get("pictureInBackground").and_then(Value::as_bool) == Some(true)
        && (record.get("thumbnailAt").and_then(Value::as_str).is_none()
            || is_outdated(record)
            || ["dark", "light"]
                .iter()
                .any(|theme| existing_themed_thumbnail_path(state_dir, id, theme).is_none()))
}

pub(super) fn is_answered(record: &Value) -> bool {
    record.get("answeredAt").and_then(Value::as_str).is_some()
}

fn page_id_param(params: &serde_json::Map<String, Value>) -> Option<&str> {
    params
        .get("pageId")
        .and_then(Value::as_str)
        .filter(|id| is_page_id(id))
}

/// `/api/storeVisualPageThumbnail` `{pageId, png, answered?, theme?, transparent?, primary?}`: the
/// desktop's picture of a page, as base64 PNG. `answered` says whether the page showed its answers;
/// left out, the page's record decides. When `theme` (`"dark"` or `"light"`) is given, the picture
/// is stored beside the page as `<id>.<theme>.png`, and `<id>.png` is kept as an opaque fallback
/// for clients that do not pass `theme` (such as phones at 11.2.1+).
pub(crate) fn handle_store_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let Some(id) = page_id_param(&params).map(str::to_string) else {
        return bad_request(
            endpoint_path,
            request_id,
            "storeVisualPageThumbnail requires pageId.",
        );
    };
    if broadcasting(state) {
        return bad_request(
            endpoint_path,
            request_id,
            "Broadcast mode is on, so pages are not pictured.",
        );
    }
    let Some(png) = params
        .get("png")
        .and_then(Value::as_str)
        .and_then(|png| base64::engine::general_purpose::STANDARD.decode(png).ok())
    else {
        return bad_request(
            endpoint_path,
            request_id,
            "storeVisualPageThumbnail requires png as base64.",
        );
    };
    if png.len() > THUMBNAIL_MAX_BYTES || !is_reasonable_png(&png) {
        return bad_request(
            endpoint_path,
            request_id,
            "The picture must be a PNG of at most 600 KiB and 2000 pixels a side.",
        );
    }
    let state_dir = &state.paths.root_dir;
    let Some(record) = read_record(state_dir, &id) else {
        return not_found(endpoint_path, request_id);
    };
    let answered = params
        .get("answered")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| is_answered(&record));
    let theme = theme_param(&params);
    let transparent = params
        .get("transparent")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let primary = params
        .get("primary")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let written = store(state_dir, &id, &png, theme, transparent, primary, answered);
    match written {
        Ok(_) => {
            let mut result = json!({ "pageId": id, "stored": true });
            if let Some(theme) = theme {
                result["theme"] = json!(theme);
            }
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            )
        }
        Err(StoreAnswersError::NotFound) => {
            let _ = fs::remove_file(thumbnail_png_path(state_dir, &id));
            let _ = fs::remove_file(thumbnail_webp_path(state_dir, &id));
            if let Some(theme) = theme {
                let _ = fs::remove_file(themed_thumbnail_png_path(state_dir, &id, theme));
                let _ = fs::remove_file(themed_thumbnail_webp_path(state_dir, &id, theme));
            }
            not_found(endpoint_path, request_id)
        }
        Err(StoreAnswersError::AlreadyAnswered(_)) | Err(StoreAnswersError::Io(_)) => {
            domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: "Could not save the picture.".to_string(),
                },
            )
        }
    }
}

/// Stores a picture of page `id` (a PNG that fits [`THUMBNAIL_MAX_BYTES`]) and notes it on the
/// page's record. `answered` says whether it shows the page's answers.
pub(super) fn store(
    state_dir: &Path,
    id: &str,
    png: &[u8],
    theme: Option<&str>,
    transparent: bool,
    primary: bool,
    answered: bool,
) -> Result<Value, StoreAnswersError> {
    let decoded = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok();
    let fallback_webp = thumbnail_webp_path(state_dir, id);
    let fallback_png = thumbnail_png_path(state_dir, id);
    let fallback_exists = fallback_webp.is_file() || fallback_png.is_file();
    match theme {
        Some(theme) => {
            let themed_webp = themed_thumbnail_webp_path(state_dir, id, theme);
            let themed_png = themed_thumbnail_png_path(state_dir, id, theme);
            if let Some(webp_bytes) = decoded
                .as_ref()
                .and_then(|img| encode_stored_webp(img, transparent))
            {
                write_atomic(&themed_webp, &webp_bytes).map_err(StoreAnswersError::Io)?;
                let _ = fs::remove_file(&themed_png);
            } else {
                write_atomic(&themed_png, png).map_err(StoreAnswersError::Io)?;
                let _ = fs::remove_file(&themed_webp);
            }
            if primary || !fallback_exists {
                let fallback_webp_bytes = decoded.as_ref().and_then(|img| {
                    if transparent {
                        let rgb = flatten_transparent_image(img, theme);
                        encode_webp_rgb(&rgb).filter(|bytes| bytes.len() <= THUMBNAIL_MAX_BYTES)
                    } else {
                        encode_stored_webp(img, false)
                    }
                });
                if let Some(webp_bytes) = fallback_webp_bytes {
                    write_atomic(&fallback_webp, &webp_bytes).map_err(StoreAnswersError::Io)?;
                    let _ = fs::remove_file(&fallback_png);
                } else {
                    let fallback_png_bytes = if transparent {
                        decoded
                            .as_ref()
                            .map(|img| flatten_transparent_image(img, theme))
                            .and_then(|rgb| {
                                encode_png_from_dynamic(&image::DynamicImage::ImageRgb8(rgb))
                            })
                            .filter(|bytes| bytes.len() <= THUMBNAIL_MAX_BYTES)
                            .unwrap_or_else(|| png.to_vec())
                    } else {
                        png.to_vec()
                    };
                    write_atomic(&fallback_png, &fallback_png_bytes)
                        .map_err(StoreAnswersError::Io)?;
                    let _ = fs::remove_file(&fallback_webp);
                }
            }
            note_thumbnail(state_dir, id, answered, Some(theme), transparent)
        }
        None => {
            if let Some(webp_bytes) = decoded
                .as_ref()
                .and_then(|img| encode_stored_webp(img, false))
            {
                write_atomic(&fallback_webp, &webp_bytes).map_err(StoreAnswersError::Io)?;
                let _ = fs::remove_file(&fallback_png);
            } else {
                write_atomic(&fallback_png, png).map_err(StoreAnswersError::Io)?;
                let _ = fs::remove_file(&fallback_webp);
            }
            for old_theme in ["dark", "light"] {
                let _ = fs::remove_file(themed_thumbnail_png_path(state_dir, id, old_theme));
                let _ = fs::remove_file(themed_thumbnail_webp_path(state_dir, id, old_theme));
            }
            note_thumbnail(state_dir, id, answered, None, false)
        }
    }
}

/// `/api/readVisualPageThumbnail` `{pageId, withPicture?, theme?, acceptWebp?, width?}`: the page's picture for its
/// chat card, as `{pageId, png, capturedAt, stale, gone, backgroundPicture, theme, transparent}`.
/// `png` is base64 or null (always null with `withPicture: false`, which the desktop uses to ask
/// whether to take one); `stale` means the page has no picture or was answered since it, `gone`
/// that the page no longer exists, and `backgroundPicture` that the page has no picture and was
/// published late enough to be pictured without being opened. When `theme` (`"dark"` or `"light"`)
/// is requested and a matching themed picture exists, that picture is returned with its
/// `transparent` flag; otherwise the opaque fallback `<id>.png` is returned.
///
/// A missing picture is made here (picture_maker.rs): `pictureComing` says it is on its way and
/// `pictureFailed` that it could not be made for now. `backgroundPicture` is then left for what the
/// desktop app has to take itself.
pub(crate) fn handle_read_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let Some(id) = page_id_param(&params).map(str::to_string) else {
        return bad_request(
            endpoint_path,
            request_id,
            "readVisualPageThumbnail requires pageId.",
        );
    };
    let with_picture = params.get("withPicture").and_then(Value::as_bool) != Some(false);
    let accept_webp = params.get("acceptWebp").and_then(Value::as_bool) == Some(true);
    let width = params
        .get("width")
        .and_then(Value::as_u64)
        .filter(|width| ASKED_WIDTHS.contains(width))
        .map(|width| width as u32);
    let theme = theme_param(&params);
    let mut result = picture_state(
        &state.paths.root_dir,
        &id,
        with_picture,
        theme,
        accept_webp,
        width,
    );
    let wanted = result["backgroundPicture"] == json!(true) || result["outdated"] == json!(true);
    let mut asked = None;
    if broadcasting(state) {
        // Stale with no picture, so every client's card asks again on its waits and gets the
        // picture back soon after Broadcast mode turns off.
        result["png"] = Value::Null;
        result["format"] = Value::Null;
        result["backgroundPicture"] = json!(false);
        if result["gone"] != json!(true) {
            result["stale"] = json!(true);
        }
    } else if wanted {
        // A card asks with its picture; the desktop app's own look before it takes one does not.
        asked = Some(if with_picture {
            picture_maker::ask(&state.paths, &id)
        } else {
            picture_maker::seen(&id)
        });
        if asked == Some(Asked::Coming) {
            // gxserver makes it, so no desktop app needs to.
            result["backgroundPicture"] = json!(false);
        }
    }
    result["pictureComing"] = json!(asked == Some(Asked::Coming));
    result["pictureFailed"] = json!(asked == Some(Asked::Failed));
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    )
}

/// Whether Broadcast mode is on (`screenshotMode`, synced to every computer and the phone).
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: a page's picture was taken from the page unmasked, so while Broadcast mode is on no client gets one to draw and none is stored. Answering here covers the phone and the GPUI web build too, not only the desktop's own card (apps/desktop/src/app/native_chat/page_card.rs `page_thumbnail`).
/// Broadcast mode, with what gxserver holds over the file (a switch synced in while the app is
/// closed), as every gxserver reader takes it.
fn broadcasting(state: &AppState) -> bool {
    crate::session_chat_notice::screenshot_mode_on_at(&state.paths)
}

/// The widths a client may ask a picture in. A list of pages draws dozens of them small, and the
/// stored ones are 1600 pixels wide.
const ASKED_WIDTHS: std::ops::RangeInclusive<u64> = 32..=800;

/// The picture at `path` as base64, with its format: WebP for a client that takes it, `width`
/// pixels wide when it asks for that, and PNG for the others.
fn read_picture(
    path: &Path,
    accept_webp: bool,
    width: Option<u32>,
) -> (Option<String>, Option<&'static str>) {
    let Ok(bytes) = fs::read(path) else {
        return (None, None);
    };
    let encoded = |bytes: &[u8]| Some(base64::engine::general_purpose::STANDARD.encode(bytes));
    if let Some(small) = width
        .filter(|_| accept_webp)
        .and_then(|width| shrunk_webp(&bytes, width))
    {
        return (encoded(&small), Some("webp"));
    }
    if !path.extension().is_some_and(|ext| ext == "webp") {
        return (encoded(&bytes), Some("png"));
    }
    if accept_webp {
        return (encoded(&bytes), Some("webp"));
    }
    match transcode_webp_to_png(&bytes) {
        Some(png) => (encoded(&png), Some("png")),
        None => (None, None),
    }
}

/// `None` for a picture that is no wider, which goes out as it is stored.
fn shrunk_webp(bytes: &[u8], width: u32) -> Option<Vec<u8>> {
    let decoded = image::load_from_memory(bytes).ok()?;
    if decoded.width() <= width {
        return None;
    }
    let height = (decoded.height() * width / decoded.width()).max(1);
    let small = decoded.resize_exact(width, height, image::imageops::FilterType::Triangle);
    encode_stored_webp(&small, true)
}

/// The read's answer for page `id` (`handle_read_http`).
fn picture_state(
    state_dir: &Path,
    id: &str,
    with_picture: bool,
    theme: Option<&str>,
    accept_webp: bool,
    width: Option<u32>,
) -> Value {
    match read_record(state_dir, id) {
        None => {
            json!({
                "pageId": id,
                "png": null,
                "format": null,
                "capturedAt": null,
                "stale": false,
                "gone": true,
                "backgroundPicture": false,
                "theme": null,
                "transparent": false,
            })
        }
        Some(record) => {
            let themed = theme.and_then(|t| {
                existing_themed_thumbnail_path(state_dir, id, t).map(|path| (t, path))
            });
            let (chosen_path, resolved_theme, transparent) = match themed {
                Some((t, path)) => {
                    let key = if t == "light" {
                        "thumbnailLightTransparent"
                    } else {
                        "thumbnailDarkTransparent"
                    };
                    let transparent = record.get(key).and_then(Value::as_bool).unwrap_or(false);
                    (Some(path), Some(t), transparent)
                }
                None => (existing_fallback_thumbnail_path(state_dir, id), None, false),
            };
            let missing_themed = theme.is_some() && resolved_theme.is_none();
            let recorded_thumbnail_at = record.get("thumbnailAt").and_then(Value::as_str);
            let captured_at = recorded_thumbnail_at.filter(|_| chosen_path.is_some());
            let (png, format) = match (captured_at.filter(|_| with_picture), chosen_path.as_ref()) {
                (Some(_), Some(path)) => read_picture(path, accept_webp, width),
                _ => (None, None),
            };
            let needs_themed = missing_themed && captured_at.is_some();
            let marked = record.get("pictureInBackground").and_then(Value::as_bool) == Some(true);
            let background_picture = marked && (captured_at.is_none() || needs_themed);
            json!({
                "pageId": id,
                "png": png,
                "format": format,
                "capturedAt": captured_at,
                "stale": captured_at.is_none() || needs_themed || answered_since_picture(&record),
                "gone": false,
                "backgroundPicture": background_picture,
                "needsThemedPicture": needs_themed,
                "outdated": marked && is_outdated(&record),
                "theme": resolved_theme,
                "transparent": transparent,
            })
        }
    }
}

/// A PNG whose header names a picture of a sensible size.
fn is_reasonable_png(bytes: &[u8]) -> bool {
    // Signature, then the IHDR chunk: length (4), type (4), width (4), height (4).
    if bytes.len() < 24 || !bytes.starts_with(PNG_SIGNATURE) || &bytes[12..16] != b"IHDR" {
        return false;
    }
    let side =
        |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let (width, height) = (side(16), side(20));
    (1..=THUMBNAIL_MAX_SIDE).contains(&width) && (1..=THUMBNAIL_MAX_SIDE).contains(&height)
}

fn not_found(endpoint_path: String, request_id: String) -> RoutedResponse {
    domain_error_response(
        endpoint_path,
        request_id,
        DomainStateError {
            code: "notFound",
            message: "No such page.".to_string(),
        },
    )
}

fn bad_request(endpoint_path: String, request_id: String, message: &str) -> RoutedResponse {
    domain_error_response(
        endpoint_path,
        request_id,
        DomainStateError::bad_request(message),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_published_since_background_pictures_may_be_pictured_unopened() {
        let dir = tempfile::tempdir().unwrap();
        let id =
            super::super::store::write_page(dir.path(), "Page", "<p>page</p>", None, None).unwrap();
        assert_eq!(
            picture_state(dir.path(), &id, false, None, false, None)["backgroundPicture"],
            true
        );
        // A page published before carries no mark.
        let path = visual_pages_dir(dir.path()).join(format!("{id}.json"));
        let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record
            .as_object_mut()
            .unwrap()
            .remove("pictureInBackground");
        fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        assert_eq!(
            picture_state(dir.path(), &id, false, None, false, None)["backgroundPicture"],
            false
        );
        // Gone.
        assert_eq!(
            picture_state(
                dir.path(),
                "0123456789abcdef0123456789abcdef",
                false,
                None,
                false,
                None
            )["backgroundPicture"],
            false
        );
    }

    #[test]
    fn a_pictured_page_is_not_pictured_unopened_again() {
        let dir = tempfile::tempdir().unwrap();
        let id =
            super::super::store::write_page(dir.path(), "Page", "<p>page</p>", None, None).unwrap();
        fs::write(thumbnail_png_path(dir.path(), &id), b"png").unwrap();
        let path = visual_pages_dir(dir.path()).join(format!("{id}.json"));
        let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record["thumbnailAt"] = json!("2026-11-02T00:00:00.000Z");
        fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        assert_eq!(
            picture_state(dir.path(), &id, false, None, false, None)["backgroundPicture"],
            false
        );
    }
}
