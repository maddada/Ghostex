//! The preview at the right of the list: the messages of the selected chat, at the message the row
//! was found by, or at the end of the chat (gx-core quick_access/preview.rs).
use super::model::{QuickAccessPreview, QuickAccessPreviewMessage};
use super::palette::{
    QUICK_ACCESS_ITEM_FONT_SIZE, QUICK_ACCESS_META_FONT_SIZE, QUICK_ACCESS_ROW_RADIUS,
    QuickAccessPalette, hsla,
};
use super::rows::{hit_style, styled_ranges};
use crate::app::screenshot_mode::masked_string;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, div, px,
};
use gpui_component::{h_flex, v_flex};

/// What the window's own width leaves for the preview; at least two fifths of it.
const LIST_WIDTH: f32 = 610.0;
const PREVIEW_SHARE: f32 = 0.42;

pub(super) fn preview_width(window_width: f32) -> f32 {
    (window_width - LIST_WIDTH).max(window_width * PREVIEW_SHARE)
}

/// Where a preview just shown stands: the message that was found, else the end of the chat.
pub(super) fn stand_at_found(preview: &QuickAccessPreview, scroll: &ScrollHandle) {
    match preview.messages.iter().position(|message| message.found) {
        // The line over the messages is a child of the scroller too.
        Some(at) => scroll.scroll_to_top_of_item(at + usize::from(preview.earlier)),
        None => scroll.scroll_to_bottom(),
    }
}

pub(super) fn quick_access_preview(
    p: &QuickAccessPalette,
    preview: &QuickAccessPreview,
    scroll: &ScrollHandle,
    width: f32,
) -> AnyElement {
    let more = |text: &'static str| {
        div()
            .w_full()
            .py(px(2.0))
            .text_center()
            .text_size(px(11.0))
            .line_height(px(16.0))
            .text_color(hsla(p.muted))
            .child(text)
    };
    v_flex()
        .id("quick-access-preview")
        .flex_shrink_0()
        .w(px(width))
        .h_full()
        .min_h_0()
        .border_l_1()
        .border_color(hsla(p.hairline))
        .children((!preview.title.is_empty()).then(|| {
            v_flex()
                .flex_shrink_0()
                .w_full()
                .px(px(14.0))
                .pt(px(10.0))
                .pb(px(8.0))
                .gap(px(1.0))
                .child(
                    div()
                        .truncate()
                        .text_size(px(QUICK_ACCESS_ITEM_FONT_SIZE))
                        .line_height(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(p.foreground))
                        .child(SharedString::from(masked_string(&preview.title))),
                )
                .children((!preview.detail.is_empty()).then(|| {
                    div()
                        .truncate()
                        .text_size(px(QUICK_ACCESS_META_FONT_SIZE))
                        .line_height(px(17.0))
                        .text_color(hsla(p.muted))
                        .child(SharedString::from(masked_string(&preview.detail)))
                }))
        }))
        .child(if preview.messages.is_empty() {
            div()
                .flex_1()
                .px(px(14.0))
                .pt(px(24.0))
                .text_center()
                .text_size(px(QUICK_ACCESS_ITEM_FONT_SIZE))
                .text_color(hsla(p.muted))
                .child(SharedString::from(if preview.loading {
                    String::new()
                } else {
                    preview.note.clone()
                }))
                .into_any_element()
        } else {
            v_flex()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    div()
                        .id("quick-access-preview-messages")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .pl(px(6.0))
                        .pr(px(
                            crate::app::window::native_modal_kit::APP_SCROLLBAR_STRIP,
                        ))
                        .pb(px(8.0))
                        .children(
                            preview
                                .earlier
                                .then(|| more("The chat has earlier messages")),
                        )
                        .children(
                            preview
                                .messages
                                .iter()
                                .map(|message| preview_message(p, message)),
                        )
                        .children(preview.later.then(|| more("The chat goes on"))),
                )
                .child(
                    crate::app::window::native_modal_kit::app_vertical_scrollbar(scroll)
                        .id("quick-access-preview-scrollbar"),
                )
                .into_any_element()
        })
        .into_any_element()
}

fn preview_message(p: &QuickAccessPalette, message: &QuickAccessPreviewMessage) -> AnyElement {
    let text = match crate::app::screenshot_mode::mask_for_screen(&message.text) {
        std::borrow::Cow::Owned(masked) => StyledText::new(masked),
        std::borrow::Cow::Borrowed(text) => StyledText::new(text.to_string()).with_highlights(
            styled_ranges(text, &message.highlights, 0, hit_style(p, p.foreground)),
        ),
    };
    v_flex()
        .flex_shrink_0()
        .w_full()
        .px(px(8.0))
        .py(px(6.0))
        .gap(px(2.0))
        .rounded(px(QUICK_ACCESS_ROW_RADIUS))
        .when(message.found, |this| this.bg(hsla(p.row_selected)))
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .text_size(px(11.5))
                .line_height(px(16.0))
                .text_color(hsla(p.muted))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(message.user, |this| this.text_color(hsla(p.item)))
                        .child(SharedString::from(message.who.clone())),
                )
                .child(SharedString::from(message.time.clone())),
        )
        .child(
            div()
                .w_full()
                .text_size(px(QUICK_ACCESS_ITEM_FONT_SIZE))
                .line_height(px(19.0))
                .text_color(hsla(p.item))
                .child(text),
        )
        .into_any_element()
}
