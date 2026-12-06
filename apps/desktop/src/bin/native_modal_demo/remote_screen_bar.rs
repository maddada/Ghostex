//! Preview of Remote screen's shared-screen bar (app/window/remote_screen/shared_bar.rs) across the
//! top of a window, over a plain work area. Stop sharing is printed.
use super::remote_screen_shared_bar::{SharedBarColors, shared_screen_bar};
use gpui::{
    App, AppContext as _, Context, Hsla, IntoElement, ParentElement as _, Render, Styled as _,
    Window, div, px,
};
use gpui_component::v_flex;

struct BarPreview {
    palette: super::ModalPalette,
}

impl Render for BarPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let text: Hsla = p.foreground.into();
        v_flex()
            .size_full()
            .bg(p.surface)
            .child(shared_screen_bar(
                "Pixel 9 Pro",
                SharedBarColors {
                    text,
                    muted: p.muted.into(),
                    wash: text.opacity(0.06),
                },
                12.0,
                |_, _, _| eprintln!("Stop sharing"),
            ))
            .child(
                div()
                    .flex_1()
                    .p(px(24.0))
                    .text_size(px(13.0))
                    .text_color(p.muted)
                    .child("The work area continues underneath."),
            )
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let palette = demo.palette;
    super::open_modal_window(
        1650.0,
        962.0,
        move |_, cx| cx.new(|_| BarPreview { palette }),
        cx,
    );
}
