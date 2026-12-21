//! The Profile tab's Face row: the ghost expressions in the bot's colour, a set of emoji, and the
//! user's own picture (Choose Picture…, which the host reads and shrinks to a small JPEG data URL).
//! Saved with the rest of the Profile through `setFace` (gbot_settings_modal_lifecycle.rs).
//!
//! CDXC:GBots 2026-12-10 DECISION in packages/gx-core/src/sidebar_view/gbots.rs: a face is a
//! ghost in the bot's colour (the default), an emoji, or the user's own picture.
//! SEE-ALSO: server/src/gbots/look.rs (`setFace`, the faces gxserver accepts), apps/desktop/src/app/native_sidebar/gbots_space.rs (`gbot_face`, the same faces in the sidebar).
use super::super::native_modal_kit::*;
use super::model::*;
use super::window::{GbotSettingsModalCommand, GpuiGbotSettingsModalWindow};
use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    Window, div, img, px, rgb, svg,
};
use gpui_component::{h_flex, v_flex};
use std::sync::Arc;

const TILE: f32 = 40.0;
const FACE: f32 = 28.0;
/// The eyes and mouth over a ghost (gbots_space.rs `FACE_INK`).
const FACE_INK: u32 = 0x161616;

/// Where a picked picture goes: the window that asked. `None` when the pick was cancelled.
pub(crate) struct GbotPictureReply {
    view: WeakEntity<GpuiGbotSettingsModalWindow>,
    window: AnyWindowHandle,
}

impl GbotPictureReply {
    pub(crate) fn finish(self, result: Result<Option<String>, String>, cx: &mut App) {
        let view = self.view;
        let _ = self.window.update(cx, |_root, _window, cx| {
            view.update(cx, |modal, cx| modal.finish_picture(result, cx))
        });
    }
}

/// A picture's data URL as an image the window can draw.
fn picture_image(url: &str) -> Option<Arc<gpui::Image>> {
    let (format, data) = if let Some(data) = url.strip_prefix("data:image/jpeg;base64,") {
        (gpui::ImageFormat::Jpeg, data)
    } else if let Some(data) = url.strip_prefix("data:image/png;base64,") {
        (gpui::ImageFormat::Png, data)
    } else if let Some(data) = url.strip_prefix("data:image/webp;base64,") {
        (gpui::ImageFormat::Webp, data)
    } else {
        return None;
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    Some(Arc::new(gpui::Image::from_bytes(format, bytes)))
}

impl GpuiGbotSettingsModalWindow {
    fn pick_face(&mut self, face: String, cx: &mut Context<Self>) {
        if !self.saving {
            self.draft.face = face;
            cx.notify();
        }
    }

    fn choose_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let reply = GbotPictureReply {
            view: cx.entity().downgrade(),
            window: window.window_handle(),
        };
        (self.host)(GbotSettingsModalCommand::ChoosePicture { reply }, cx);
    }

    fn finish_picture(&mut self, result: Result<Option<String>, String>, cx: &mut Context<Self>) {
        match result {
            Ok(Some(picture)) => {
                self.draft.face = "picture".to_string();
                self.draft.picture = Some(picture);
                self.error = None;
            }
            Ok(None) => {}
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }

    /// A tile around one face, outlined in the bot's colour when it is the pick.
    fn face_tile(
        &self,
        id: (&'static str, usize),
        label: String,
        selected: bool,
        face: AnyElement,
        on_pick: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let color = rgb(gbot_color_hex(&self.draft.color));
        div()
            .id(id)
            .role(gpui::Role::RadioButton)
            .aria_label(SharedString::from(label))
            .aria_toggled(a11y_toggled(selected))
            .size(px(TILE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(if selected {
                rgba_of(color, 0.7)
            } else {
                p.hairline
            }))
            .when(selected, |this| this.bg(hsla(rgba_of(color, 0.14))))
            .when(!selected, |this| {
                this.cursor_pointer()
                    .hover(move |this| this.bg(hsla(p.raised_hover)))
            })
            .on_press(cx, on_pick)
            .child(face)
            .into_any_element()
    }

    /// The Face row's picker: ghosts, then emoji, then the picture and Choose Picture….
    pub(super) fn render_face_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let color = rgb(gbot_color_hex(&self.draft.color));
        let ghosts = GBOT_GHOST_FACES
            .iter()
            .enumerate()
            .map(|(index, expression)| {
                let face = format!("ghost:{expression}");
                let drawn = div()
                    .relative()
                    .size(px(FACE))
                    .child(
                        svg()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size(px(FACE))
                            .path("gbots/ghost.svg")
                            .text_color(hsla(color)),
                    )
                    .child(
                        svg()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size(px(FACE))
                            .path(SharedString::from(format!("gbots/face-{expression}.svg")))
                            .text_color(hsla(rgb(FACE_INK))),
                    )
                    .into_any_element();
                let pick = face.clone();
                self.face_tile(
                    ("gbot-settings-face-ghost", index),
                    format!("Ghost, {expression}"),
                    self.draft.face == face,
                    drawn,
                    move |this, _window, cx| this.pick_face(pick.clone(), cx),
                    cx,
                )
            })
            .collect::<Vec<_>>();
        // The bot's own emoji leads when it is another one (set from the CLI), so it always shows.
        let mut offered: Vec<&str> = GBOT_FACE_EMOJI.to_vec();
        if let Some(own) = self.original.face.strip_prefix("emoji:") {
            if !offered.contains(&own) {
                offered.insert(0, own);
            }
        }
        let emoji = offered
            .iter()
            .enumerate()
            .map(|(index, emoji)| {
                let face = format!("emoji:{emoji}");
                let drawn = div()
                    .text_size(px(20.0))
                    .line_height(px(TILE))
                    .child(emoji.to_string())
                    .into_any_element();
                let pick = face.clone();
                self.face_tile(
                    ("gbot-settings-face-emoji", index),
                    emoji.to_string(),
                    self.draft.face == face,
                    drawn,
                    move |this, _window, cx| this.pick_face(pick.clone(), cx),
                    cx,
                )
            })
            .collect::<Vec<_>>();
        let picture = self
            .draft
            .picture
            .as_deref()
            .and_then(picture_image)
            .map(|image| {
                let drawn = div()
                    .size(px(FACE))
                    .rounded_full()
                    .overflow_hidden()
                    .child(img(image).size(px(FACE)))
                    .into_any_element();
                self.face_tile(
                    ("gbot-settings-face-picture", 0),
                    "Picture".to_string(),
                    self.draft.face == "picture",
                    drawn,
                    |this, _window, cx| this.pick_face("picture".to_string(), cx),
                    cx,
                )
            });
        let choose = modal_action_button(
            &self.kit,
            "gbot-settings-face-choose",
            "Choose Picture…",
            None,
            ModalButtonTone::Neutral,
            self.saving,
            |this: &mut Self, window, cx| this.choose_picture(window, cx),
            cx,
        );
        v_flex()
            .w_full()
            .gap(px(10.0))
            .child(h_flex().w_full().flex_wrap().gap(px(8.0)).children(ghosts))
            .child(h_flex().w_full().flex_wrap().gap(px(8.0)).children(emoji))
            .child(
                h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .children(picture)
                    .child(div().child(choose)),
            )
            .into_any_element()
    }
}
