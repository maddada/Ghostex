//! The code two screens show so a person can check they mean each other: one box for each
//! character, the same everywhere it shows.
//!
//! CDXC:Security 2026-12-26 DECISION:
//! User: "we should never use these words we should show a code instead people are confused by
//! these words thingy (always do this even for ghostex max ...) ... show the characters of the code
//! nice way pls". Every place shows the code in these boxes. Words show only while one of the two
//! has a Ghostex from before the code (13.7.0) and can show nothing else, with a line that says to
//! update it.
//! SEE-ALSO: `PairingCode.tsx` in the phone app and `code_boxes` in server/src/ghostex_cli/code_boxes.rs.

use super::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::h_flex;

/// How big a code shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CodeSize {
    /// The question of a window or card.
    Big,
    /// A row that asks, in Settings.
    Row,
    /// Beside a line of text in a list.
    Small,
}

/// A box's width and height, its text's size and line, and the gap between two boxes.
fn box_size(size: CodeSize, characters: usize) -> (f32, f32, f32, f32, f32) {
    match size {
        // Two groups of three fit the same window as four characters.
        CodeSize::Big if characters > 4 => (50.0, 58.0, 27.0, 33.0, 7.0),
        CodeSize::Big => (64.0, 64.0, 28.0, 34.0, 10.0),
        CodeSize::Row => (36.0, 42.0, 20.0, 24.0, 6.0),
        CodeSize::Small => (22.0, 26.0, 14.0, 18.0, 4.0),
    }
}

/// What a screen reader says: each character by itself.
fn spoken(code: &str) -> String {
    let characters: Vec<String> = code.chars().map(String::from).collect();
    format!("PIN: {}", characters.join(", "))
}

/// The code to compare: one box for each character of `pin`, or the words of a Ghostex from
/// before the code.
pub(crate) fn pairing_code_boxes(
    p: &ModalPalette,
    pin: Option<&str>,
    words: &[String],
    size: CodeSize,
) -> AnyElement {
    match pin.map(str::trim).filter(|pin| !pin.is_empty()) {
        Some(pin) => pairing_pin(p, pin, size),
        None => older_words(p, words, size),
    }
}

/// [`pairing_code_boxes`] for what this app keeps of its own ask, a PIN or a Ghostex from before the code's words with
/// spaces between them (`owner_security::own_ask_words`).
pub(crate) fn own_ask_boxes(p: &ModalPalette, shown: &str, size: CodeSize) -> AnyElement {
    let words: Vec<String> = shown.split_whitespace().map(str::to_string).collect();
    pairing_code_boxes(p, own_ask_is_pin(shown).then_some(shown), &words, size)
}

pub(crate) fn own_ask_is_pin(shown: &str) -> bool {
    shown.split_whitespace().count() == 1
}

/// One box for each character of `pin`, six of them in two groups. Broadcast mode shows dots.
pub(crate) fn pairing_pin(p: &ModalPalette, pin: &str, size: CodeSize) -> AnyElement {
    let hidden = crate::app::screenshot_mode::screenshot_mode_on();
    let characters: Vec<char> = pin.trim().chars().collect();
    let (width, height, text, line, gap) = box_size(size, characters.len());
    let group = if characters.len() > 4 { 3 } else { 4 };
    let label = if hidden {
        "PIN hidden in Broadcast mode".to_string()
    } else {
        spoken(pin.trim())
    };
    h_flex()
        .id("pairing-code")
        .role(gpui::Role::Group)
        .aria_label(label)
        .min_w_0()
        .when(size != CodeSize::Small, |row| row.w_full().justify_center())
        .gap(px(gap))
        .children(
            characters
                .into_iter()
                .enumerate()
                .map(|(index, character)| {
                    div()
                        // The boxes get narrower together where the window is.
                        .w(px(width))
                        .flex_shrink(1.)
                        .min_w_0()
                        .h(px(height))
                        .when(index > 0 && index % group == 0, |tile| {
                            tile.ml(px(gap * 2.0))
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(MODAL_RADIUS_CONTROL))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .bg(hsla(p.raised))
                        .font_family(MODAL_MONO_FONT)
                        .text_size(px(text))
                        .line_height(px(line))
                        .font_weight(FontWeight::BOLD)
                        .text_color(hsla(p.foreground))
                        .child(if hidden { '•' } else { character }.to_string())
                }),
        )
        .into_any_element()
}

/// The words of a Ghostex from before the code, side by side in boxes.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: the plan's inventory lists the pairing check among
/// what leaks on a stream, and OrcDev's answer for seeing a hidden value is "Turn Broadcast mode
/// off. No hover or click reveal.", so while it is on each box shows dots; to compare, the user
/// turns Broadcast mode off.
fn older_words(p: &ModalPalette, words: &[String], size: CodeSize) -> AnyElement {
    let hidden = crate::app::screenshot_mode::screenshot_mode_on();
    let (height, text, line) = match size {
        CodeSize::Big => (64.0, 24.0, 30.0),
        CodeSize::Row => (40.0, 17.0, 22.0),
        CodeSize::Small => (26.0, 13.0, 18.0),
    };
    h_flex()
        .min_w_0()
        .when(size != CodeSize::Small, |row| row.w_full())
        .gap(px(if size == CodeSize::Small { 4.0 } else { 8.0 }))
        .children(words.iter().map(|word| {
            div()
                .when(size != CodeSize::Small, |tile| {
                    tile.flex_1().flex_basis(px(0.0))
                })
                .when(size == CodeSize::Small, |tile| tile.px(px(8.0)))
                .min_w_0()
                .h(px(height))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.raised))
                .text_size(px(text))
                .line_height(px(line))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(p.foreground))
                .overflow_hidden()
                .child(if hidden {
                    "•••••".to_string()
                } else {
                    word.clone()
                })
        }))
        .into_any_element()
}

/// The one line under the code (or an older Ghostex's words) of a question asked here.
pub(crate) fn pairing_check_sentence(phone: bool, has_pin: bool) -> String {
    match (phone, has_pin) {
        (true, true) => "Approve only if your phone shows the same PIN.".to_string(),
        (false, true) => "Approve only if that computer shows the same PIN.".to_string(),
        (true, false) => format!(
            "{} {}",
            ghostex_i18n::tr("Approve only if your phone shows the same words."),
            older_shows_words()
        ),
        (false, false) => format!(
            "{} {}",
            ghostex_i18n::tr("Approve only if that computer shows the same words."),
            older_shows_words()
        ),
    }
}

/// Said beside words this computer shows because `computer`, which it asks, has an older Ghostex.
pub(crate) fn older_there(computer: &str) -> String {
    ghostex_i18n::tr_args(
        "{name} has an older Ghostex, so both show words. Update Ghostex there to get a PIN instead.",
        &[("name", computer)],
    )
}

/// [`older_there`] where it isn't known which of the two is older (`plain_ask::OLDER_SHOWS_WORDS`).
pub(crate) fn older_shows_words() -> &'static str {
    ghostex_i18n::tr(
        "One of the two has an older Ghostex, so both show words. Update it to get a PIN instead.",
    )
}

/// The answer beside Approve wherever the code shows: Deny, as on every other approval (the
/// approval cards page: "Approve and Deny, nothing else").
pub(crate) fn pairing_deny_label(_phone: bool) -> &'static str {
    "Deny"
}
