//! The mountains of "How Ghostex works" once more, and the five tips under them.
use super::super::native_modal_kit::{words::tr_text, *};
use super::window::GpuiRemoveGettingStartedModalWindow;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, Rgba, StatefulInteractiveElement as _, Styled as _, StyledImage as _, div,
    img, linear_color_stop, linear_gradient, px, rgb,
};

const TIPS: [(&str, &str, &str); 4] = [
    (
        "titlebar/inbox.svg",
        "Check your Inbox",
        "Everything that needs you waits there.",
    ),
    (
        "titlebar/browser.svg",
        "Ask for a Live page",
        "It shows you a plan, a design or a result.",
    ),
    (
        "titlebar/messages.svg",
        "Leave its other chats to it",
        "It starts them for its tasks and looks after them.",
    ),
    (
        "titlebar/brain.svg",
        "Give it a strong model",
        "Sol or Opus, for example.",
    ),
];

impl GpuiRemoveGettingStartedModalWindow {
    pub(super) fn render_scene(&self, cx: &mut Context<Self>) -> AnyElement {
        // The colours of ghostex_way_modal/hero.rs.
        let (base, card, text, muted, accent, ink) = if self.palette.light {
            (0xf3f6f8, 0xffffff, 0x152436, 0x40576b, 0x295979, 0xffffff)
        } else {
            (0x101720, 0x1b2531, 0xf2f6fc, 0xb3bfcd, 0xb9d6e7, 0x101720)
        };
        let [base, card, text, muted, accent, ink]: [Rgba; 6] =
            [base, card, text, muted, accent, ink].map(rgb);
        let line = css_mix(text, 0.12, base);
        let serif = if cfg!(target_os = "linux") {
            "serif"
        } else {
            "Georgia"
        };
        let art = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(270.))
            .overflow_hidden()
            .children(self.artwork.iter().cloned().map(|image| {
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
            }))
            .child(div().absolute().inset_0().bg(linear_gradient(
                90.,
                linear_color_stop(hsla(base).opacity(0.86), 0.05),
                linear_color_stop(hsla(base).opacity(0.), 0.85),
            )))
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(hsla(base).opacity(0.), 0.35),
                linear_color_stop(hsla(base), 1.),
            )));
        let head = div()
            .relative()
            .px(px(36.))
            .pt(px(34.))
            .child(
                div()
                    .text_size(px(17.))
                    .line_height(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(accent))
                    .child(tr_text("Remove Getting started?")),
            )
            .child(
                div()
                    .mt(px(10.))
                    .font_family(serif)
                    .italic()
                    .text_size(px(38.))
                    .line_height(px(44.))
                    .child(tr_text("One coordinator")),
            )
            .child(
                div()
                    .text_size(px(38.))
                    .line_height(px(44.))
                    .font_weight(FontWeight::BOLD)
                    .child(tr_text("for all your work.")),
            )
            .child(
                div()
                    .mt(px(10.))
                    .max_w(px(330.))
                    .text_size(px(15.))
                    .line_height(px(22.))
                    .child(tr_text(
                        "It runs many tasks at once. Four more things are good to know.",
                    )),
            );
        let tips = TIPS.iter().map(|&(icon, title, about)| {
            div()
                .w(px(278.))
                .flex()
                .gap(px(12.))
                .p(px(14.))
                .rounded(px(14.))
                .border_1()
                .border_color(hsla(line))
                .bg(hsla(card))
                .child(
                    div()
                        .size(px(34.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.))
                        .bg(hsla(css_mix(accent, 0.16, card)))
                        .child(modal_icon(icon, 19., accent)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr_text(title)),
                        )
                        .child(
                            div()
                                .mt(px(1.))
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .text_color(hsla(muted))
                                .child(tr_text(about)),
                        ),
                )
        });
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(tr_text(label))
                .h(px(40.))
                .px(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(12.))
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr_text(label))
        };
        let remove = button("remove-getting-started-remove", "Remove")
            .text_color(hsla(muted))
            .hover(move |this| this.bg(hsla(card)).text_color(hsla(text)))
            .on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx)));
        let keep = button("remove-getting-started-keep", "Keep it")
            .min_w(px(150.))
            .bg(hsla(accent))
            .text_color(hsla(ink))
            .hover(move |this| this.bg(hsla(css_mix(text, 0.18, accent))))
            .on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx)));
        let content = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .child(art)
            .child(head)
            .child(
                div()
                    .relative()
                    .mt(px(26.))
                    .px(px(36.))
                    .flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .children(tips),
            )
            .child(
                div()
                    .mt(px(22.))
                    .px(px(36.))
                    .pb(px(26.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .child(remove)
                    .child(keep),
            );
        div()
            .id("ghostex-gpui-remove-getting-started")
            .size_full()
            .overflow_hidden()
            .bg(hsla(base))
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(hsla(text))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .on_children_prepainted(self.fit.listener(0.))
                    .child(content),
            )
            .into_any_element()
    }
}
