//! Selectable list rows for the CLIProxyAPI hub pages (hubs.rs). The accounts' own left list
//! went with the List and detail layout (CDXC:Settings 2026-12-12 in overview.rs).
use super::super::super::super::native_modal_kit::*;
use super::super::super::palette::SettingsPalette;
use super::AccountsTab;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

/// A list row with a plain-text title.
#[allow(clippy::too_many_arguments)]
pub(super) fn list_item(
    p: &SettingsPalette,
    id: SharedString,
    selected: bool,
    leading: AnyElement,
    title: SharedString,
    detail: Option<AnyElement>,
    on_select: impl Fn(&mut AccountsTab, &mut Context<AccountsTab>) + 'static,
    cx: &mut Context<AccountsTab>,
) -> AnyElement {
    let title = div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(title)
        .into_any_element();
    list_item_with_title(p, id, selected, leading, title, detail, on_select, cx)
}

/// A selectable list row: leading mark, title and an optional second line.
#[allow(clippy::too_many_arguments)]
pub(super) fn list_item_with_title(
    p: &SettingsPalette,
    id: SharedString,
    selected: bool,
    leading: AnyElement,
    title: AnyElement,
    detail: Option<AnyElement>,
    on_select: impl Fn(&mut AccountsTab, &mut Context<AccountsTab>) + 'static,
    cx: &mut Context<AccountsTab>,
) -> AnyElement {
    let hover = p.foreground_alpha(0.04);
    h_flex()
        .id(id)
        .w_full()
        .min_h(px(40.0))
        .px(px(8.0))
        .py(px(7.0))
        .gap(px(10.0))
        .items_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .cursor_pointer()
        .when(selected, |this| this.bg(hsla(p.foreground_alpha(0.08))))
        .when(!selected, |this| {
            this.hover(move |this| this.bg(hsla(hover)))
        })
        .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| on_select(page, cx)))
        .child(leading)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(13.0))
                        .line_height(px(17.0))
                        .text_color(hsla(p.foreground))
                        .child(title),
                )
                .children(detail.map(|detail| {
                    div()
                        .min_w_0()
                        .text_size(px(11.5))
                        .line_height(px(15.0))
                        .child(detail)
                })),
        )
        .into_any_element()
}
