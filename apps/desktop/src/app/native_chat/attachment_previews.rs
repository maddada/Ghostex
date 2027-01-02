use super::file_actions::FileMenuExt as _;
use super::{appearance::ChatAppearance, images::ChatImageTile, state::NativeChatView};
use crate::app::helpers::ThrottledAnimationExt as _;
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img, px,
};
use serde_json::{Value, json};

/// Side of a thumbnail tile, matching React's `h-12 w-12` previews.
const TILE_PX: f32 = 48.0;
/// Hover group of one tile, which is what uncovers its remove button.
const TILE_GROUP: &str = "chat-attachment";

/// A tile's remove (×) circle: its fill, hovered fill and glyph.
#[derive(Clone, Copy)]
struct RemoveButtonLook {
    fill: gpui::Hsla,
    hover: gpui::Hsla,
    glyph: gpui::Hsla,
}

/// CDXC:Theming 2026-11-20 (helpers/chrome_palette.rs): under window glass the × hangs over the
/// picture as the chat's colour lifted toward white and kept opaque (`glass_lifted_opaque_from`),
/// not the near-black chat background; it stays opaque as CDXC:SessionChat 2026-09-27 asks, and
/// its glyph takes the chat's foreground so it reads on the lighter fill. Glass off, the chat
/// background with the muted glyph as before.
fn remove_button_look(p: &ChatAppearance) -> RemoveButtonLook {
    let (fill, glyph) = if p.window_glass {
        (
            crate::app::helpers::glass_lifted_opaque_from(p.background, p.light),
            p.foreground,
        )
    } else {
        (p.background, p.muted)
    };
    RemoveButtonLook {
        fill,
        hover: fill.blend(p.muted.opacity(0.35)),
        glyph,
    }
}

impl NativeChatView {
    /// Drops the markdown reference this tile stands for, through the shared removal rule, directly
    /// on the composer input so Cmd+Z / Ctrl+Z restores it in the same place in edit order.
    ///
    /// CDXC:SessionChat 2026-11-28 DECISION:
    /// User (Q5374): "Just make sure we have code that when we press x to remove them cmd + z
    /// brings img back". Removing an attachment tile applies `remove_reference_range` straight to
    /// the composer input as one atomic undoable edit (instead of waiting on a core round-trip and
    /// whole-draft replace), and removing a failed-upload tile (`drop_failed_upload` in
    /// `composer_attach.rs`) interleaves into the same Cmd+Z / Ctrl+Z timeline.
    fn remove_composer_attachment(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        use gpui::{EntityInputHandler as _, Focusable as _};
        if range.end > self.draft.len()
            || !self.draft.is_char_boundary(range.start)
            || !self.draft.is_char_boundary(range.end)
        {
            return;
        }
        let start = self.draft[..range.start].encode_utf16().count();
        let end = self.draft[..range.end].encode_utf16().count();
        if !self.input_needs_sync
            && let Some(input) = self.input.clone()
            && input.read(cx).value().as_str() == self.draft.as_str()
        {
            let delete = ghostex_gx_chat_core::composer::references::remove_reference_range(
                &self.draft,
                start,
                end,
            );
            input.update(cx, |input, cx| {
                input.replace_text_in_range(Some(delete), "", window, cx);
            });
            let next = input.read(cx).value().to_string();
            if next != self.draft {
                self.draft = next;
                self.failed_upload_undo.note_text_edit(&self.draft);
                self.draft_revision += 1;
                self.persist_draft(cx);
                cx.emit(super::state::NativeChatEvent::DraftState(
                    self.draft.is_empty(),
                ));
                self.notify_composer(cx);
            }
            self.save_draft(cx);
            if !input.read(cx).focus_handle(cx).is_focused(window) {
                self.focus_requested = true;
                cx.notify();
            }
            return;
        }
        let edit =
            ghostex_gx_chat_core::composer::references::remove_reference(&self.draft, start, end);
        self.replace_draft(&edit.text, false, false, cx);
        self.input_caret = Some(edit.caret);
    }

    /// The draft's image references in the shape the viewer reads, and where `path` sits in them.
    ///
    /// The viewer reads the same projected shape a transcript picture uses (`images.rs`), so a
    /// pasted image reaches it through the session's transport instead of a local file read.
    pub(super) fn composer_image_gallery(&self, path: &str) -> (Vec<Value>, usize) {
        let paths: Vec<&str> = self
            .composer_references
            .iter()
            .filter(|reference| reference.kind == "image")
            .map(|reference| reference.path.as_str())
            .collect();
        let index = paths.iter().position(|other| *other == path).unwrap_or(0);
        let images = paths
            .into_iter()
            .map(|path| json!({"transport":"read","path":path,"label":path,"alt":"Pasted image"}))
            .collect();
        (images, index)
    }

    // Q2058 D. Both placements use the same tile. Only the draft owns a
    // removable text range. The only action on the file is copying its path.
    pub(super) fn secret_tiles(
        &self,
        message: Option<&Value>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let mut tiles = Vec::new();
        let mut tile = |name: &str, path: &str, range: Option<std::ops::Range<usize>>| {
            let index = tiles.len();
            let hover = p.muted.opacity(0.15);
            let remove_path = path.to_owned();
            let path = path.to_owned();
            let name = crate::app::screenshot_mode::masked_string(name.to_owned());
            let label = div()
                .id(("secret-file", index))
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(8.0 * s))
                .chat_cursor_pointer()
                .child(
                    div()
                        .size(px(32.0 * s))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .items_center()
                        .rounded(px(6.0 * s))
                        .bg(p.background)
                        .child(
                            gpui::svg()
                                .path("titlebar/lock.svg")
                                .size(px(17.0 * s))
                                .text_color(p.success()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(px(1.0 * s))
                        .child(
                            div()
                                .truncate()
                                .text_color(p.foreground)
                                .text_size(px(13.0 * s))
                                .line_height(px(17.0 * s))
                                .child(name),
                        )
                        .child(
                            div()
                                .text_color(p.muted)
                                .text_size(px(11.0 * s))
                                .line_height(px(14.0 * s))
                                .child("Secret"),
                        ),
                )
                .file_menu(Some(path.clone()), cx)
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.show_reference_menu(path.clone(), event.position(), window, cx);
                    }),
                );
            let mut card = div()
                .flex()
                .items_center()
                .min_w_0()
                .max_w_full()
                .rounded(px(9.0 * s))
                .p(px(6.0 * s))
                .gap(px(6.0 * s))
                .border_1()
                .border_color(p.input_border)
                .bg(p.input)
                .child(label);
            if let Some(range) = range {
                card = card.child(
                    div()
                        .id(("remove-secret", index))
                        .role(gpui::Role::Button)
                        .aria_label("Remove secret from message")
                        .size(px(22.0 * s))
                        .flex_none()
                        .chat_cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.0 * s))
                        .hover(move |style| style.bg(hover))
                        .child(
                            gpui::svg()
                                .path("titlebar/x.svg")
                                .size(px(13.0 * s))
                                .text_color(p.muted),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            if this.composer_references.iter().any(|r| {
                                r.kind == "secret" && r.range == range && r.path == remove_path
                            }) {
                                this.remove_composer_attachment(range.clone(), window, cx);
                            }
                        })),
                );
            }
            tiles.push(card);
        };
        if let Some(message) = message {
            for row in message["secretAttachments"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if let (Some(name), Some(path)) = (row["name"].as_str(), row["path"].as_str()) {
                    tile(name, path, None);
                }
            }
        } else {
            for r in self
                .composer_references
                .iter()
                .filter(|r| r.kind == "secret")
            {
                tile(&r.label, &r.path, Some(r.range.clone()));
            }
        }
        if tiles.is_empty() {
            return None;
        }
        let mut row = div()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap(px(6.0 * s))
            .children(tiles);
        if message.is_none() {
            row = row.px(px(12.0 * s)).pt(px(8.0 * s));
        } else {
            if message.is_some_and(|m| m["text"].as_str().is_some_and(|t| !t.trim().is_empty())) {
                row = row.mt(px(6.0 * s));
            }
            if !p.left_aligned() {
                row = row.justify_end();
            }
        }
        Some(row.into_any_element())
    }

    /// The composer's pasted and dropped image thumbnails, with the uploading tile React showed.
    ///
    /// CDXC:SessionChat 2026-09-18 SEE-ALSO:
    /// The tiles come from the same `[Image #N](path)` references the composer already paints as
    /// pills (`composer_references.rs`), so a reference the user deletes by hand drops its tile too.
    ///
    /// CDXC:SessionChat 2026-09-20 DECISION:
    /// User: a tile's remove button shows only while that tile is hovered, and the tile's tooltip
    /// names the reference (`Image #1`) instead of repeating the whole file path, which the pill's
    /// own tooltip already shows.
    pub(super) fn render_attachment_previews(
        &mut self,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // An upload whose stand-in the user deleted lands nowhere, so it shows no spinner.
        let deleted = self
            .uploading_stand_ins
            .iter()
            .filter(|(_, token)| !self.has_stand_in(*token))
            .count() as u64;
        let pending = self
            .paste_tiles
            .shown(self.snapshot["pendingAttachments"].as_u64().unwrap_or(0))
            .saturating_sub(deleted);
        let active = self.composer_active_image(cx);
        let failed = self.failed_upload_tiles(p, cx);
        self.render_reference_previews(
            self.composer_references.clone(),
            pending,
            active,
            None,
            false,
            failed,
            p,
            cx,
        )
    }

    /// The pictures and files whose upload failed twice (`failed_uploads`, composer_attach.rs):
    /// each a tile with a red ring and mark, the picture dimmed, its remove button, and after them
    /// the words saying Send uploads them again.
    ///
    /// CDXC:Clipboard 2026-11-15 DECISION (issue #618, Q3274 A): never "tap the picture to retry"; Send retries.
    /// SEE-ALSO: apps/mobile/app/src/chat/native/composer/AttachmentPreviews.tsx (`PICTURE_FAILED_WORDS`).
    fn failed_upload_tiles(&self, p: &ChatAppearance, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // One whose stand-in the user took out of the chat box is gone with it (Cmd+Z brings both
        // back); Send forgets it.
        let shown: Vec<&super::composer_attach::FailedUpload> = self
            .failed_uploads
            .iter()
            .filter(|failed| failed.token.is_none_or(|token| self.has_stand_in(token)))
            .collect();
        if shown.is_empty() {
            return Vec::new();
        }
        let s = p.scale;
        let remove = remove_button_look(p);
        let error = p.error();
        let words = super::composer_attach::UPLOAD_FAILED_WORDS;
        // A retry alone cannot make an oversized file fit. Keep its reason visible
        // even before Send, while the user can still replace the attachment.
        let explanation = shown.iter().find_map(|failed| match &failed.error {
            super::attachments::UploadError::Limit(message) => Some(message.clone()),
            _ => None,
        });
        let mut tiles: Vec<AnyElement> = shown
            .into_iter()
            .map(|failed| {
                let key = failed.key;
                let token = failed.token;
                let (name, picture) = match &failed.upload {
                    super::composer_attach::Upload::Picture(image) => (
                        "Pasted image".to_owned(),
                        Some(std::sync::Arc::new(image.clone())),
                    ),
                    super::composer_attach::Upload::Text { .. } => (
                        ghostex_gx_chat_core::composer::long_paste::PASTED_TEXT_FILE_NAME
                            .to_owned(),
                        None,
                    ),
                    super::composer_attach::Upload::File(path) => (
                        std::path::Path::new(path)
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.clone()),
                        None,
                    ),
                };
                let tooltip = if let super::attachments::UploadError::Limit(message) = &failed.error {
                    message.clone()
                } else if failed.error.message().trim().is_empty() {
                    format!("{name}: {words}")
                } else {
                    format!("{name}: {words} ({})", failed.error.message().trim())
                };
                div()
                    .relative()
                    .flex_shrink_0()
                    .group(TILE_GROUP)
                    .size(px(TILE_PX * s))
                    .child(
                        div()
                            .id(("chat-attachment-failed", key as usize))
                            .role(gpui::Role::Image)
                            .aria_label(tooltip.clone())
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.0 * s))
                            .overflow_hidden()
                            .border(px(1.5 * s))
                            .border_color(error)
                            .tooltip(move |window, cx| {
                                crate::app::screenshot_mode::tooltip(tooltip.clone())
                                    .build(window, cx)
                            })
                            .when_some(picture, |tile, image| {
                                tile.child(
                                    img(image)
                                        .absolute()
                                        .size_full()
                                        .opacity(0.55)
                                        .object_fit(gpui::ObjectFit::Cover),
                                )
                            })
                            .child(
                                div()
                                    .size(px(18.0 * s))
                                    .rounded_full()
                                    .bg(error)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.0 * s))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(gpui::rgb(if p.light {
                                        0xffffff
                                    } else {
                                        0x1a0b0b
                                    }))
                                    .child("!"),
                            ),
                    )
                    .child(
                        div()
                            .id(("chat-attachment-failed-remove", key as usize))
                            .role(gpui::Role::Button)
                            .aria_label("Remove image")
                            .invisible()
                            .group_hover(TILE_GROUP, |style| style.visible())
                            .block_mouse_except_scroll()
                            .absolute()
                            .top(px(-5.0 * s))
                            .right(px(-5.0 * s))
                            .chat_cursor_pointer()
                            .size(px(16.0 * s))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(p.input_border)
                            .bg(remove.fill)
                            .hover(move |style| style.visible().bg(remove.hover))
                            .child(
                                gpui::svg()
                                    .path("titlebar/x.svg")
                                    .size(px(9.0 * s))
                                    .text_color(remove.glyph),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                // With a stand-in, the stand-in leaves the text, one undoable
                                // edit, and the tile with it.
                                let stand_in = token.and_then(|token| {
                                    ghostex_gx_chat_core::composer::upload_tokens::find_upload_tokens(
                                        &this.draft,
                                    )
                                    .into_iter()
                                    .find(|entry| entry.token == token)
                                });
                                match stand_in {
                                    Some(entry) => {
                                        this.remove_composer_attachment(entry.bytes, window, cx)
                                    }
                                    None => this.drop_failed_upload(key, window, cx),
                                }
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        tiles.push(
            div()
                .min_w_0()
                .text_size(px(12.0 * s))
                .text_color(error)
                .child(explanation.unwrap_or_else(|| words.to_owned()))
                .into_any_element(),
        );
        tiles
    }

    /// One picture tile of the chat box (48pt, cover-cropped, its file name on hover): a click
    /// opens the viewer on `images` at `index`. A queued message's popup draws its pictures with
    /// it too (queued_prompt_panel.rs).
    pub(super) fn picture_tile(
        &mut self,
        id: gpui::ElementId,
        aria: &'static str,
        images: &[Value],
        index: usize,
        label: String,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        // The transcript's own cover-cropped copy (the tile is the transcript thumbnail's
        // size): painting the picture itself here made GPUI decode it at full size and keep
        // that copy for as long as the app ran.
        let source = self.chat_image_tile(&images[index], p, cx);
        let open = images.to_vec();
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(aria)
            .chat_cursor_pointer()
            .size_full()
            .rounded(px(8.0 * s))
            .overflow_hidden()
            .border_1()
            .border_color(p.input_border)
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label.clone()).build(window, cx)
            })
            .when_some(
                match source {
                    ChatImageTile::Thumbnail(shrunk) => Some(img(shrunk)),
                    ChatImageTile::Whole(bytes) => Some(img(bytes)),
                    ChatImageTile::Uri(url) => Some(img(url)),
                    ChatImageTile::Loading | ChatImageTile::Unavailable(_) => None,
                },
                |tile, image| tile.child(image.size_full().object_fit(gpui::ObjectFit::Cover)),
            )
            .on_click(
                cx.listener(move |this, _, _, cx| this.open_image_viewer(open.clone(), index, cx)),
            )
            .file_menu(super::file_actions::image_file_path(&images[index]), cx)
            .into_any_element()
    }

    pub(super) fn render_reference_previews(
        &mut self,
        references: Vec<super::composer_references::ComposerReference>,
        pending: u64,
        active: Option<String>,
        answer_key: Option<String>,
        disabled: bool,
        failed: Vec<AnyElement>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let remove = remove_button_look(p);
        // Mark up is for the chat box's own pictures, not a question answer's.
        let markup = answer_key.is_none() && !disabled && self.picture_markup_available();
        let attachments: Vec<_> = references
            .iter()
            .filter(|reference| reference.kind == "image")
            .map(|reference| {
                (
                    reference.range.clone(),
                    reference.path.clone(),
                    reference.label.clone(),
                )
            })
            .collect();
        if attachments.is_empty() && pending == 0 && failed.is_empty() {
            return None;
        }
        // The viewer reads the same projected shape a transcript picture uses (`images.rs`), so a
        // pasted image reaches it through the session's transport instead of a local file read.
        let images: Vec<Value> = attachments
            .iter()
            .map(|(_, path, _)| json!({"transport":"read","path":path,"label":path,"alt":"Pasted image"}))
            .collect();
        // React's `flex flex-wrap items-center gap-2 pb-2`: separate rounded chips with a real gap
        // between them, never one fused strip.
        let mut row = div()
            .id(answer_key
                .as_ref()
                .map(|key| format!("answer-attachments:{key}"))
                .unwrap_or_else(|| "composer-attachments".into()))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0 * s))
            .pb(px(8.0 * s));
        for (index, (range, path, label)) in attachments.into_iter().enumerate() {
            let removed = range.clone();
            let answer_key = answer_key.clone();
            let outlined = active.as_deref() == Some(path.as_str());
            let marked = images[index].clone();
            row = row.child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .group(TILE_GROUP)
                    .size(px(TILE_PX * s))
                    .child(self.picture_tile(
                        ("chat-attachment", index).into(),
                        "View pasted image",
                        &images,
                        index,
                        label,
                        p,
                        cx,
                    ))
                    // React's `outline: 2px solid white; outline-offset: 1px` on the active
                    // thumbnail. GPUI has no outline, so a ring is painted around the tile; it has
                    // no id or listener, so it takes no input.
                    .when(outlined, |tile| {
                        tile.child(
                            div()
                                .absolute()
                                .top(px(-3.0 * s))
                                .left(px(-3.0 * s))
                                .right(px(-3.0 * s))
                                .bottom(px(-3.0 * s))
                                .rounded(px(11.0 * s))
                                .border_2()
                                .border_color(gpui::white()),
                        )
                    })
                    .child(
                        div()
                            .id(("chat-attachment-remove", index))
                            .role(gpui::Role::Button)
                            .aria_label("Remove image")
                            // The button hangs over the tile's corner, so its own hover keeps it
                            // up once the pointer has left the tile's bounds for it.
                            .invisible()
                            .group_hover(TILE_GROUP, |style| style.visible())
                            // GPUI hovers every hitbox under the pointer, so over the tile's
                            // corner a click also reached the tile and opened the viewer.
                            .block_mouse_except_scroll()
                            .absolute()
                            .top(px(-5.0 * s))
                            .right(px(-5.0 * s))
                            .chat_cursor_pointer()
                            .size(px(16.0 * s))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(p.input_border)
                            // It hangs over the picture, so it is opaque at rest too: under window
                            // glass `card_background` is clear and the picture read through it.
                            // Under glass, the opaque lift (`remove_button_look`).
                            .bg(remove.fill)
                            /*
                            CDXC:SessionChat 2026-09-27 DECISION:
                            User: a hovered remove button has a grayish background, never a transparent one. The palette's `border` and `card_background` are see-through washes under window glass, so the gray is the muted tone mixed into the opaque chat background.
                            */
                            .hover(move |style| style.visible().bg(remove.hover))
                            .child(
                                gpui::svg()
                                    .path("titlebar/x.svg")
                                    .size(px(9.0 * s))
                                    .text_color(remove.glyph),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if disabled {
                                    return;
                                }
                                if let Some(key) = &answer_key {
                                    this.remove_answer_attachment(key, removed.clone(), window, cx);
                                } else {
                                    this.remove_composer_attachment(removed.clone(), window, cx)
                                }
                            })),
                    )
                    /*
                    CDXC:GhostexCapture 2026-11-28 DECISION:
                    User (Q5361): a Mark up button on the chat box's picture tiles opens the picture in the Capture editor (picture_markup.rs). It is the remove button's circle in the opposite corner, shown on hover the same way.
                    */
                    .when(markup, |tile| {
                        tile.child(
                            div()
                                .id(("chat-attachment-markup", index))
                                .role(gpui::Role::Button)
                                .aria_label("Mark up image")
                                .invisible()
                                .group_hover(TILE_GROUP, |style| style.visible())
                                .block_mouse_except_scroll()
                                .absolute()
                                .top(px(-5.0 * s))
                                .left(px(-5.0 * s))
                                .chat_cursor_pointer()
                                .size(px(16.0 * s))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .border_1()
                                .border_color(p.input_border)
                                .bg(remove.fill)
                                .hover(move |style| style.visible().bg(remove.hover))
                                .tooltip(|window, cx| {
                                    crate::app::screenshot_mode::tooltip("Mark up")
                                        .build(window, cx)
                                })
                                .child(
                                    gpui::svg()
                                        .path("titlebar/pencil.svg")
                                        .size(px(9.0 * s))
                                        .text_color(remove.glyph),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mark_up_picture(&marked, cx)
                                })),
                        )
                    }),
            );
        }
        if pending > 0 {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .size(px(TILE_PX * s))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0 * s))
                    .border_dashed()
                    .border_1()
                    .border_color(p.input_border)
                    .child(
                        gpui::svg()
                            .path("titlebar/loader2.svg")
                            .size(px(16.0 * s))
                            .text_color(p.muted)
                            .with_throttled_animation(
                                "chat-attachment-spinner",
                                std::time::Duration::from_millis(900),
                                |svg, delta| {
                                    svg.with_transformation(gpui::Transformation::rotate(
                                        gpui::radians(delta * std::f32::consts::TAU),
                                    ))
                                },
                            ),
                    ),
            );
        }
        Some(row.children(failed).into_any_element())
    }
}
