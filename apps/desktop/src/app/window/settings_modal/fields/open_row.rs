//! A row that opens another page of Settings: its icon and name, a quiet line under it only when that
//! says how things stand, then a short value and a chevron at the right edge. The whole row is the button.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::info::{ITEM_GROUP, InfoIcon};
use super::row::{ROW_MIN_HEIGHT, ROW_PADDING_X, ROW_PADDING_Y, SMALL_ICON_ROOM, settings_icon};
use super::steady::skeleton;
use gpui::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

#[derive(Default)]
pub(crate) struct OpenRow {
    pub(crate) icon: Option<AnyElement>,
    pub(crate) title: String,
    /// The title is an app's or an agent's own name, or translated already: it stays as it is.
    pub(crate) named: bool,
    /// What the page is for, behind the (i) after the title.
    pub(crate) about: Option<String>,
    /// How things stand there.
    pub(crate) detail: Option<String>,
    /// How it stands, in one or two words.
    pub(crate) value: Option<String>,
    /// `value` is only its likely one: a skeleton of its size stands there until an answer brings
    /// the real one (fields/steady.rs).
    pub(crate) coming: bool,
}

pub(crate) fn settings_open_row<V: 'static>(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    row: OpenRow,
    open: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    open_row_bound(p, id.into(), row, bind_press(cx, open))
}

fn open_row_bound(
    p: &SettingsPalette,
    id: SharedString,
    row: OpenRow,
    open: BoundPress,
) -> AnyElement {
    let hover = hsla(p.raised_hover);
    let shown =
        |text: String| crate::app::screenshot_mode::masked_string(tr_text(text).to_string());
    let title = match row.named {
        true => row.title,
        false => tr_text(row.title).to_string(),
    };
    let about = row.about.filter(|about| !about.is_empty()).map(|about| {
        InfoIcon::new(p, ElementId::Name(format!("{id}-about").into()), about)
            .label(title.clone())
            .in_group(ITEM_GROUP)
    });
    h_flex()
        .id(id)
        .group(ITEM_GROUP)
        .w_full()
        .min_h(px(ROW_MIN_HEIGHT))
        .px(px(ROW_PADDING_X))
        .py(px(ROW_PADDING_Y))
        .gap(px(SMALL_ICON_ROOM.1))
        .items_center()
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .role(gpui::Role::Button)
        .aria_label(title.clone())
        .on_bound_press(open)
        .children(row.icon.map(|icon| {
            div()
                .flex_shrink_0()
                .size(px(SMALL_ICON_ROOM.0))
                .flex()
                .items_center()
                .justify_center()
                .child(icon)
        }))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .child(
                    h_flex()
                        .min_w_0()
                        .gap(px(4.0))
                        .items_center()
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(14.0))
                                .line_height(px(18.9))
                                .text_color(hsla(p.foreground))
                                .child(crate::app::screenshot_mode::masked_string(title)),
                        )
                        .children(about),
                )
                .children(
                    row.detail
                        .filter(|detail| !detail.is_empty())
                        .map(|detail| {
                            div()
                                .min_w_0()
                                .text_size(px(13.0))
                                .line_height(px(18.2))
                                .text_color(hsla(p.muted))
                                .child(shown(detail))
                        }),
                ),
        )
        .children(row.value.filter(|value| !value.is_empty()).map(|value| {
            let value = div()
                .flex_shrink_0()
                .text_size(px(13.0))
                .text_color(hsla(p.muted))
                .whitespace_nowrap()
                .child(shown(value));
            match row.coming {
                true => skeleton(p, value).flex_shrink_0(),
                false => value,
            }
        }))
        .child(settings_icon("modals/settings/chevron-right.svg", 16.0, p.muted).flex_shrink_0())
        .into_any_element()
}
