//! The edges that resize a Linux window whose window manager draws no frame round it: the main
//! window's visible frame, and the strips round a Live page's window.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    CursorStyle, Decorations, Div, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, Pixels, ResizeEdge, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

use crate::app::helpers::work_area_frame_border_color;

const MAIN_WINDOW_FRAME_WIDTH: Pixels = px(4.0);

/// A region that resizes the window by `edge` while it is dragged. The caller gives it its place
/// and size.
fn resize_region(edge: ResizeEdge) -> Div {
    let cursor = match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    };
    div()
        .cursor(cursor)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            window.start_window_resize(edge);
        })
}

/// One piece of the main window's frame.
fn frame_edge(edge: ResizeEdge) -> Div {
    let region = resize_region(edge)
        .flex()
        .flex_shrink_0()
        // The window's own edge, so it takes the frame's one line colour.
        .bg(work_area_frame_border_color());
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => region.h(MAIN_WINDOW_FRAME_WIDTH).flex_1(),
        ResizeEdge::Left | ResizeEdge::Right => region.w(MAIN_WINDOW_FRAME_WIDTH).h_full(),
        _ => region.size(MAIN_WINDOW_FRAME_WIDTH),
    }
}

/// The eight strips along the edges of a window that keeps `width` free there. They have no colour
/// of their own, so the window's background shows. Edges the window manager holds (a tiled or
/// maximized window) have none.
pub(crate) fn window_edge_strips(width: Pixels, window: &Window) -> Vec<Div> {
    let tiling = match window.window_decorations() {
        Decorations::Client { tiling } => tiling,
        Decorations::Server => Default::default(),
    };
    [
        ResizeEdge::Top,
        ResizeEdge::Bottom,
        ResizeEdge::Left,
        ResizeEdge::Right,
        ResizeEdge::TopLeft,
        ResizeEdge::TopRight,
        ResizeEdge::BottomLeft,
        ResizeEdge::BottomRight,
    ]
    .into_iter()
    .filter(|edge| {
        let (top, bottom, left, right) = sides(*edge);
        !(top && tiling.top
            || bottom && tiling.bottom
            || left && tiling.left
            || right && tiling.right)
    })
    .map(|edge| {
        let (top, bottom, left, right) = sides(edge);
        resize_region(edge)
            .absolute()
            .map(|strip| match (top, bottom) {
                (true, _) => strip.top_0().h(width),
                (_, true) => strip.bottom_0().h(width),
                _ => strip.top(width).bottom(width),
            })
            .map(|strip| match (left, right) {
                (true, _) => strip.left_0().w(width),
                (_, true) => strip.right_0().w(width),
                _ => strip.left(width).right(width),
            })
    })
    .collect()
}

/// Which sides of the window `edge` lies on: top, bottom, left, right.
fn sides(edge: ResizeEdge) -> (bool, bool, bool, bool) {
    use ResizeEdge::*;
    (
        matches!(edge, Top | TopLeft | TopRight),
        matches!(edge, Bottom | BottomLeft | BottomRight),
        matches!(edge, Left | TopLeft | BottomLeft),
        matches!(edge, Right | TopRight | BottomRight),
    )
}

/// How wide the main window's own frame is at its left.
pub(crate) fn main_window_frame_left(window: &Window) -> f32 {
    match window.window_decorations() {
        Decorations::Client { tiling } if !tiling.left => MAIN_WINDOW_FRAME_WIDTH.as_f32(),
        _ => 0.0,
    }
}

/// The main window's content inside its frame.
pub(crate) fn main_window_frame(
    content: gpui::AnyElement,
    window: &mut Window,
) -> gpui::AnyElement {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return content;
    };

    /*
    Keep resize ownership in eight exact, non-overlapping layout regions. The
    visible four-pixel frame is itself the grab target; no transparent view or
    full-window hit-test layer extends across app or CEF content. Tiled edges
    leave the layout entirely, matching the compositor's edge constraints.
    */
    window.set_client_inset(MAIN_WINDOW_FRAME_WIDTH);
    v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .when(!tiling.top, |this| {
            this.child(
                h_flex()
                    .w_full()
                    .h(MAIN_WINDOW_FRAME_WIDTH)
                    .when(!tiling.left, |this| {
                        this.child(frame_edge(ResizeEdge::TopLeft))
                    })
                    .child(frame_edge(ResizeEdge::Top))
                    .when(!tiling.right, |this| {
                        this.child(frame_edge(ResizeEdge::TopRight))
                    }),
            )
        })
        .child(
            h_flex()
                .w_full()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .when(!tiling.left, |this| {
                    this.child(frame_edge(ResizeEdge::Left))
                })
                .child(
                    div()
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .child(content),
                )
                .when(!tiling.right, |this| {
                    this.child(frame_edge(ResizeEdge::Right))
                }),
        )
        .when(!tiling.bottom, |this| {
            this.child(
                h_flex()
                    .w_full()
                    .h(MAIN_WINDOW_FRAME_WIDTH)
                    .when(!tiling.left, |this| {
                        this.child(frame_edge(ResizeEdge::BottomLeft))
                    })
                    .child(frame_edge(ResizeEdge::Bottom))
                    .when(!tiling.right, |this| {
                        this.child(frame_edge(ResizeEdge::BottomRight))
                    }),
            )
        })
        .into_any_element()
}
