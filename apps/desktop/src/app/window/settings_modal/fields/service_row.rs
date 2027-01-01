//! A row of a service or a plan: its mark, its name, a quiet line that starts with a status dot,
//! the price and the last control, whose place is as wide in every row, so prices line up
//! (Settings > Media Gen).
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::super::store::{SettingsStore, post_store_message};
use super::row::{
    ListItemStatus, ROW_GAP, ROW_MIN_HEIGHT, ROW_PADDING_X, ROW_PADDING_Y, settings_icon,
    tooltip_text,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// The mark before a name.
pub(crate) const SERVICE_MARK: f32 = 18.0;
const MARK_GAP: f32 = 14.0;
/// The least room a name and its line get before the price and the control go under them.
const TEXT_ROOM: f32 = 220.0;
/// The same for a row without a price: a switch still fits beside it, a button goes under it.
const TEXT_ROOM_ALONE: f32 = 150.0;
/// The least width of the last control's place beside a price ("Paste Key…", or a ⋯ at its right
/// end).
const ACTION_WIDTH: f32 = 104.0;
const PRICE_WIDTH: f32 = 150.0;

pub(crate) struct ServiceRow {
    id: SharedString,
    mark: AnyElement,
    name: AnyElement,
    info: Option<AnyElement>,
    status: Option<ListItemStatus>,
    line: AnyElement,
    price: Option<(AnyElement, AnyElement)>,
    action: Option<AnyElement>,
    action_width: f32,
}

impl ServiceRow {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        mark: AnyElement,
        name: impl IntoElement,
        line: impl Into<SharedString>,
    ) -> Self {
        let line: SharedString = line.into();
        Self {
            id: id.into(),
            mark,
            name: name.into_any_element(),
            info: None,
            status: None,
            line: ghostex_i18n::tr(&line).to_string().into_any_element(),
            price: None,
            action: None,
            action_width: ACTION_WIDTH,
        }
    }

    /// The (i) beside the name.
    pub(crate) fn info(mut self, info: AnyElement) -> Self {
        self.info = Some(info);
        self
    }

    /// Stands in place of the quiet line while that is still to come (fields/steady.rs).
    pub(crate) fn line_to_come(mut self, line: AnyElement) -> Self {
        self.line = line;
        self
    }

    /// The dot the quiet line starts with; a service that isn't set up has none.
    pub(crate) fn status(mut self, status: Option<ListItemStatus>) -> Self {
        self.status = status;
        self
    }

    /// What one costs, and a second price under it.
    pub(crate) fn price(mut self, price: impl IntoElement, under: impl IntoElement) -> Self {
        self.price = Some((price.into_any_element(), under.into_any_element()));
        self
    }

    /// The last control. Its label is longer in some languages, so it goes under the price when a
    /// narrow window has no room for both.
    pub(crate) fn action(mut self, action: AnyElement) -> Self {
        self.action = Some(action);
        self
    }

    /// The widest last control any of the rows can have, in the app's language. A smaller one (a ⋯)
    /// takes as much room, so the prices of all rows stand under each other, also in a narrow window
    /// where the control goes under the price.
    pub(crate) fn action_width(mut self, width: f32) -> Self {
        self.action_width = width.max(ACTION_WIDTH);
        self
    }

    pub(crate) fn render(self, p: &SettingsPalette) -> AnyElement {
        let muted = hsla(p.muted);
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(4.0))
            .child(
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(14.0))
                    .line_height(px(18.9))
                    .text_color(hsla(p.foreground))
                    .child(self.name)
                    .children(self.info),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .items_start()
                    .gap(px(7.0))
                    .text_size(px(13.0))
                    .line_height(px(18.2))
                    .text_color(muted)
                    .children(self.status.map(|status| {
                        div()
                            .flex_shrink_0()
                            // The middle of the line's first row of text.
                            .mt(px(6.0))
                            .size(px(6.0))
                            .rounded_full()
                            .bg(hsla(status.dot_color(p)))
                    }))
                    .child(div().min_w_0().flex_1().child(self.line)),
            );
        let priced = self.price.is_some();
        let action_width = self.action_width;
        let text_room = if priced { TEXT_ROOM } else { TEXT_ROOM_ALONE };
        let room = text_room + SERVICE_MARK + MARK_GAP;
        let price = self.price.map(|(price, under)| {
            v_flex()
                .min_w(px(PRICE_WIDTH))
                .items_end()
                .gap(px(2.0))
                .text_size(px(14.0))
                .line_height(px(18.9))
                .text_color(hsla(p.foreground))
                .child(price)
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(muted)
                        .child(under),
                )
        });
        let end = (price.is_some() || self.action.is_some()).then(|| {
            h_flex()
                .flex_shrink_0()
                .max_w_full()
                .ml_auto()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap_x(px(14.0))
                .gap_y(px(8.0))
                .children(price)
                .children(self.action.map(|action| {
                    h_flex()
                        .when(priced, |this| this.min_w(px(action_width)))
                        .justify_end()
                        .gap(px(8.0))
                        .child(action)
                }))
        });
        h_flex()
            .id(self.id)
            .w_full()
            .min_h(px(ROW_MIN_HEIGHT))
            .px(px(ROW_PADDING_X))
            .py(px(ROW_PADDING_Y))
            .flex_wrap()
            .items_center()
            .gap_x(px(ROW_GAP))
            .gap_y(px(8.0))
            .child(
                h_flex()
                    .flex_1()
                    .flex_basis(px(room))
                    .min_w_0()
                    .items_center()
                    .gap(px(MARK_GAP))
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(SERVICE_MARK))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(self.mark),
                    )
                    .child(text),
            )
            .children(end)
            .into_any_element()
    }
}

/// A plain icon as a row's mark.
pub(crate) fn service_mark(p: &SettingsPalette, icon: &'static str) -> AnyElement {
    settings_icon(icon, SERVICE_MARK, p.muted).into_any_element()
}

/// A service's name as the link to its homepage: underlined with an arrow, in the text's own
/// colour (CDXC:CloudBoxes 2026-12-26 on `homepage_link` in tabs/cloud_boxes.rs). Its tooltip and
/// its name for a screen reader say which site.
pub(crate) fn service_link<V: 'static>(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    name: &'static str,
    url: &'static str,
    store: &Entity<SettingsStore>,
    cx: &mut Context<V>,
) -> AnyElement {
    let address = url
        .trim_start_matches("https://")
        .trim_start_matches("www.");
    let ring = ui_focus_ring_inset(p.ring);
    let store = store.clone();
    h_flex()
        .id(id.into())
        .role(gpui::Role::Link)
        .aria_label(format!("{name}, {address}"))
        .focusable()
        .tab_stop(true)
        .focus_visible(move |this| this.rounded(px(4.0)).shadow(ring))
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
            window.prevent_default()
        })
        .flex_shrink_0()
        .items_center()
        .gap(px(2.0))
        .border_b_1()
        .border_color(hsla(p.foreground))
        .cursor_pointer()
        .child(name)
        .child(settings_icon(
            "modals/settings/arrow-up-right.svg",
            14.0,
            p.foreground,
        ))
        .tooltip(tooltip_text(address))
        .on_click(cx.listener(move |_, _, _, cx| open_page(&store, url, cx)))
        .into_any_element()
}

/// Opens `url` in the user's browser.
pub(crate) fn open_page(store: &Entity<SettingsStore>, url: &str, cx: &mut gpui::App) {
    post_store_message(store, json!({ "type": "openExternalUrl", "url": url }), cx);
}
