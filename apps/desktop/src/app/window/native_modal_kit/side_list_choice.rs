//! The words in a model picker side list: the line above the choices and what each choice says.
//! The chat's picker (native_chat/option_menu/model_menu/flyout.rs) and Settings'
//! (settings_modal/fields/model_picker.rs) draw the same ones.
//!
//! CDXC:ModelPicker 2026-12-22 SEE-ALSO: packages/gx-chat-core/src/menus/effort_guide.rs (the words and the user's decision), apps/mobile/app/src/chat/native/composer/ModelMenuTray.tsx (the phone's list).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, Div, Hsla, InteractiveElement as _, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, svg,
};
use serde_json::Value;

/// The width of a choice's words in a 232px list: its card and row padding off both sides.
pub(crate) const SIDE_LIST_TEXT_WIDTH: f32 = 206.0;
/// The room a chosen row's check takes from its words.
const CHECK_WIDTH: f32 = 24.0;
pub(crate) const SIDE_LIST_NOTE_TEXT: f32 = 11.5;
const NOTE_LINE: f32 = 15.0;
const LABEL_LINE: f32 = 18.0;
const DESCRIBED_PAD: f32 = 5.0;
const INTRO_PAD: f32 = 6.0;
const DIVIDER_HEIGHT: f32 = 9.0;
const INFO_TOOLTIP_WIDTH: f32 = 200.0;

fn words(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

/// The line above the choices, when the core has one.
pub(crate) fn side_list_intro(setting: &Value, muted: Hsla, scale: f32) -> Option<Div> {
    let intro = words(&setting["intro"])?.to_owned();
    Some(
        div()
            .flex_shrink_0()
            .px(px(8.0 * scale))
            .pb(px(INTRO_PAD * scale))
            .text_size(px(SIDE_LIST_NOTE_TEXT * scale))
            .line_height(px(NOTE_LINE * scale))
            .text_color(muted)
            .child(intro),
    )
}

/// The hairline above a choice the core sets apart (Ultracode).
pub(crate) fn side_list_divider(choice: &Value, line: Hsla, scale: f32) -> Option<Div> {
    (choice["setApart"] == true).then(|| {
        div()
            .flex_shrink_0()
            .h(px(DIVIDER_HEIGHT * scale))
            .px(px(8.0 * scale))
            .flex()
            .items_center()
            .child(div().w_full().h(px(1.0)).bg(line))
    })
}

/// A choice's name with its tag ("Recommended") and its ⓘ, and its description under them.
pub(crate) fn side_list_choice_words(
    index: usize,
    choice: &Value,
    muted: Hsla,
    wash: Hsla,
    scale: f32,
) -> Div {
    let label = choice["label"].as_str().unwrap_or_default().to_owned();
    let badge = words(&choice["badge"]).map(str::to_owned);
    let info = words(&choice["info"]).map(str::to_owned);
    let description = words(&choice["description"]).map(str::to_owned);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .min_w_0()
                .h(px(LABEL_LINE * scale))
                .flex()
                .items_center()
                .gap(px(6.0 * scale))
                .child(div().min_w_0().truncate().child(label))
                .when_some(badge, |line, badge| {
                    line.child(
                        div()
                            .flex_shrink_0()
                            .h(px(17.0 * scale))
                            .px(px(6.0 * scale))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(wash)
                            .text_size(px(11.0 * scale))
                            .text_color(muted)
                            .child(badge),
                    )
                })
                .when_some(info, |line, info| {
                    line.child(
                        div()
                            .id(("side-list-info", index))
                            .flex_shrink_0()
                            .p(px(2.0 * scale))
                            .tooltip(note_tooltip(info, scale))
                            .child(
                                svg()
                                    .path("titlebar/info-circle.svg")
                                    .size(px(13.0 * scale))
                                    .text_color(muted),
                            ),
                    )
                }),
        )
        .when_some(description, |column, description| {
            column.child(
                div()
                    .text_size(px(SIDE_LIST_NOTE_TEXT * scale))
                    .line_height(px(NOTE_LINE * scale))
                    .text_color(muted)
                    .child(description),
            )
        })
}

/// Why this chat can't use a choice, when it can't: the row is dimmed and can't be picked.
pub(crate) fn side_list_unavailable(choice: &Value) -> Option<&str> {
    words(&choice["unavailable"])
}

/// A note that wraps inside the list's own small window.
fn note_tooltip(note: String, scale: f32) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let note = note.clone();
        gpui_component::tooltip::Tooltip::element(move |_, _| {
            div()
                .max_w(px(INFO_TOOLTIP_WIDTH * scale))
                .whitespace_normal()
                .line_clamp(gpui_component::tooltip::TOOLTIP_MAX_LINES)
                .text_ellipsis()
                .child(note.clone())
        })
        .build(window, cx)
    }
}

/// Dims a choice's row when this chat can't use it, with the reason on hover.
pub(crate) fn side_list_dimmed(row: Stateful<Div>, choice: &Value, scale: f32) -> Stateful<Div> {
    match side_list_unavailable(choice) {
        Some(reason) => row
            .opacity(0.45)
            .cursor_default()
            .tooltip(note_tooltip(reason.to_owned(), scale)),
        None => row,
    }
}

/// What a screen reader says for a choice: its name, then everything its row says beside it.
pub(crate) fn side_list_choice_spoken(choice: &Value) -> String {
    ["label", "badge", "description", "info", "unavailable"]
        .iter()
        .filter_map(|key| words(&choice[*key]))
        .collect::<Vec<_>>()
        .join(". ")
}

/// A choice's row height, unscaled: `plain` for a bare name, taller with a description.
/// `lines` counts the lines a text wraps to at a width.
pub(crate) fn side_list_choice_height(
    choice: &Value,
    plain: f32,
    lines: &dyn Fn(&str, f32) -> usize,
) -> f32 {
    match words(&choice["description"]) {
        Some(text) => {
            let room = if choice["selected"] == true {
                SIDE_LIST_TEXT_WIDTH - CHECK_WIDTH
            } else {
                SIDE_LIST_TEXT_WIDTH
            };
            DESCRIBED_PAD * 2.0 + LABEL_LINE + lines(text, room) as f32 * NOTE_LINE
        }
        None => plain,
    }
}

/// What [`side_list_divider`] adds above a choice, unscaled.
pub(crate) fn side_list_divider_height(choice: &Value) -> f32 {
    if choice["setApart"] == true {
        DIVIDER_HEIGHT
    } else {
        0.0
    }
}

/// [`side_list_intro`]'s height, unscaled.
pub(crate) fn side_list_intro_height(setting: &Value, lines: &dyn Fn(&str, f32) -> usize) -> f32 {
    words(&setting["intro"]).map_or(0.0, |text| {
        lines(text, SIDE_LIST_TEXT_WIDTH) as f32 * NOTE_LINE + INTRO_PAD
    })
}
