//! Preview of the Ghostex page window's busy screen (`visual_page_modal/busy_screen.rs`): the
//! spinner and card a page window shows while its page has not arrived after a few seconds, on the window's
//! dark page colour under its band. Run it with `GHOSTEX_NATIVE_MODAL_DEMO=page-window-busy`
//! (`GHOSTEX_NATIVE_MODAL_DEMO_STATE=remote` for a page on another computer).
use super::page_band_geometry::PAGE_BAND_HEIGHT;
use super::page_window_busy_card::{BusyInk, busy_card};
use gpui::{
    App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div, px, rgb,
};

struct PageWindowBusyDemo {
    palette: super::ModalPalette,
    remote: bool,
}

impl Render for PageWindowBusyDemo {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let ink = BusyInk {
            title: p.foreground.into(),
            text: p.muted.into(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1d1b1e))
            .child(div().h(px(PAGE_BAND_HEIGHT)).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(busy_card(
                        ink,
                        self.remote,
                        super::native_modal_kit::modal_spinner(p.muted),
                    )),
            )
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let palette = demo.palette;
    let remote = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_STATE").as_deref() == Ok("remote");
    let _ = super::open_modal_window(
        760.0,
        520.0,
        move |_, cx| cx.new(|_| PageWindowBusyDemo { palette, remote }),
        cx,
    );
}
