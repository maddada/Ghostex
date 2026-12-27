//! All five tips in one small picture: the coordinator, and what comes out of it.
use super::super::native_modal_kit::{words::tr_text, *};
use super::window::GpuiRemoveGettingStartedModalWindow;
use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement as _, ParentElement as _, Rgba, Styled as _,
    div, px, rgb,
};

const WIDTH: f32 = 592.0;
const GAP: f32 = 12.0;
const CARD: f32 = (WIDTH - GAP * 2.0) / 3.0;
/// Between the coordinator and the three cards.
const LINES: f32 = 34.0;

fn row(p: &ModalPalette, width: f32) -> Div {
    div()
        .h(px(5.))
        .w(px(width))
        .rounded_full()
        .bg(hsla(rgba_of(p.foreground, 0.22)))
}

fn dot(color: Rgba) -> Div {
    div()
        .size(px(7.))
        .flex_none()
        .rounded_full()
        .bg(hsla(color))
}

impl GpuiRemoveGettingStartedModalWindow {
    pub(super) fn render_map(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let blue = rgb(if p.light { 0x2f6fd6 } else { 0x7db2ff });
        let green = rgb(if p.light { 0x2c9a55 } else { 0x6ddc94 });
        let amber = rgb(if p.light { 0xd07a12 } else { 0xffb657 });
        let line = rgba_of(p.foreground, 0.24);
        let header = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .child(
                div()
                    .text_size(px(20.))
                    .line_height(px(26.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr_text("Remove Getting started?")),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_color(hsla(p.muted))
                    .child(tr_text("All of it in one picture, before it goes.")),
            )
            .into_any_element();
        let coordinator = div()
            .w(px(400.))
            .flex()
            .items_center()
            .gap(px(14.))
            .p(px(14.))
            .rounded(px(14.))
            .border_1()
            .border_color(hsla(rgba_of(blue, 0.55)))
            .bg(hsla(rgba_of(blue, if p.light { 0.10 } else { 0.13 })))
            .child(
                div()
                    .size(px(46.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(13.))
                    .bg(hsla(blue))
                    .child(modal_icon(
                        "titlebar/coordinator-captain-hat.svg",
                        28.,
                        contrast_ink_on(blue),
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(16.))
                            .line_height(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr_text("Give your coordinator everything")),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(hsla(p.muted))
                            .child(tr_text("It runs many tasks at once. Pick a strong model for it, like Sol or Opus.")),
                    ),
            );
        let half = CARD / 2.0;
        let stem = |left: f32, top: f32, height: f32| {
            div()
                .absolute()
                .left(px(left - 0.75))
                .top(px(top))
                .w(px(1.5))
                .h(px(height))
                .bg(hsla(line))
        };
        let middle = LINES / 2.0;
        let lines = div()
            .relative()
            .w(px(WIDTH))
            .h(px(LINES))
            .child(stem(WIDTH / 2.0, 0., LINES))
            .child(
                div()
                    .absolute()
                    .left(px(half))
                    .top(px(middle))
                    .w(px(WIDTH - CARD))
                    .h(px(middle))
                    .border_t(px(1.5))
                    .border_l(px(1.5))
                    .border_r(px(1.5))
                    .rounded_t(px(12.))
                    .border_color(hsla(line)),
            );
        let screen = |content: Div| {
            content
                .w_full()
                .h(px(92.))
                .px(px(12.))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(7.))
                .rounded(px(10.))
                .bg(hsla(p.raised))
        };
        let chat = |color: Rgba, width: f32| {
            div()
                .h(px(20.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .bg(hsla(p.raised))
                .child(dot(color))
                .child(row(&p, width))
        };
        let chats = screen(div())
            .child(chat(green, 78.))
            .child(chat(blue, 96.))
            .child(chat(green, 60.));
        let inbox = screen(div()).gap(px(9.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(modal_icon("titlebar/inbox.svg", 18., p.foreground))
                .child(row(&p, 50.))
                .child(div().flex_1())
                .child(
                    div()
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(hsla(amber))
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(hsla(contrast_ink_on(amber)))
                        .child("2"),
                ),
        );
        let inbox = inbox.children([88., 66.].map(|width| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(dot(amber))
                .child(row(&p, width))
                .child(div().flex_1())
                .child(modal_icon("titlebar/chevron-right.svg", 12., p.muted))
        }));
        let bars = [16., 28., 22., 38., 46.].map(|height| {
            div()
                .w(px(13.))
                .h(px(height))
                .rounded(px(3.))
                .bg(hsla(rgba_of(blue, 0.45 + height / 110.)))
        });
        let page = screen(div())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children([0.5, 0.35, 0.22].map(|a| {
                        div()
                            .size(px(6.))
                            .rounded_full()
                            .bg(hsla(rgba_of(p.foreground, a)))
                    }))
                    .child(div().w(px(4.)))
                    .child(row(&p, 70.)),
            )
            .child(
                div()
                    .h(px(48.))
                    .flex()
                    .items_end()
                    .gap(px(6.))
                    .children(bars)
                    .child(
                        div()
                            .ml(px(6.))
                            .flex()
                            .flex_col()
                            .gap(px(7.))
                            .pb(px(4.))
                            .children([44., 32., 40.].map(|width| row(&p, width))),
                    ),
            );
        let cards = [
            (
                chats,
                "Its other chats",
                "It starts them for its tasks. Leave those to it.",
            ),
            (inbox, "Your Inbox", "Look here for what needs you."),
            (
                page,
                "Live pages",
                "Ask for one to see a plan, a design or a result.",
            ),
        ]
        .map(|(picture, title, about)| {
            div()
                .w(px(CARD))
                .flex_none()
                .p(px(10.))
                .pb(px(14.))
                .rounded(px(14.))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.panel))
                .child(picture)
                .child(
                    div()
                        .mt(px(12.))
                        .px(px(4.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr_text(title)),
                )
                .child(
                    div()
                        .mt(px(1.))
                        .px(px(4.))
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(hsla(p.muted))
                        .child(tr_text(about)),
                )
        });
        let picture = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .child(coordinator)
            .child(lines)
            .child(div().w_full().flex().gap(px(GAP)).children(cards))
            .into_any_element();
        let footer = self.buttons(cx);
        modal_shell(
            &p,
            "ghostex-gpui-remove-getting-started",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            vec![header, picture],
            footer,
            None,
            cx,
        )
        .into_any_element()
    }
}
