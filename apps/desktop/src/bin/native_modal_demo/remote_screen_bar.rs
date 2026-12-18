//! Preview of Remote screen's shared-screen bar (app/window/remote_screen/shared_bar.rs) across the
//! top of a window, over a plain work area. Stop sharing is printed. State `locked`: a remote screen
//! window with its "This computer is locked" strip above the screen. State `listening`: the viewer
//! has its sound on.
use super::remote_screen_shared_bar::{SharedBarColors, locked_strip, shared_screen_bar};
use gpui::{
    App, AppContext as _, Context, Hsla, IntoElement, ParentElement as _, Render, Styled as _,
    Window, div, px, rgb,
};
use gpui_component::v_flex;

struct BarPreview {
    palette: super::ModalPalette,
    locked: bool,
    listening: bool,
}

impl Render for BarPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        if self.locked {
            // The remote screen window: black, the strip, then the (dark) locked screen.
            return v_flex()
                .size_full()
                .bg(rgb(0x000000))
                .child(locked_strip())
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(rgb(0x55585f))
                        .child("(the computer's lock screen)"),
                );
        }
        let text: Hsla = p.foreground.into();
        v_flex()
            .size_full()
            .bg(p.surface)
            .child(shared_screen_bar(
                "Pixel 9 Pro",
                self.listening,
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
    let locked = demo.state == "locked";
    let listening = demo.state == "listening";
    super::open_modal_window(
        1650.0,
        962.0,
        move |_, cx| {
            cx.new(|_| BarPreview {
                palette,
                locked,
                listening,
            })
        },
        cx,
    );
}
