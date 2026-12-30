//! Images pasted or dropped into a report's message: what the relay accepts, and the thumbnail
//! strip. For Send Bug / Feedback and the report before a downgrade (window/downgrade_modal/).

use crate::app::window::native_modal_kit::*;
use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClipboardEntry, ClipboardItem, Context, ExternalPaths, Image, ImageFormat,
    InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, WeakEntity, Window, div, img, px,
};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The relay's limits (`LIMITS` in its `src/validate.ts`, checked again by gxserver).
pub(crate) const FEEDBACK_MAX_IMAGES: usize = 5;
const FEEDBACK_IMAGE_MAX_BYTES: usize = 5 * 1024 * 1024;
/// The chat composer's thumbnail size.
const TILE_PX: f32 = 48.0;
const TILE_GROUP: &str = "feedback-image";

/// A report's images, in the order they came.
#[derive(Default)]
pub(crate) struct AttachedImages {
    pub(crate) images: Vec<Arc<Image>>,
    /// Still being checked (and shrunk when too large).
    pub(crate) pending: usize,
    pub(crate) error: Option<String>,
}

impl AttachedImages {
    /// As the `[{ name, dataBase64 }]` list gxserver takes, encoded off the UI thread.
    pub(crate) fn encoded(&self, cx: &App) -> gpui::Task<Vec<serde_json::Value>> {
        let images = self.images.clone();
        cx.background_executor().spawn(async move {
            images
                .iter()
                .enumerate()
                .map(|(index, image)| {
                    let format = image.format();
                    serde_json::json!({
                        "name": format!("screenshot-{}.{}", index + 1, format.extension()),
                        "dataBase64": base64::engine::general_purpose::STANDARD.encode(image.bytes()),
                    })
                })
                .collect()
        })
    }
}

/// A window with a report that images can be pasted into and dropped on.
pub(crate) trait TakesImages: Sized + 'static {
    fn attached(&self) -> &AttachedImages;
    fn attached_mut(&mut self) -> &mut AttachedImages;
    /// The message is being written, so an image can still come or go.
    fn writing(&self) -> bool;
    fn images_palette(&self) -> ModalPalette;

    /// The message field's paste hook: pasted images are attached, anything else is typed as text.
    /// The chat composer takes images through the same hook, which is how a browser paste reaches
    /// the web build too (native_chat/clipboard.rs).
    fn paste_handler(
        modal: WeakEntity<Self>,
    ) -> impl Fn(&ClipboardItem, &mut Window, &mut App) -> bool + 'static {
        move |clipboard, _window, cx| {
            modal
                .update(cx, |modal, cx| modal.paste_images(clipboard, cx))
                .unwrap_or(false)
        }
    }

    /// CDXC:Feedback 2026-10-18 WHY:
    /// CleanShot (and any tool that copies the saved file) puts a file URL next to the image data, and GPUI's macOS clipboard reads a file URL first and hands over only the path and its text, so a pasted screenshot landed in the message as its path. Image files on the clipboard are therefore attached like dropped ones; a clipboard of other files still pastes their paths as text.
    fn paste_images(&mut self, clipboard: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let pasted: Vec<Image> = clipboard
            .entries
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some(image.clone()),
                _ => None,
            })
            .collect();
        if !pasted.is_empty() {
            self.add_images(
                pasted
                    .into_iter()
                    .map(|image| move || prepare_feedback_image(image))
                    .collect(),
                cx,
            );
            return true;
        }
        let files: Vec<PathBuf> = clipboard
            .entries
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::ExternalPaths(paths) => Some(paths.paths()),
                _ => None,
            })
            .flatten()
            .filter(|path| image_file_format(path).is_some())
            .cloned()
            .collect();
        if files.is_empty() {
            return false;
        }
        self.add_images(
            files
                .into_iter()
                .map(|path| move || read_image_file(&path).and_then(prepare_feedback_image))
                .collect(),
            cx,
        );
        true
    }

    /// Image files dropped on the pop-up while the message is being written are attached like
    /// pasted ones: the same five-image limit, formats and 5 MB size (a larger PNG is scaled
    /// down).
    fn drop_paths(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        if !self.writing() {
            return;
        }
        self.add_images(
            paths
                .paths()
                .iter()
                .cloned()
                .map(|path| move || read_image_file(&path).and_then(prepare_feedback_image))
                .collect(),
            cx,
        );
    }

    /// Prepares each image off the UI thread, with a dashed tile per image still in the works,
    /// until the five-image limit.
    fn add_images<F>(&mut self, loads: Vec<F>, cx: &mut Context<Self>)
    where
        F: FnOnce() -> Result<Image, String> + Send + 'static,
    {
        let attached = self.attached_mut();
        attached.error = None;
        for load in loads {
            if attached.images.len() + attached.pending >= FEEDBACK_MAX_IMAGES {
                attached.error = Some(format!(
                    "You can attach up to {FEEDBACK_MAX_IMAGES} images."
                ));
                break;
            }
            attached.pending += 1;
            let prepared = cx.background_executor().spawn(async move { load() });
            cx.spawn(async move |this, cx| {
                let prepared = prepared.await;
                let _ = this.update(cx, |this, cx| {
                    let attached = this.attached_mut();
                    attached.pending -= 1;
                    match prepared {
                        Ok(image) => attached.images.push(Arc::new(image)),
                        Err(error) => attached.error = Some(error),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// The pasted images as 48px tiles, each with a remove button that shows while it is hovered,
    /// plus a dashed tile per image still being prepared.
    fn render_images(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let attached = self.attached();
        if attached.images.is_empty() && attached.pending == 0 {
            return None;
        }
        let p = self.images_palette();
        let mut row = div()
            .id("feedback-images")
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .pt(px(4.0));
        for (index, image) in attached.images.iter().enumerate() {
            row = row.child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .group(TILE_GROUP)
                    .size(px(TILE_PX))
                    .child(
                        div()
                            .size_full()
                            .rounded(px(8.0))
                            .overflow_hidden()
                            .border_1()
                            .border_color(hsla(p.hairline))
                            .child(
                                img(image.clone())
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Cover),
                            ),
                    )
                    .child(
                        div()
                            .id(("feedback-image-remove", index))
                            .role(gpui::Role::Button)
                            .aria_label(format!("Remove image {}", index + 1))
                            .invisible()
                            .group_hover(TILE_GROUP, |style| style.visible())
                            .absolute()
                            .top(px(-5.0))
                            .right(px(-5.0))
                            .size(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(hsla(p.hairline))
                            .bg(hsla(p.solid_surface))
                            .cursor_pointer()
                            .hover(move |style| style.visible().bg(hsla(p.raised_hover)))
                            .when(self.writing(), |button| {
                                button.on_press(cx, move |this: &mut Self, _window, cx| {
                                    let attached = this.attached_mut();
                                    if index < attached.images.len() {
                                        attached.images.remove(index);
                                        attached.error = None;
                                        cx.notify();
                                    }
                                })
                            })
                            .child(modal_icon("modals/kit/x.svg", 9.0, p.muted)),
                    ),
            );
        }
        for _ in 0..attached.pending {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .size(px(TILE_PX))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .border_dashed()
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .child(modal_spinner(p.muted)),
            );
        }
        Some(row.into_any_element())
    }
}

/// Larger image files are not screenshots; refusing them up front spares reading a video into
/// memory to find that out.
const IMAGE_FILE_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// A PNG, JPEG or WebP file's format, read from its first bytes rather than its name; `None` for
/// anything else, a folder, or a file that cannot be read.
fn image_file_format(path: &Path) -> Option<ImageFormat> {
    let mut file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut head = [0u8; 16];
    let read = file.read(&mut head).ok()?;
    match image::guess_format(&head[..read]) {
        Ok(image::ImageFormat::Png) => Some(ImageFormat::Png),
        Ok(image::ImageFormat::Jpeg) => Some(ImageFormat::Jpeg),
        Ok(image::ImageFormat::WebP) => Some(ImageFormat::Webp),
        _ => None,
    }
}

/// A dropped or pasted image file as an image.
fn read_image_file(path: &Path) -> Result<Image, String> {
    let unreadable = || format!("{} could not be read.", file_label(path));
    let metadata = std::fs::metadata(path).map_err(|_| unreadable())?;
    let format = image_file_format(path)
        .ok_or_else(|| "Only PNG, JPEG and WebP images can be attached.".to_string())?;
    if metadata.len() > IMAGE_FILE_MAX_BYTES {
        return Err("Images must be 5 MB or smaller.".to_string());
    }
    let bytes = std::fs::read(path).map_err(|_| unreadable())?;
    Ok(Image::from_bytes(format, bytes))
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "That file".to_string())
}

/// An image the relay accepts: PNG, JPEG or WebP of at most 5 MB. A larger PNG (a full-screen
/// Retina screenshot is often 6-12 MB) is scaled down until it fits instead of being refused.
fn prepare_feedback_image(image: Image) -> Result<Image, String> {
    match image.format() {
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Webp => {}
        _ => return Err("Only PNG, JPEG and WebP images can be attached.".to_string()),
    }
    if image.bytes().len() <= FEEDBACK_IMAGE_MAX_BYTES {
        return Ok(image);
    }
    let too_large = || "Images must be 5 MB or smaller.".to_string();
    if image.format() != ImageFormat::Png {
        return Err(too_large());
    }
    let decoded = image::load_from_memory_with_format(image.bytes(), image::ImageFormat::Png)
        .map_err(|_| "That image could not be read.".to_string())?;
    // PNG size grows roughly with the pixel count, so the first try aims straight at the limit.
    let mut scale = (FEEDBACK_IMAGE_MAX_BYTES as f64 / image.bytes().len() as f64).sqrt() * 0.9;
    for _ in 0..4 {
        let width = ((decoded.width() as f64) * scale).round().max(1.0) as u32;
        let height = ((decoded.height() as f64) * scale).round().max(1.0) as u32;
        let mut encoded = std::io::Cursor::new(Vec::new());
        decoded
            .resize(width, height, image::imageops::FilterType::Triangle)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .map_err(|_| too_large())?;
        let bytes = encoded.into_inner();
        if bytes.len() <= FEEDBACK_IMAGE_MAX_BYTES {
            return Ok(Image::from_bytes(ImageFormat::Png, bytes));
        }
        scale *= 0.75;
    }
    Err(too_large())
}
