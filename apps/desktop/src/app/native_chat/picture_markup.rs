//! Mark up: a picture in the chat box or the image viewer opened in the Ghostex Capture editor,
//! and the marked-up copy going back to the chat box (CDXC:GhostexCapture 2026-11-28 on
//! `open_ghostex_capture_editor_for_chat`).
//!
//! CDXC:GhostexCapture 2026-11-28 WHY:
//! The Capture editor is a desktop window, so the web build, which does not compile it, never shows
//! Mark up. The editor window itself is plain GPUI with native helpers for macOS, Windows and Linux
//! (ghostex_capture/platform.rs), and it opens without the floating Capture button, so the desktop
//! app shows Mark up on every platform.

use super::state::NativeChatView;
#[cfg(not(ghostex_web))]
use super::transcript::text;
use gpui::Context;
use serde_json::Value;

/// What Mark up gives up on, in place of the editor.
#[cfg(not(ghostex_web))]
const LOADING_WORDS: &str = "The image is still loading";
#[cfg(not(ghostex_web))]
const UNREADABLE_WORDS: &str = "Couldn't open this image";

impl NativeChatView {
    /// Whether Mark up can open in this chat.
    pub(super) fn picture_markup_available(&self) -> bool {
        cfg!(not(ghostex_web)) && self.config.app.is_some()
    }

    /// The chat box picture a marked-up `image` replaces: its path, when one of the chat box's
    /// picture references names it.
    #[cfg(not(ghostex_web))]
    fn picture_markup_replaces(&self, image: &Value) -> Option<String> {
        if image["transport"].as_str() != Some("read") {
            return None;
        }
        let path = text(image, "path");
        let draft = &self.draft;
        let references = ghostex_gx_chat_core::composer::queries::composer_references(draft);
        let references = serde_json::to_value(references).ok()?;
        super::composer_references::parse(draft, &references)
            .into_iter()
            .any(|reference| reference.kind == "image" && reference.path == path)
            .then_some(path)
    }

    /// Opens `image` in the Capture editor. Saving puts the marked-up copy in the chat box: over
    /// the attachment it came from, or as a new one for a picture from the transcript.
    pub(super) fn mark_up_picture(&mut self, image: &Value, cx: &mut Context<Self>) {
        #[cfg(ghostex_web)]
        {
            let _ = (image, cx);
        }
        #[cfg(not(ghostex_web))]
        {
            use super::images::ChatImageSource;
            let Some(app) = self.config.app.clone() else {
                return;
            };
            let picture = match self.chat_image(image, cx) {
                ChatImageSource::Bytes(picture) => picture,
                ChatImageSource::Loading => {
                    crate::app::helpers::gpui_copy_failed_feedback(LOADING_WORDS, cx);
                    return;
                }
                ChatImageSource::Uri(_) | ChatImageSource::Unavailable(_) => {
                    crate::app::helpers::gpui_copy_failed_feedback(UNREADABLE_WORDS, cx);
                    return;
                }
            };
            let replacing = self.picture_markup_replaces(image);
            let commit = if replacing.is_some() {
                "Save"
            } else {
                "Add to chat box"
            };
            let main = self.main_window;
            let chat = cx.weak_entity();
            cx.spawn(async move |_, cx| {
                let decoded = cx
                    .background_executor()
                    .spawn(async move { decode_picture(&picture) })
                    .await;
                let Some(decoded) = decoded else {
                    let _ = cx.update(|cx| {
                        crate::app::helpers::gpui_copy_failed_feedback(UNREADABLE_WORDS, cx)
                    });
                    return;
                };
                // Read here, outside the click's own window update.
                let screen_scale = main
                    .and_then(|main| {
                        cx.update(|cx| main.update(cx, |_, window, _| window.scale_factor()).ok())
                    })
                    .unwrap_or(2.0);
                let px_per_pt = markup_px_per_pt(&decoded, screen_scale);
                let markup = crate::app::ghostex_capture::ChatMarkup {
                    commit,
                    done: Box::new(move |marked, edited, cx| {
                        let _ = chat.update(cx, |chat, cx| {
                            chat.finish_picture_markup(marked, edited, replacing, cx)
                        });
                    }),
                };
                let _ = app.update(cx, |app, cx| {
                    app.open_ghostex_capture_editor_for_chat(decoded, px_per_pt, markup, cx)
                });
            })
            .detach();
        }
    }

    /// The editor's Save: the marked-up copy goes up like a pasted picture and takes the place of
    /// the one it replaces. An attachment saved unchanged stays as it was.
    #[cfg(not(ghostex_web))]
    fn finish_picture_markup(
        &mut self,
        marked: image::RgbaImage,
        edited: bool,
        replacing: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !edited && replacing.is_some() {
            return;
        }
        cx.spawn(async move |chat, cx| {
            let png = cx
                .background_executor()
                .spawn(async move {
                    let mut png = Vec::new();
                    marked
                        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                        .ok()
                        .map(|_| gpui::Image::from_bytes(gpui::ImageFormat::Png, png))
                })
                .await;
            let _ = chat.update(cx, |chat, cx| match png {
                Some(png) => {
                    chat.start_upload(super::composer_attach::Upload::Picture(png), replacing, cx)
                }
                None => crate::app::helpers::gpui_copy_failed_feedback(
                    "Couldn't save the marked-up image",
                    cx,
                ),
            });
        })
        .detach();
    }
}

/// The picture's pixels, whatever format it came in (an SVG is drawn first).
#[cfg(not(ghostex_web))]
fn decode_picture(picture: &gpui::Image) -> Option<image::RgbaImage> {
    let decoded = if picture.format == gpui::ImageFormat::Svg {
        let png = crate::app::helpers::picture_as_png(picture)?;
        image::load_from_memory(png.bytes())
    } else {
        image::load_from_memory(picture.bytes())
    };
    decoded.ok().map(|decoded| decoded.to_rgba8())
}

/**
 * The editor's pixels per point for a chat picture.
 *
 * CDXC:GhostexCapture 2026-11-28 WHY:
 * A screenshot knows the screen it came from; a chat picture does not. The editor draws its marks
 * (stroke width, arrow heads, text) at a size per point and never shows a picture bigger than one
 * of its pixels per point, so a large photo taken at the screen's own scale would get hairline
 * marks once fitted into the window. Treating its longest side as about 1600 points keeps marks
 * readable on big pictures, and small ones keep the screen's scale.
 */
#[cfg(not(ghostex_web))]
fn markup_px_per_pt(picture: &image::RgbaImage, screen_scale: f32) -> f32 {
    let longest = picture.width().max(picture.height()) as f32;
    screen_scale.max(longest / 1600.0).max(1.0)
}
