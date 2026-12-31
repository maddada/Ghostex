//! The run's small shared pieces: its buttons with their keys, and a key's cap.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div,
};
use gpui_component::h_flex;
use gpui_component::tooltip::ManagedTooltipExt as _;

use crate::app::native_inbox::parts::{ROW_TEXT, at, icon_at};
use crate::app::window::native_modal_kit::{
    ButtonFills, MODAL_RADIUS_CONTROL, ModalPalette, hsla, neutral_button_fills,
    primary_button_fills_for, rgba_of, ui_focus_ring_inset, ui_hover_wash,
};
use crate::app::window::toast::UndoClock;

/// The key Settings > Hotkeys gives an action, as its button shows it.
pub(super) fn key_of(hotkey: &str) -> String {
    crate::app::hotkeys::gpui_configured_hotkey_label(hotkey).unwrap_or_default()
}

/// A key as the chat's Catch up draws it: a hotkey of key icons on its own, a letter or a number in a cap.
pub(super) fn key_cap(key: &str, p: &ModalPalette) -> Div {
    let label = crate::hotkey_label::key_cap_label(key);
    if label.contains(ghostex_settings_catalog::key_icons::is_key_icon) {
        return div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_size(at(12.5))
            .text_color(hsla(p.muted))
            .child(label);
    }
    h_flex()
        .flex_shrink_0()
        .justify_center()
        .min_w(at(18.0))
        .h(at(18.0))
        .px(at(4.0))
        .rounded(at(4.0))
        .border_1()
        .border_color(hsla(rgba_of(p.foreground, 0.2)))
        .text_size(at(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(p.muted))
        .child(label)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Look {
    Plain,
    Primary,
    /// No fill until the pointer is on it.
    Quiet,
}

/// A button of the run; the caller adds its click.
#[derive(Clone)]
pub(super) struct RunButton {
    pub(super) icon: Option<&'static str>,
    /// The picture stands in the word's place, which only a screen reader says.
    wordless: bool,
    pub(super) label: SharedString,
    pub(super) key: String,
    pub(super) menu: bool,
    pub(super) look: Look,
    pub(super) tip: SharedString,
    /// The countdown along its bottom edge, on an Undo that runs out.
    clock: Option<UndoClock>,
    off: bool,
}

impl RunButton {
    pub(super) fn new(label: impl Into<SharedString>) -> Self {
        Self {
            icon: None,
            wordless: false,
            label: label.into(),
            key: String::new(),
            menu: false,
            look: Look::Plain,
            tip: SharedString::default(),
            clock: None,
            off: false,
        }
    }

    pub(super) fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub(super) fn only(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self.wordless = true;
        self.key = String::new();
        self
    }

    pub(super) fn clock(mut self, clock: Option<UndoClock>) -> Self {
        self.clock = clock;
        self
    }

    pub(super) fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    pub(super) fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }

    pub(super) fn menu(mut self) -> Self {
        self.menu = true;
        self
    }

    pub(super) fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = tip.into();
        self
    }

    /// There is nothing to press: it keeps its place and takes no pointer.
    pub(super) fn off(mut self) -> Self {
        self.off = true;
        self.tip = SharedString::default();
        self
    }

    pub(super) fn draw(self, id: impl Into<ElementId>, p: &ModalPalette) -> Stateful<Div> {
        let clear = rgba_of(p.foreground, 0.0);
        let wash = ui_hover_wash(p.foreground);
        let fills = match self.look {
            Look::Plain => neutral_button_fills(p.light),
            Look::Primary => primary_button_fills_for(p.light),
            Look::Quiet => ButtonFills {
                rest: clear,
                hover: wash,
                pressed: wash,
            },
        };
        let ring = p.focus_border;
        let ink = if self.look == Look::Quiet {
            p.muted
        } else {
            p.foreground
        };
        let tip = self.tip.clone();
        h_flex()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(self.label.clone())
            .flex_shrink_0()
            .h(at(30.0))
            .px(at(11.0))
            .gap(at(7.0))
            .relative()
            .rounded(at(MODAL_RADIUS_CONTROL))
            .bg(hsla(fills.rest))
            .when(!self.off, |button| {
                button
                    .tab_index(0)
                    .focus_visible(move |button| button.shadow(ui_focus_ring_inset(ring)))
                    .hover(move |button| button.bg(hsla(fills.hover)))
                    .active(move |button| button.bg(hsla(fills.pressed)))
                    .cursor_pointer()
            })
            .text_size(at(ROW_TEXT))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .text_color(hsla(ink))
            .when_some(self.icon, |button, icon| {
                button.child(match self.wordless {
                    true => icon_at(icon, 16.0, p.foreground),
                    false => icon_at(icon, 14.0, p.muted),
                })
            })
            .when(!self.wordless, |button| {
                button.child(div().min_w_0().truncate().child(self.label))
            })
            .when(!self.key.is_empty(), |button| {
                button.child(key_cap(&self.key, p))
            })
            .when(self.menu, |button| {
                button.child(icon_at("titlebar/chevron-down.svg", 13.0, p.muted))
            })
            .children((self.clock).map(|clock| clock.bar(at(MODAL_RADIUS_CONTROL), hsla(ink))))
            .when(!tip.is_empty(), |button| {
                button.managed_tooltip_at(gpui_component::Placement::Bottom, move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                })
            })
    }
}

/// A check or its empty box, for a project or an answer that can be ticked.
pub(super) fn tick_box(on: bool, p: &ModalPalette) -> AnyElement {
    div()
        .flex_shrink_0()
        .size(at(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(at(4.0))
        .border_1()
        .border_color(hsla(if on {
            p.foreground
        } else {
            rgba_of(p.muted, 0.6)
        }))
        .when(on, |mark| {
            mark.bg(hsla(p.foreground)).child(icon_at(
                "titlebar/check-bold.svg",
                12.0,
                p.background,
            ))
        })
        .into_any_element()
}
