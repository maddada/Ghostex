//! How wide words are drawn in Settings, for a control or a list that grows with the app's language
//! instead of cutting its words off.
use super::super::palette::SETTINGS_FONT;
use gpui::{FontWeight, SharedString, Window, px};

/// What a dropdown holds beside its words: on both sides its border and padding, then the gap, the
/// arrow and a pixel for rounding.
const SELECT_AROUND_WORDS: f32 = 2.0 * (1.0 + 12.0) + 6.0 + 16.0 + 1.0;

/// The width of `text`, in whole pixels.
pub(crate) fn settings_text_width(
    text: &str,
    size: f32,
    weight: FontWeight,
    window: &Window,
) -> f32 {
    let mut style = window.text_style();
    style.font_family = SETTINGS_FONT.into();
    style.font_weight = weight;
    let run = style.to_run(text.len());
    f32::from(
        window
            .text_system()
            .shape_line(SharedString::from(text.to_owned()), px(size), &[run], None)
            .width,
    )
    .ceil()
}

/// A dropdown as wide as the longest of `labels` needs, in the app's language, from `least` to
/// `most`.
pub(crate) fn fitted_select_width<'a>(
    labels: impl IntoIterator<Item = &'a str>,
    least: f32,
    most: f32,
    window: &Window,
) -> f32 {
    let words = labels
        .into_iter()
        .map(|label| settings_text_width(ghostex_i18n::tr(label), 14.0, FontWeight::NORMAL, window))
        .fold(0.0, f32::max);
    (words + SELECT_AROUND_WORDS).clamp(least, most)
}
