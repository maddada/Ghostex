//! The box behind a model picker's ⓘ: what its icons are called, then its hotkeys as key caps.
//! The chat's model menu and Settings' model picker draw this one.
//!
//! CDXC:ModelPicker 2026-12-30 DECISION:
//! User, on the box that explained each icon in a sentence, called ugly: of six looks they picked "Key caps" (Q3810): "Icons with their names on top, hotkeys as real keys below", without the line about higher effort. Only here a key stands in a raised cap: the look was picked with its caps, after the 2026-12-25 "no box, cap or chip" of CDXC:Hotkeys in settings-catalog key_icons.rs, which holds everywhere else.
//! SEE-ALSO: apps/mobile/app/src/chat/native/composer/ModelMenuHelp.tsx (the phone's, without hotkeys).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, Div, FontWeight, Hsla, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Window, div, px, relative, svg,
};

/// With the tooltip's own padding and border the box is 252 wide, as in the picked look.
const CONTENT_WIDTH: f32 = 228.0;
const ICON: f32 = 14.0;
const CAP: f32 = 20.0;

/// One of the card's icons and its short name, in the app's language.
#[derive(Clone)]
pub(crate) struct HelpIcon {
    path: &'static str,
    /// `None`: the box's muted tone.
    color: Option<Hsla>,
    name: &'static str,
}

impl HelpIcon {
    pub(crate) fn new(path: &'static str, name: &'static str) -> Self {
        Self {
            path,
            color: None,
            name,
        }
    }

    pub(crate) fn colored(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

/// Keys, one cap each, and what they do, in the app's language.
#[derive(Clone)]
pub(crate) struct HelpKey {
    keys: &'static [&'static str],
    does: &'static str,
}

impl HelpKey {
    /// `keys` as a hotkey is stored: `up`, `alt`, `enter`.
    pub(crate) fn new(keys: &'static [&'static str], does: &'static str) -> Self {
        Self { keys, does }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct HelpLook {
    pub(crate) text: Hsla,
    pub(crate) muted: Hsla,
    /// The surface's contrast colour, washed for the caps and the divider.
    pub(crate) ink: Hsla,
    pub(crate) scale: f32,
    /// Whose keyboard the caps are for: a Mac's signs or the names on a Windows or Linux one.
    pub(crate) mac: bool,
}

/// The ⓘ's tooltip.
pub(crate) fn icons_and_keys(
    icons: Vec<HelpIcon>,
    keys: Vec<HelpKey>,
    look: HelpLook,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let (icons, keys) = (icons.clone(), keys.clone());
        gpui_component::tooltip::Tooltip::element(move |_, _| help_box(&icons, &keys, look))
            .build(window, cx)
    }
}

/// The same for a screen reader.
pub(crate) fn icons_and_keys_spoken(
    icons: &[HelpIcon],
    keys: &[HelpKey],
    mac: bool,
) -> SharedString {
    let key = |key: &HelpKey| {
        let names = key
            .keys
            .iter()
            .map(|key| {
                ghostex_settings_catalog::key_icons::key_words(
                    &crate::hotkey_label::hotkey_chord_label(key, mac),
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        format!("{}: {}", names.trim(), key.does)
    };
    icons
        .iter()
        .map(|icon| icon.name.to_owned())
        .chain(keys.iter().map(key))
        .collect::<Vec<_>>()
        .join(". ")
        .into()
}

fn help_box(icons: &[HelpIcon], keys: &[HelpKey], look: HelpLook) -> Div {
    let at = |size: f32| px(size * look.scale);
    let icon_rows = icons.chunks(2).map(|pair| {
        div()
            .flex()
            .gap(at(12.0))
            .children(pair.iter().map(|icon| help_icon(icon, look)))
            // A lone last icon keeps to its column.
            .when(pair.len() == 1, |row| row.child(div().flex_1().min_w_0()))
    });
    div()
        .w(at(CONTENT_WIDTH))
        .py(at(2.0))
        .flex()
        .flex_col()
        .text_size(at(12.0))
        .line_height(relative(1.2))
        .text_color(look.text)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(at(9.0))
                .pb(at(10.0))
                .mb(at(6.0))
                .border_b_1()
                .border_color(look.ink.opacity(0.1))
                .children(icon_rows),
        )
        .children(keys.iter().map(|key| {
            div()
                .min_h(at(26.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(at(8.0))
                .child(div().min_w_0().whitespace_normal().child(key.does))
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .gap(at(3.0))
                        .children(key.keys.iter().map(|key| key_cap(key, look))),
                )
        }))
}

fn help_icon(icon: &HelpIcon, look: HelpLook) -> Div {
    let at = |size: f32| px(size * look.scale);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(at(8.0))
        .child(
            svg()
                .path(icon.path)
                .size(at(ICON))
                .flex_shrink_0()
                .text_color(icon.color.unwrap_or(look.muted)),
        )
        .child(div().min_w_0().whitespace_normal().child(icon.name))
}

/// A raised key.
fn key_cap(key: &str, look: HelpLook) -> AnyElement {
    let at = |size: f32| px(size * look.scale);
    div()
        .min_w(at(CAP))
        .h(at(CAP))
        .px(at(5.0))
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .rounded(at(5.0))
        .bg(look.ink.opacity(0.09))
        .border_1()
        .border_b_2()
        .border_color(look.ink.opacity(0.13))
        .text_size(at(11.0))
        .line_height(relative(1.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(crate::hotkey_label::hotkey_chord_label(key, look.mac))
        .into_any_element()
}
