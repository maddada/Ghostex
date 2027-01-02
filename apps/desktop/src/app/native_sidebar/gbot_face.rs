//! A GBot's face by itself: what it is and how it is drawn. It needs nothing else of the sidebar, so
//! whatever draws a project's icon (project_tile.rs, also in the demo of the dialogs) has it too.
//! SEE-ALSO: server/src/gbots/look.rs (the faces), gbots_rows.rs (`GbotLook`, all of a bot's look).

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, div, img, px, svg};
use serde_json::Value;

/// The ink of a ghost's eyes, on every colour.
const FACE_INK: u32 = 0x161616;

/// The face as a bot's project row carries it.
#[derive(Clone, Debug)]
pub(crate) struct GbotFace {
    /// `ghost:<expression>`, `emoji:<emoji>` or `picture`.
    pub(crate) face: String,
    /// The picture a `picture` face shows (a data URL).
    pub(crate) picture: Option<String>,
    pub(crate) color: gpui::Hsla,
    pub(crate) paused: bool,
}

impl GbotFace {
    pub(crate) fn read(gbot: &Value) -> Self {
        let text = |key: &str| gbot.get(key).and_then(Value::as_str).unwrap_or_default();
        Self {
            face: text("face").to_string(),
            picture: Some(text("picture").to_string()).filter(|picture| !picture.is_empty()),
            color: face_color(text("colorHex")),
            paused: gbot.get("paused").and_then(Value::as_bool) == Some(true),
        }
    }

    /// The face at `size` points.
    pub(crate) fn element(&self, size: f32) -> AnyElement {
        let picture = self.picture.as_deref();
        face_element(&self.face, picture, self.color, self.paused, size)
    }
}

/// A bot's colour, from its hex.
pub(crate) fn face_color(hex: &str) -> gpui::Hsla {
    gpui::Rgba::try_from(hex)
        .map(gpui::Hsla::from)
        .unwrap_or_else(|_| gpui::rgb(0x9fb0ff).into())
}

/// A bot's face at `size` points: its ghost in its colour with its expression (asleep while it is
/// paused), its emoji on a soft circle of its colour, or its picture.
pub(crate) fn face_element(
    face: &str,
    picture: Option<&str>,
    color: gpui::Hsla,
    paused: bool,
    size: f32,
) -> AnyElement {
    if face == "picture"
        && let Some(image) = picture.and_then(super::images::sidebar_image)
    {
        return div()
            .size(px(size))
            .flex_shrink_0()
            .rounded_full()
            .overflow_hidden()
            .when(paused, |face| face.opacity(0.55))
            .child(img(image).size(px(size)))
            .into_any_element();
    }
    if let Some(emoji) = face.strip_prefix("emoji:") {
        return div()
            .size(px(size))
            .flex_shrink_0()
            .rounded_full()
            .bg(color.opacity(0.22))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(size * 0.55))
            .line_height(px(size))
            .when(paused, |face| face.opacity(0.55))
            .child(emoji.to_string())
            .into_any_element();
    }
    let expression = if paused {
        "sleepy"
    } else {
        face.strip_prefix("ghost:")
            .filter(|expression| !expression.is_empty())
            .unwrap_or("eyes")
    };
    let layer = |path: String| svg().absolute().top_0().left_0().size(px(size)).path(path);
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .when(paused, |face| face.opacity(0.55))
        .child(layer("gbots/ghost.svg".to_string()).text_color(color))
        .child(layer(format!("gbots/face-{expression}.svg")).text_color(gpui::rgb(FACE_INK)))
        .into_any_element()
}
