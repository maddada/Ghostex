//! The pieces of the simple pages: a card of rows, a row with its small line, a switch row, a round
//! button. A row's small line says how it stands; what explains the row is behind the (i) after its
//! name, as everywhere in Settings (fields/info.rs).

use super::super::super::native_modal_kit::*;
use super::super::fields::{
    ITEM_GROUP, explained, settings_icon, settings_switch, skeleton, waiting_bar, waiting_name,
};
use super::super::palette::SettingsPalette;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Rgba, Role, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::{h_flex, v_flex};

const CARD_RADIUS: f32 = UI_RADIUS_CHAT;
const ROW_HEIGHT: f32 = 58.0;
const ROW_PADDING: f32 = 18.0;

/// Rows between hairlines in one outlined card.
pub(crate) fn air_card(p: &SettingsPalette, rows: Vec<Stateful<Div>>) -> Div {
    let last = rows.len().saturating_sub(1);
    // A hovered row's fill keeps to the card's round corners.
    let inner = px(CARD_RADIUS - 1.0);
    v_flex()
        .w_full()
        .flex_shrink_0()
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(hsla(p.hairline))
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            row.when(index == 0, |row| row.rounded_t(inner))
                .when(index == last, |row| row.rounded_b(inner))
                .when(index > 0, |row| {
                    row.border_t_1().border_color(hsla(p.hairline))
                })
        }))
}

/// A row's name, with what it is for behind an (i) and its small line under it.
pub(crate) struct RowText {
    title: SharedString,
    about: Option<SharedString>,
    line: Option<SharedString>,
}

impl RowText {
    /// Words of the app, shown in the user's language.
    pub(crate) fn new(title: &'static str) -> Self {
        Self::plain(tr_text(title))
    }

    /// A name someone gave.
    pub(crate) fn plain(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            about: None,
            line: None,
        }
    }

    /// What explains the row.
    pub(crate) fn about(mut self, about: impl Into<SharedString>) -> Self {
        self.about = Some(about.into());
        self
    }

    /// How the row stands.
    pub(crate) fn line(mut self, line: impl Into<SharedString>) -> Self {
        self.line = Some(tr_text(line));
        self
    }
}

pub(crate) fn air_row(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    lead: Option<AnyElement>,
    text: RowText,
    end: Option<AnyElement>,
) -> Stateful<Div> {
    let id = id.into();
    let title = match text.about {
        Some(about) => explained(p, id.clone(), text.title, about),
        None => text.title.into_any_element(),
    };
    let text = v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(1.0))
        .child(
            div()
                .text_size(px(14.5))
                .line_height(px(20.0))
                .text_color(hsla(p.foreground))
                .child(title),
        )
        .children(text.line.map(|line| air_small(p, line)));
    air_row_with(id, lead, text, end)
}

fn air_row_with(
    id: impl Into<SharedString>,
    lead: Option<AnyElement>,
    text: Div,
    end: Option<AnyElement>,
) -> Stateful<Div> {
    h_flex()
        .id(id.into())
        .group(ITEM_GROUP)
        .w_full()
        .min_h(px(ROW_HEIGHT))
        .px(px(ROW_PADDING))
        .py(px(9.0))
        .gap(px(14.0))
        .items_center()
        .children(lead)
        .child(text)
        .children(end.map(|end| div().flex_shrink_0().child(end)))
}

/// An [`air_row`] that is still to come, in its size: a quiet block for its picture, bars for its name
/// and the line under it, and one for its end (fields/steady.rs).
pub(crate) fn air_row_to_come(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    index: usize,
) -> Stateful<Div> {
    let block = skeleton(p, div().size(px(20.0))).into_any_element();
    let text = v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(1.0))
        .child(waiting_name(p, index, 20.0))
        .child(waiting_bar(p, 168.0, 18.0));
    let end = waiting_bar(p, 110.0, 18.0).into_any_element();
    air_row_with(id, Some(block), text, Some(end))
}

/// Small quiet words.
pub(crate) fn air_small(p: &SettingsPalette, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.5))
        .line_height(px(18.0))
        .text_color(hsla(p.muted))
        .child(crate::app::window::native_modal_kit::tr_text(text))
}

/// The sentence at the top of a page.
pub(crate) fn air_intro(p: &SettingsPalette, text: impl Into<SharedString>) -> Div {
    div()
        .w_full()
        .text_size(px(14.0))
        .line_height(px(21.0))
        .text_color(hsla(p.muted))
        .child(tr_text(text))
}

/// The name of a second group of rows.
pub(crate) fn air_heading(p: &SettingsPalette, text: &'static str) -> Div {
    div()
        .w_full()
        .pt(px(6.0))
        .text_size(px(14.5))
        .line_height(px(20.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(p.foreground))
        .child(tr_text(text))
}

/// A row with a switch, pressed anywhere.
pub(crate) fn air_switch_row<V: 'static>(
    p: &SettingsPalette,
    id: &'static str,
    text: RowText,
    on: bool,
    save: impl Fn(&mut V, bool, &mut Window, &mut Context<V>) + 'static,
    cx: &Context<V>,
) -> Stateful<Div> {
    let label = text.title.clone();
    let press = bind_press(cx, move |page: &mut V, window, cx| {
        save(page, !on, window, cx)
    });
    let toggle = RowToggle {
        press,
        switch: Some(RowSwitchA11y {
            label,
            checked: on,
            accessibility_id: Some(id.into()),
        }),
    };
    air_row(p, id, None, text, Some(settings_switch(p, on, false))).switch_row_press(
        switch_row_wash(p.foreground),
        false,
        toggle,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PillKind {
    /// The one thing the page asks for.
    Main,
    Plain,
    /// It takes something away.
    Danger,
    Off,
}

/// A round button.
pub(crate) fn air_pill(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    picture: Option<&'static str>,
    kind: PillKind,
    press: BoundPress,
) -> AnyElement {
    let label = tr_text(label);
    let (fill, hover) = match kind {
        PillKind::Main => (0.16, 0.22),
        PillKind::Danger => (0.0, 0.07),
        _ => (0.09, 0.14),
    };
    let ink = match kind {
        PillKind::Danger => p.destructive,
        _ => p.foreground,
    };
    let hover = p.foreground_alpha(hover);
    let pressed = p.foreground_alpha(0.26);
    let ring = ui_focus_ring(p.ring);
    let off = kind == PillKind::Off;
    h_flex()
        .id(id.into())
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_shrink_0()
        .h(px(34.0))
        .px(px(15.0))
        .gap(px(7.0))
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(hsla(p.foreground_alpha(fill)))
        .text_size(px(13.5))
        .text_color(hsla(ink))
        .whitespace_nowrap()
        .when(kind == PillKind::Main, |pill| {
            pill.font_weight(FontWeight::MEDIUM)
        })
        .children(picture.map(|picture| settings_icon(picture, 15.0, ink)))
        .child(label)
        .map(|pill| {
            if off {
                return pill.opacity(0.5).into_any_element();
            }
            pill.cursor_pointer()
                .focusable()
                .tab_stop(true)
                .hover(move |pill| pill.bg(hsla(hover)))
                .active(move |pill| pill.bg(hsla(pressed)))
                .focus_visible(move |pill| pill.shadow(ring.clone()))
                .on_bound_press(stopping_press(press))
                .into_any_element()
        })
}

/// A dot with its word: On, Ready, Off since Monday.
pub(crate) fn air_status(
    p: &SettingsPalette,
    on: bool,
    text: impl Into<SharedString>,
) -> AnyElement {
    let dot: Rgba = if on {
        p.modal.success
    } else {
        p.foreground_alpha(0.3)
    };
    h_flex()
        .items_center()
        .gap(px(7.0))
        .child(div().size(px(7.0)).rounded_full().bg(hsla(dot)))
        .child(air_small(p, tr_text(text)))
        .into_any_element()
}
