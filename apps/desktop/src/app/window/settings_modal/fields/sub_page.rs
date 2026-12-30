//! The title row of a page opened from a row of a Settings page: the way back on a quiet line, then
//! what the page is about (its logo and name) with its own controls at the right edge.
//!
//! CDXC:Settings 2026-12-28 DECISION:
//! User, on the Agents page layouts: picked "A. Its own page" for "Where should an agent's other
//! settings open?" (each with its picture): a row of a list opens a page of its own, with Back,
//! instead of unfolding inside the list.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::{settings_icon, take_unread};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

const ARROW_LEFT: &str = "modals/add-project/arrow-left.svg";

/// What the title row shows: `back` names the list it returns to.
pub(crate) struct SubPageHeader {
    pub(crate) id: SharedString,
    pub(crate) back: SharedString,
    pub(crate) icon: Option<AnyElement>,
    pub(crate) title: SharedString,
    /// Small tags right after the title (Custom).
    pub(crate) tag: Option<AnyElement>,
    /// One quiet line under the title. What `say_unread` said before the header was made takes its
    /// place.
    pub(crate) note: Option<SharedString>,
    pub(crate) controls: Vec<AnyElement>,
}

pub(crate) fn sub_page_header<V: 'static>(
    p: &SettingsPalette,
    header: SubPageHeader,
    on_back: impl Fn(&mut V, &mut gpui::Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let hover = p.foreground;
    let back = ghostex_i18n::tr(&header.back).to_string();
    // Without a note the line fits in the row's own height (26 and 14 are its 40).
    let unread_height = if header.note.is_some() { 18.0 } else { 14.0 };
    let unread = take_unread(cx);
    let note = header.note.filter(|_| unread.is_none());
    v_flex()
        .w_full()
        .px(px(2.0))
        .gap(px(10.0))
        .child(
            h_flex()
                .id(SharedString::from(format!("{}-back", header.id)))
                .role(gpui::Role::Button)
                .aria_label(SharedString::from(ghostex_i18n::tr_args(
                    "Back to {page}",
                    &[("page", &back)],
                )))
                .self_start()
                .min_h(px(24.0))
                .gap(px(6.0))
                .items_center()
                .cursor_pointer()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .hover(move |this| this.text_color(hsla(hover)))
                .on_press(cx, on_back)
                .child(settings_icon(ARROW_LEFT, 14.0, p.muted).flex_shrink_0())
                .child(back),
        )
        .child(
            h_flex()
                .w_full()
                .min_h(px(40.0))
                .flex_wrap()
                .gap_x(px(12.0))
                .gap_y(px(8.0))
                .items_center()
                .children(header.icon)
                .child(
                    v_flex()
                        .flex_1()
                        .flex_basis(px(160.0))
                        .min_w_0()
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(20.0))
                                        .line_height(px(26.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(hsla(p.foreground))
                                        .child(header.title),
                                )
                                .children(header.tag),
                        )
                        .children(unread.map(|line| {
                            h_flex()
                                .w_full()
                                .h(px(unread_height))
                                .items_center()
                                .child(line)
                        }))
                        .when_some(note, |this, note| {
                            this.child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .text_color(hsla(p.muted))
                                    .child(note),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap(px(10.0))
                        .items_center()
                        .children(header.controls),
                ),
        )
        .into_any_element()
}
