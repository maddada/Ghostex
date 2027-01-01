//! Moonwater, or Morning Tide in light mode. All colours belong to this guide alone.
use super::super::native_modal_kit::{css_mix, hsla, modal_icon, words::tr_text};
use super::window::GpuiGhostexWayModalWindow;
use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, Div, FontWeight, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, Rgba, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, div, img, linear_color_stop, linear_gradient, px, rgb,
};
use std::time::Duration;

#[derive(Clone, Copy)]
pub(super) struct Colors {
    pub base: Rgba,
    pub card: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub ink: Rgba,
    pub line: Rgba,
}

impl Colors {
    pub(super) fn new(light: bool) -> Self {
        let (base, card, text, muted, accent, ink) = if light {
            (0xf3f6f8, 0xffffff, 0x152436, 0x40576b, 0x295979, 0xffffff)
        } else {
            (0x101720, 0x1b2531, 0xf2f6fc, 0xb3bfcd, 0xb9d6e7, 0x101720)
        };
        Self {
            base: rgb(base),
            card: rgb(card),
            text: rgb(text),
            muted: rgb(muted),
            accent: rgb(accent),
            ink: rgb(ink),
            line: css_mix(rgb(text), 0.14, rgb(base)),
        }
    }
}

pub(super) struct Example {
    chip: &'static str,
    pub prompt: &'static str,
    icon: &'static str,
    result: &'static str,
}

pub(super) const EXAMPLES: [Example; 5] = [
    Example {
        chip: "live page",
        prompt: "Live page of what’s left for launch",
        icon: "titlebar/browser.svg",
        result: "Live page · Juniper 3.0 launch checklist",
    },
    Example {
        chip: "show me options",
        prompt: "Show me options for linking a bank",
        icon: "titlebar/layout-columns.svg",
        result: "Live page · Three bank linking designs",
    },
    Example {
        chip: "make a plan",
        prompt: "Make a plan for offline mode",
        icon: "titlebar/checklist.svg",
        result: "Plan · Save changes, sync, resolve conflicts",
    },
    Example {
        chip: "chart it",
        prompt: "Chart this week's signups",
        icon: "titlebar/chart-bar.svg",
        result: "Chart · Daily signups",
    },
    Example {
        chip: "tell me when it's done",
        prompt: "Tell me when the build finishes",
        icon: "titlebar/inbox.svg",
        result: "Inbox · Build finished",
    },
];

pub(super) fn margin(width: f32) -> f32 {
    (width * 0.062).clamp(16., 62.)
}

impl GpuiGhostexWayModalWindow {
    pub(super) fn landscape(&self, footer: bool) -> AnyElement {
        let base = hsla(self.colors.base);
        let art = div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .children(self.artwork.iter().cloned().map(|image| {
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
            }))
            .child(div().absolute().inset_0().bg(if footer {
                linear_gradient(
                    180.,
                    linear_color_stop(base, 0.),
                    linear_color_stop(base.opacity(0.64), 1.),
                )
            } else {
                linear_gradient(
                    90.,
                    linear_color_stop(base, 0.21),
                    linear_color_stop(base.opacity(0.), 0.88),
                )
            }));
        if self.motion && !footer {
            art.with_animation(
                "way-mountains",
                Animation::new(Duration::from_millis(950)),
                |art, t| art.opacity(gpui::ease_out_quint()(t)),
            )
            .into_any_element()
        } else {
            art.into_any_element()
        }
    }

    pub(super) fn render_hero(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let p = self.colors;
        let pad = margin(width);
        let heading = (width * 0.098).clamp(28., 72.);
        let serif = if cfg!(target_os = "linux") {
            "serif"
        } else {
            "Georgia"
        };
        let brand = div()
            .flex()
            .items_center()
            .gap(px(9.))
            .text_size(px(13.))
            .text_color(hsla(p.accent))
            .font_weight(FontWeight::SEMIBOLD)
            .child(modal_icon("titlebar/ghostex.svg", 25., p.accent))
            .child(tr_text("How Ghostex works"));
        let lead = div()
            .mt(px(17.))
            .text_size(px(heading))
            .line_height(px(heading * 1.06))
            .font_weight(FontWeight::BOLD)
            .child(tr_text("Just say"));
        let emphasis = div()
            .font_family(serif)
            .italic()
            .text_color(hsla(p.accent))
            .text_size(px(heading))
            .line_height(px(heading * 1.12))
            .child(tr_text("what you want."));
        let intro = div()
            .max_w(px(478.))
            .mt(px(14.))
            .text_size(px(17.))
            .line_height(px(26.))
            .child(tr_text(
                "Run one or a few coordinators per project. Each runs many tasks at the same time, each with its own agent, so you don’t need a lot of threads.",
            ));
        let example = &EXAMPLES[self.example];
        let complete = self.shown == self.prompt.len();
        let send = div()
            .id("way-try")
            .role(gpui::Role::Button)
            .aria_label("Try example")
            .size(px(39.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(11.))
            .bg(hsla(p.accent))
            .cursor_pointer()
            .hover(move |s| s.bg(hsla(css_mix(p.text, 0.18, p.accent))))
            .on_click(cx.listener(move |this, _, _, cx| {
                if complete {
                    this.play(this.example, Duration::ZERO, cx);
                } else {
                    this.complete(cx);
                }
            }))
            .child(modal_icon("titlebar/arrow-up.svg", 20., p.ink));
        let prompt = div()
            .w_full()
            .min_h(px(62.))
            .pl(px(20.))
            .pr(px(11.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(17.))
            .border_1()
            .border_color(hsla(p.line))
            .bg(hsla(p.card))
            .shadow_lg()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(17.))
                    .line_height(px(23.))
                    .child(if complete {
                        self.prompt.clone()
                    } else {
                        format!("{}│", &self.prompt[..self.shown]).into()
                    }),
            )
            .child(send);
        let chips = EXAMPLES.iter().enumerate().map(|(i, item)| {
            let active = i == self.example;
            let chip = div()
                .id(("way-prompt", i))
                .role(gpui::Role::Button)
                .aria_label(item.chip)
                .cursor_pointer()
                .px(px(12.))
                .py(px(6.))
                .rounded_full()
                .border_1()
                .border_color(hsla(if active { p.accent } else { p.line }))
                .bg(hsla(if active { p.accent } else { p.card }))
                .text_color(hsla(if active { p.ink } else { p.text }))
                .hover(move |s| {
                    s.bg(hsla(css_mix(p.text, 0.1, p.accent)))
                        .text_color(hsla(p.ink))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.play(i, Duration::ZERO, cx)))
                .child(tr_text(item.chip));
            self.enter(("way-chip-in", i), 5 + i as u32, chip)
        });
        let suggestions = div()
            .w_full()
            .mt(px(14.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(7.))
            .text_size(px(13.))
            .line_height(px(18.))
            .child(
                self.enter(
                    ("way-hint", 0),
                    4,
                    div()
                        .mr(px(5.))
                        .text_color(hsla(p.muted))
                        .child(tr_text("Try saying")),
                ),
            )
            .children(chips);
        let response = div().min_h(px(22.)).mt(px(10.)).children(complete.then(|| {
            self.enter(
                ("way-response", self.example),
                0,
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(hsla(p.accent))
                    .font_weight(FontWeight::MEDIUM)
                    .child(modal_icon(example.icon, 17., p.accent))
                    .child(tr_text(example.result)),
            )
        }));
        div()
            .w_full()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .items_start()
            .pt(px(38.))
            .pb(px(20.))
            .px(px(pad))
            .child(self.landscape(false))
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(hsla(p.base).opacity(0.), 0.32),
                linear_color_stop(hsla(p.base), 0.98),
            )))
            .child(self.enter(("way-brand", 0), 0, brand))
            .child(self.enter(("way-lead", 0), 1, lead))
            .child(self.enter(("way-emphasis", 0), 2, emphasis))
            .child(self.enter(("way-intro", 0), 3, intro))
            .child(
                div()
                    .w_full()
                    .max_w(px(680.))
                    .mt(px(26.))
                    .flex()
                    .flex_col()
                    .child(self.enter(("way-input", 0), 4, prompt))
                    .child(suggestions)
                    .child(response),
            )
    }
}
