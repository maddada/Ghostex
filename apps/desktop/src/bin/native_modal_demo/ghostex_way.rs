//! "How Ghostex works" preview. Run with `GHOSTEX_NATIVE_MODAL_DEMO=ghostex-way` and
//! `GHOSTEX_NATIVE_MODAL_DEMO_THEME=dark|light`. The app draws the round X in a window of its own
//! (window/modal_window_frame.rs); the preview draws the same button on the card's corner with the
//! same rule: it shows while the pointer is in the card's top 80px or on the X (state `hover`
//! shows it without the pointer, for a screenshot), fading in and out as the app's does. With no
//! state (or `animate`) it opens with its entrance and the chat box types; `still` holds its first
//! line with no motion, `scroll-<points>` also starts that far down.
use super::ghostex_way_modal::*;
use super::native_modal_kit::*;
use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, MouseMoveEvent,
    ParentElement as _, Render, Styled as _, Window, div, px,
};
use std::rc::Rc;

/// Room around the card for the half of the X that sits outside it.
const MARGIN: f32 = 14.0;

struct GhostexWayDemo {
    palette: ModalPalette,
    content: Entity<GpuiGhostexWayModalWindow>,
    force_shown: bool,
    pointer_near_top: bool,
    fade: ModalCornerCloseFade,
}

impl GhostexWayDemo {
    fn on_left() -> bool {
        cfg!(target_os = "macos")
    }

    fn pointer_moved(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let x = f32::from(event.position.x) - MARGIN;
        let y = f32::from(event.position.y) - MARGIN;
        let half = MODAL_CORNER_CLOSE_SIZE / 2.0;
        let on_button = y.abs() <= half
            && if Self::on_left() {
                x.abs() <= half
            } else {
                (x - GHOSTEX_WAY_MODAL_WIDTH).abs() <= half
            };
        let in_band = (0.0..=GHOSTEX_WAY_MODAL_WIDTH).contains(&x)
            && (0.0..=MODAL_CORNER_CLOSE_REVEAL_HEIGHT).contains(&y);
        let near = in_band || on_button;
        if near != self.pointer_near_top {
            self.pointer_near_top = near;
            cx.notify();
        }
    }
}

impl Render for GhostexWayDemo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let half = MODAL_CORNER_CLOSE_SIZE / 2.0;
        let shown = self.force_shown || self.pointer_near_top;
        // The app's X window fades the same way (window/modal_window_frame.rs); `hover` shows it
        // at once, for a screenshot.
        self.fade.set(shown, cx.reduce_motion() || self.force_shown);
        let opacity = self.fade.opacity(window);
        let close = modal_corner_close_button(
            &p,
            "ghostex-way-demo-close",
            ModalCornerCloseFade::reveal(opacity),
            |_: &mut Self, _, cx| {
                eprintln!("ghostex-way: close");
                cx.quit();
            },
            cx,
        )
        .absolute()
        .top(px(MARGIN - half))
        .size(px(MODAL_CORNER_CLOSE_SIZE))
        .opacity(opacity);
        let close = if Self::on_left() {
            close.left(px(MARGIN - half))
        } else {
            close.left(px(MARGIN + GHOSTEX_WAY_MODAL_WIDTH - half))
        };
        div()
            .id("ghostex-way-demo")
            .relative()
            .size_full()
            .on_mouse_move(cx.listener(Self::pointer_moved))
            .child(
                div()
                    .absolute()
                    .top(px(MARGIN))
                    .left(px(MARGIN))
                    .w(px(GHOSTEX_WAY_MODAL_WIDTH))
                    .h(px(GHOSTEX_WAY_MODAL_HEIGHT))
                    .rounded(px(12.0))
                    .overflow_hidden()
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .child(self.content.clone()),
            )
            .child(close)
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let host: GhostexWayHost = Rc::new(|command, cx: &mut App| match command {
        GhostexWayCommand::Close => {
            eprintln!("ghostex-way: close");
            cx.quit();
        }
    });
    let palette = demo.palette;
    let force_shown = demo.state == "hover";
    // `scroll-<points>`: starts that far down, still.
    let scroll = demo
        .state
        .strip_prefix("scroll-")
        .and_then(|points| points.parse::<f32>().ok());
    let animate = (demo.state.is_empty() || demo.state == "animate") && !cx.reduce_motion();
    let _ = super::open_modal_window(
        GHOSTEX_WAY_MODAL_WIDTH + MARGIN * 2.0,
        GHOSTEX_WAY_MODAL_HEIGHT + MARGIN * 2.0,
        move |window, cx| {
            let content = cx.new(|cx| {
                let mut view = GpuiGhostexWayModalWindow::new(palette, host, animate, window, cx);
                if let Some(y) = scroll {
                    view.preview_scroll_to(y, cx);
                }
                view
            });
            cx.new(|_| GhostexWayDemo {
                palette,
                content,
                force_shown,
                pointer_near_top: false,
                fade: ModalCornerCloseFade::default(),
            })
        },
        cx,
    );
}
