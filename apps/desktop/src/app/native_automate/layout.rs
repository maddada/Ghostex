//! How the page fits its pane: a narrow one gets a two-line header, and one too narrow for the list
//! beside the detail shows one of them at a time, the detail behind a back bar as in Beads.

use super::style::{AutomatePalette, icon_button};
use super::view::NativeAutomateView;
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, canvas, point, px};
use gpui_component::h_flex;

/// The pane width under which the tabs get a line of their own: with the title, the four tabs and
/// the buttons on one line, the buttons would lie on the last tab.
const NARROW_WIDTH: f32 = 700.0;
pub(crate) const PAGE_PADDING: f32 = 20.0;
pub(crate) const LIST_MIN_WIDTH: f32 = 280.0;
pub(crate) const DETAIL_MIN_WIDTH: f32 = 320.0;
/// The pane width under which the list and the detail no longer fit beside each other.
const SPLIT_WIDTH: f32 = LIST_MIN_WIDTH + DETAIL_MIN_WIDTH + 2.0 * PAGE_PADDING;

impl NativeAutomateView {
    pub(crate) fn is_narrow(&self) -> bool {
        self.drawn_width
            .get()
            .is_some_and(|width| width < NARROW_WIDTH)
    }

    /// The pane has room for only the list or only the detail.
    pub(crate) fn shows_one_side(&self) -> bool {
        self.drawn_width
            .get()
            .is_some_and(|width| width < SPLIT_WIDTH)
    }

    /// Notes the pane's width, and draws once more when it changes the layout.
    pub(crate) fn width_probe(&self, cx: &mut Context<Self>) -> AnyElement {
        let drawn_width = self.drawn_width.clone();
        let view = cx.entity_id();
        canvas(
            move |bounds, window, _| {
                let width = f32::from(bounds.size.width);
                let layout =
                    |width: Option<f32>| width.map(|w| (w < NARROW_WIDTH, w < SPLIT_WIDTH));
                let before = drawn_width.replace(Some(width));
                if layout(before) != layout(Some(width)) {
                    // A refresh or notify from inside this draw would be dropped.
                    window.on_next_frame(move |_, cx| gpui::App::notify(cx, view));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// A list row was pressed: where only one side fits, its detail takes the list's place.
    pub(crate) fn open_detail(&mut self) {
        self.detail_open = true;
        self.detail_scroll.set_offset(point(px(0.0), px(0.0)));
    }

    /// The bar above a detail that took the list's place: back to the list.
    pub(crate) fn render_back_bar(
        &self,
        p: &AutomatePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.0))
            .pt(px(8.0))
            .child(icon_button(
                p,
                "automate-back-to-list",
                "titlebar/arrow-left.svg",
                "Back to the list",
                false,
                |this: &mut Self, _window, cx| {
                    this.detail_open = false;
                    cx.notify();
                },
                cx,
            ))
            .child(
                gpui::div()
                    .text_size(px(13.0))
                    .text_color(p.muted)
                    .child("Back to the list"),
            )
            .into_any_element()
    }
}
