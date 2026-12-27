//! Each tip with a ghost of its own, from the badges the Getting started card hands out.
use super::super::native_modal_kit::{words::tr_text, *};
use super::window::GpuiRemoveGettingStartedModalWindow;
use gpui::{
    AnyElement, Context, FontWeight, Image, ImageFormat, IntoElement as _, ParentElement as _,
    Styled as _, div, img, px,
};
use std::sync::Arc;

macro_rules! ghost {
    ($name:literal) => {
        include_bytes!(concat!("../../../../assets/achievements/", $name, ".svg"))
    };
}

const CAPTAIN: &[u8] = ghost!("captain-on-deck");

const TIPS: [(&[u8], &str, &str); 5] = [
    (
        ghost!("chain-of-command"),
        "One coordinator for everything",
        "Give it all your work. It runs many tasks at once.",
    ),
    (
        ghost!("for-your-eyes"),
        "Check your Inbox",
        "Everything that needs you waits there.",
    ),
    (
        ghost!("next-in-line"),
        "Leave its other chats to it",
        "It starts them for its tasks and looks after them.",
    ),
    (
        ghost!("show-me"),
        "Ask for a Live page",
        "It shows you a plan, a design or a result.",
    ),
    (
        ghost!("ship-it"),
        "Give the coordinator a strong model",
        "Sol or Opus, for example.",
    ),
];

fn picture(bytes: &'static [u8], size: f32) -> gpui::Img {
    img(Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        bytes.to_vec(),
    )))
    .size(px(size))
    .flex_none()
}

impl GpuiRemoveGettingStartedModalWindow {
    pub(super) fn render_crew(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let header = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .child(picture(CAPTAIN, 92.))
            .child(
                div()
                    .mt(px(14.))
                    .text_size(px(22.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr_text("Remove Getting started?")),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_color(hsla(p.muted))
                    .child(tr_text("Your captain has five tips before it goes.")),
            )
            .into_any_element();
        let rows = TIPS.iter().map(|(ghost, title, about)| {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(12.))
                .bg(hsla(p.panel))
                .child(picture(ghost, 46.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr_text(*title)),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .text_color(hsla(p.muted))
                                .child(tr_text(*about)),
                        ),
                )
        });
        let list = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(rows)
            .into_any_element();
        let footer = self.buttons(cx);
        modal_shell(
            &p,
            "ghostex-gpui-remove-getting-started",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            vec![header, list],
            footer,
            None,
            cx,
        )
        .into_any_element()
    }
}
